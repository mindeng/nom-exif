use std::{collections::HashSet, fmt::Debug};

use bytes::Bytes;
use nom::{number::complete, Parser};

use crate::{
    error::EntryError,
    slice::SliceChecked,
    values::{is_valid_tz_str, DataFormat, EntryData, IRational, URational},
    EntryValue, ExifTag,
};

use super::{exif_exif::IFD_ENTRY_SIZE, GPSInfo, LatLng, TiffHeader};
use crate::TagOrCode;

/// Index of an IFD (Image File Directory) within an EXIF blob.
///
/// `0` = main image (`IfdIndex::MAIN`), `1` = thumbnail (`IfdIndex::THUMBNAIL`),
/// `>=2` = sub-IFDs in the order encountered. Use the constants for the common
/// cases and [`IfdIndex::new`] for raw indexing.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct IfdIndex(usize);

impl IfdIndex {
    /// Index of the main image IFD (always `0`).
    pub const MAIN: Self = IfdIndex(0);

    /// Index of the thumbnail IFD (`1` when present).
    pub const THUMBNAIL: Self = IfdIndex(1);

    /// Construct from a raw index. `0`/`1` correspond to [`Self::MAIN`] /
    /// [`Self::THUMBNAIL`]; values `>= 2` are sub-IFDs.
    pub const fn new(index: usize) -> Self {
        IfdIndex(index)
    }

    /// Underlying raw index as a `usize`.
    pub const fn as_usize(self) -> usize {
        self.0
    }
}

impl std::fmt::Display for IfdIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ifd{}", self.0)
    }
}

/// Which IFD *namespace* an entry belongs to.
///
/// Orthogonal to [`IfdIndex`]: the index identifies a position in the IFD
/// chain (IFD0, IFD1, …), while the kind identifies the tag namespace. A GPS
/// sub-IFD hanging off IFD0 is `IfdIndex::MAIN` + `IfdKind::Gps`.
///
/// This distinction matters because each namespace assigns its own meaning to
/// the same 16-bit code — `0x000b` is `ProcessingSoftware` in [`Self::Tiff`]
/// but `GPSDOP` in [`Self::Gps`]. Use [`crate::TagOrCode::from_code_in`] to
/// resolve a code within a known namespace.
///
/// Marked `#[non_exhaustive]`: more namespaces (MakerNote, SubIFD, …) may be
/// added, so `match` must carry a `_ =>` arm.
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum IfdKind {
    /// The TIFF/Exif image directories themselves (IFD0, IFD1, …).
    Tiff,

    /// The Exif private sub-IFD, reached via `ExifOffset` (`0x8769`).
    Exif,

    /// The GPS sub-IFD, reached via `GPSInfo` (`0x8825`).
    Gps,

    /// The Interoperability sub-IFD, reached via `InteropOffset` (`0xa005`).
    Interop,

    /// The IFD inside an Apple maker note (iPhone/iPad photos), reached via
    /// `MakerNote` (`0x927c`) in the Exif sub-IFD when the note starts with
    /// `Apple iOS\0`. Its codes are Apple's own; name them with
    /// [`crate::AppleTag`]. The `MakerNote` entry itself is still yielded
    /// with its raw bytes.
    AppleMakerNote,
}

impl std::fmt::Display for IfdKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = match self {
            IfdKind::Tiff => "tiff",
            IfdKind::Exif => "exif",
            IfdKind::Gps => "gps",
            IfdKind::Interop => "interop",
            IfdKind::AppleMakerNote => "apple",
        };
        f.write_str(s)
    }
}

/// Eager view into a single Exif entry. Yielded by [`crate::Exif::iter`] and
/// designed to be cheap to copy: the `value` is a borrow into the parent
/// [`crate::Exif`].
///
/// # Why pub fields instead of getters?
///
/// `ifd`, `tag`, and `value` are independent — there is no cross-field
/// invariant to enforce. The Rust idiom for plain data carriers (cf.
/// [`std::ops::Range`]) is `pub` fields. The lazy yield type
/// [`crate::ExifIterEntry`] uses *private* fields because it carries a
/// `value xor error` invariant.
#[derive(Clone, Copy, Debug)]
pub struct ExifEntry<'a> {
    pub ifd: IfdIndex,
    pub tag: TagOrCode,
    pub value: &'a crate::EntryValue,
}

/// Eager view into a single Exif entry, carrying the IFD namespace it came
/// from. Yielded by [`crate::Exif::entries`].
///
/// Supersedes [`ExifEntry`], which exposes `pub` fields and therefore cannot
/// grow the `ifd_kind` accessor without a breaking change. Fields here are
/// private specifically so that future namespace/context information can be
/// added without another type.
#[derive(Clone, Copy, Debug)]
pub struct ExifEntryRef<'a> {
    ifd: IfdIndex,
    kind: IfdKind,
    tag: TagOrCode,
    value: &'a crate::EntryValue,
}

impl<'a> ExifEntryRef<'a> {
    pub(crate) fn new(
        ifd: IfdIndex,
        kind: IfdKind,
        tag: TagOrCode,
        value: &'a crate::EntryValue,
    ) -> Self {
        Self {
            ifd,
            kind,
            tag,
            value,
        }
    }

    /// Position in the IFD chain (`IfdIndex::MAIN` for the primary image).
    pub fn ifd(&self) -> IfdIndex {
        self.ifd
    }

    /// IFD *namespace* this entry was found in. Together with [`Self::ifd`]
    /// and [`Self::tag`] this identifies the entry unambiguously.
    pub fn ifd_kind(&self) -> IfdKind {
        self.kind
    }

    /// Recognized tag, or raw `u16` code if not in [`ExifTag`].
    pub fn tag(&self) -> TagOrCode {
        self.tag
    }

    /// The parsed value, borrowed from the parent [`crate::Exif`].
    pub fn value(&self) -> &'a crate::EntryValue {
        self.value
    }
}

/// Parses header from input data, and returns an [`ExifIter`].
///
/// All entries are lazy-parsed. That is, only when you iterate over
/// [`ExifIter`] will the IFD entries be parsed one by one.
///
/// The one exception is the time zone entries. The method will try to find
/// and parse the time zone data first, so we can correctly parse all time
/// information in subsequent iterates.
#[tracing::instrument]
pub(crate) fn input_into_iter(
    input: impl Into<bytes::Bytes> + Debug,
    state: Option<TiffHeader>,
) -> crate::Result<ExifIter> {
    Ok(ExifIter::new(tiff_root(input.into(), state)?))
}

fn tiff_root(input: Bytes, state: Option<TiffHeader>) -> crate::Result<IfdIter> {
    let header = match state {
        // header has been parsed, and header has been skipped, input data
        // is the IFD data
        Some(header) => header,
        _ => {
            // header has not been parsed, input data includes IFD header
            let (_, header) = TiffHeader::parse(&input[..]).map_err(|e| {
                crate::error::nom_err_to_malformed(e, crate::error::MalformedKind::TiffHeader)
            })?;

            tracing::debug!(
                ?header,
                data_len = format!("{:#x}", input.len()),
                "TIFF header parsed"
            );
            header
        }
    };

    let start = header.ifd0_offset as usize;
    if start > input.len() {
        return Err(crate::Error::UnexpectedEof {
            context: "exif iter init",
        });
    }
    tracing::debug!(?header, offset = start);

    let mut ifd0 = IfdIter::try_new(0, input, header, start, TzOffsets::default())?;
    if let Some(exif_ifd) = ifd0.find_exif_iter() {
        ifd0.tz = exif_ifd.scan_tz_offsets();
    }
    Ok(ifd0)
}

/// Time zone offsets of the Exif date tags. Each date tag has its own offset
/// tag, and they differ e.g. if a photo is edited in another time zone.
/// Blank and malformed offsets are left out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct TzOffsets {
    /// `OffsetTime`, belongs to `ModifyDate`
    modify: Option<String>,
    /// `OffsetTimeOriginal`, belongs to `DateTimeOriginal`
    original: Option<String>,
    /// `OffsetTimeDigitized`, belongs to `CreateDate`
    digitized: Option<String>,
}

impl TzOffsets {
    fn fill_missing(&mut self, other: &Self) {
        if self.modify.is_none() {
            self.modify.clone_from(&other.modify);
        }
        if self.original.is_none() {
            self.original.clone_from(&other.original);
        }
        if self.digitized.is_none() {
            self.digitized.clone_from(&other.digitized);
        }
    }

    /// The offset for the given date tag, or else the offset of another date.
    fn for_tag(&self, tag: u16) -> &Option<String> {
        let own = match ExifTag::from_code(tag) {
            Some(ExifTag::ModifyDate) => &self.modify,
            Some(ExifTag::CreateDate) => &self.digitized,
            _ => &self.original,
        };
        [own, &self.original, &self.digitized]
            .into_iter()
            .find(|tz| tz.is_some())
            .unwrap_or(&self.modify)
    }
}

/// An iterator version of [`Exif`](crate::Exif). Use [`ExifIterEntry`] as
/// iterator items.
///
/// Clone an `ExifIter` is very cheap; the underlying data is shared
/// via `bytes::Bytes` reference counting.
///
/// The new cloned `ExifIter`'s iteration index will be reset to the first one.
///
/// If you want to convert an `ExifIter` `into` an [`Exif`](crate::Exif), you probably want
/// to clone the `ExifIter` and use the new cloned one to do the converting.
/// Since the original's iteration index may have been modified by
/// `Iterator::next()` calls.
pub struct ExifIter {
    // Immutable roots for rewind and for resolving offsets in the active block.
    ifd0: IfdIter,
    additional_blocks: Vec<IfdIter>,
    current_block_index: usize,

    // Iterating status
    ifds: Vec<IfdIter>,
    visited_offsets: HashSet<usize>,

    /// Tags encountered so far for duplicate filtering
    /// (ifd_index, ifd_kind, tag_code). The namespace is part of the key
    /// because sub-IFDs share their parent's index, so keying on the index
    /// alone made a GPS tag look like a duplicate of an IFD0 tag.
    encountered_tags: HashSet<(usize, IfdKind, u16)>,
    has_embedded_track: bool,
}

impl Debug for ExifIter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExifIter")
            .field("ifd0", self.active_ifd0())
            .field("state", &self.ifds.first().map(|x| (x.index, x.pos)))
            .field("ifds num", &self.ifds.len())
            .field("additional_blocks", &self.additional_blocks.len())
            .field("current_block_index", &self.current_block_index)
            .finish_non_exhaustive()
    }
}

impl Clone for ExifIter {
    fn clone(&self) -> Self {
        self.clone_rewound()
    }
}

impl ExifIter {
    fn new(ifd0: IfdIter) -> Self {
        let ifds = vec![ifd0.clone()];
        ExifIter {
            ifd0,
            ifds,
            visited_offsets: HashSet::new(),
            additional_blocks: Vec::new(),
            current_block_index: 0,
            encountered_tags: HashSet::new(),
            has_embedded_track: false,
        }
    }

    /// CMT2 is itself an Exif directory. Read its offsets before yielding
    /// CMT1's ModifyDate, even when the caller only consumes the first block.
    pub(super) fn from_cr3(cmt1: Option<Bytes>, cmt2: Option<Bytes>) -> crate::Result<Self> {
        let primary = cmt1.map(|data| tiff_root(data, None)).transpose()?;
        let Some(data) = cmt2 else {
            return primary.map(Self::new).ok_or(crate::Error::ExifNotFound);
        };
        let mut exif = match tiff_root(data, None) {
            Ok(root) => root,
            Err(e) => {
                let Some(main) = primary else { return Err(e) };
                tracing::warn!(error = %e, "Skipping invalid CMT2");
                return Ok(Self::new(main));
            }
        };
        let mut offsets = exif.scan_tz_offsets();
        offsets.fill_missing(&exif.tz);
        exif.tz = offsets;
        let Some(mut main) = primary else {
            return Ok(Self::new(exif));
        };
        main.tz.fill_missing(&exif.tz);
        Ok(Self {
            additional_blocks: vec![exif],
            ..Self::new(main)
        })
    }

    fn active_ifd0(&self) -> &IfdIter {
        match self.current_block_index {
            0 => &self.ifd0,
            i => &self.additional_blocks[i - 1],
        }
    }

    /// Clone with iteration state reset to entry 0.
    ///
    /// Cheap: `ExifIter` shares its underlying `bytes::Bytes` via refcount.
    pub fn clone_rewound(&self) -> Self {
        Self {
            additional_blocks: self.additional_blocks.clone(),
            has_embedded_track: self.has_embedded_track,
            ..Self::new(self.ifd0.clone())
        }
    }

    /// Reset iteration to the first entry (in-place). After this call,
    /// `next()` yields entries starting from IFD0 entry 0 again.
    pub fn rewind(&mut self) {
        self.ifds.clear();
        self.ifds.push(self.ifd0.clone());
        self.visited_offsets.clear();
        self.current_block_index = 0;
        self.encountered_tags.clear();
    }

    /// Try to find and parse GPS information.
    ///
    /// Calling this method won't affect the iterator's state.
    ///
    /// Returns:
    ///
    /// - An `Ok<Some<GPSInfo>>` if gps info is found and parsed successfully.
    /// - An `Ok<None>` if gps info is not found.
    /// - An `Err` if gps info is found but parsing failed.
    #[tracing::instrument(skip_all)]
    pub fn parse_gps(&self) -> crate::Result<Option<GPSInfo>> {
        let mut iter = self.clone_rewound();
        let Some(gps) = iter.find(|x| {
            tracing::info!(?x, "find");
            x.tag().tag().is_some_and(|t| t == ExifTag::GPSInfo)
        }) else {
            tracing::warn!(ifd0 = ?iter.ifds.first(), "GPSInfo not found");
            return Ok(None);
        };

        let offset = match gps.result() {
            Ok(v) => {
                if let Some(offset) = v.as_u32() {
                    offset
                } else {
                    return Err(EntryError::InvalidValue("invalid gps offset").into());
                }
            }
            Err(e) => return Err(e.clone().into()),
        };
        let root = iter.active_ifd0();
        if offset as usize >= root.input.len() {
            return Err(crate::Error::Malformed {
                kind: crate::error::MalformedKind::IfdEntry,
                message: "GPSInfo offset out of range".into(),
            });
        }

        let mut gps_subifd = IfdIter::try_new(
            gps.ifd().as_usize(),
            root.input.clone(),
            root.header.clone(),
            offset as usize,
            root.tz.clone(),
        )?
        .tag_code(ExifTag::GPSInfo.code());
        Ok(gps_subifd.parse_gps_info())
    }

    /// Internal-only setter used by [`crate::MediaParser::parse_exif`] to
    /// stamp the iterator with content-detected embedded-track information.
    pub(crate) fn set_has_embedded_track(&mut self, v: bool) {
        self.has_embedded_track = v;
    }

    /// Whether the source file is known to embed a paired media track that
    /// `parse_exif` did *not* surface — a Pixel/Google or Samsung Galaxy
    /// Motion Photo (JPEG with `GCamera:MotionPhoto` XMP and an MP4
    /// trailer). Use [`crate::MediaParser::parse_track`] on the same
    /// source to extract the embedded track.
    ///
    /// **Content-detected, not MIME-guessed**: returns `true` only when
    /// the parser observes concrete signals during `parse_exif`
    /// (`GCamera:MotionPhoto="1"` plus a `Container:Directory` /
    /// `MotionPhotoOffset` / `MicroVideoOffset`). A plain JPEG or HEIC
    /// without such signals returns `false`.
    ///
    /// **Coverage**: Pixel/Google Motion Photos and Samsung Galaxy
    /// Motion Photos that use the Adobe XMP Container directory format
    /// (JPEG variants).
    pub fn has_embedded_track(&self) -> bool {
        self.has_embedded_track
    }

    /// Deprecated alias for [`Self::has_embedded_track`].
    #[deprecated(
        since = "3.1.0",
        note = "renamed to `has_embedded_track`; the original `has_embedded_media` was too vague and lumped in still-image previews"
    )]
    pub fn has_embedded_media(&self) -> bool {
        self.has_embedded_track()
    }
}

/// Lazy yield from [`ExifIter`]. Carries a *value xor error* invariant —
/// every entry holds exactly one of [`Self::value`] or [`Self::error`].
///
/// # Why private fields?
///
/// Public fields would let callers construct nonsense like `value=Some,
/// error=Some`. Private fields + getters preserve the invariant while
/// exposing the natural API: [`Self::result`] for borrowed access,
/// [`Self::into_result`] for ownership transfer (consumes `self`, no panic
/// path).
#[derive(Clone)]
pub struct ExifIterEntry {
    ifd: IfdIndex,
    kind: IfdKind,
    tag: TagOrCode,
    res: Result<EntryValue, crate::error::EntryError>,
}

impl ExifIterEntry {
    /// IFD this entry was found in (`IfdIndex::MAIN` for the primary image).
    pub fn ifd(&self) -> IfdIndex {
        self.ifd
    }

    /// IFD *namespace* this entry was found in. Pair with [`Self::ifd`] to
    /// identify an entry unambiguously: the same code means different things
    /// in different namespaces.
    pub fn ifd_kind(&self) -> IfdKind {
        self.kind
    }

    /// Recognized tag, or raw `u16` code if not in [`ExifTag`].
    pub fn tag(&self) -> TagOrCode {
        self.tag
    }

    /// Borrow the value. `None` iff this entry hit a parse error.
    pub fn value(&self) -> Option<&EntryValue> {
        self.res.as_ref().ok()
    }

    /// Borrow the error. `None` iff this entry parsed successfully.
    pub fn error(&self) -> Option<&crate::error::EntryError> {
        self.res.as_ref().err()
    }

    /// Borrow either value or error, mirroring the underlying invariant.
    pub fn result(&self) -> Result<&EntryValue, &crate::error::EntryError> {
        self.res.as_ref()
    }

    /// Consume self and return the value or error. No second-call panic
    /// path (the entry is moved out).
    pub fn into_result(self) -> Result<EntryValue, crate::error::EntryError> {
        self.res
    }

    pub(crate) fn make_ok(ifd: usize, kind: IfdKind, tag: TagOrCode, v: EntryValue) -> Self {
        Self {
            ifd: IfdIndex::new(ifd),
            kind,
            tag,
            res: Ok(v),
        }
    }
}

impl std::fmt::Debug for ExifIterEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let value = match &self.res {
            Ok(v) => format!("{v}"),
            Err(e) => format!("{e:?}"),
        };
        f.debug_struct("ExifIterEntry")
            .field("ifd", &self.ifd)
            .field("kind", &self.kind)
            .field("tag", &self.tag)
            .field("value", &value)
            .finish()
    }
}

const MAX_IFD_DEPTH: usize = 8;

impl ExifIter {
    /// Attempt to load and start iterating the next additional TIFF block.
    /// Returns true if a new block was successfully loaded, false if no more blocks.
    fn load_next_block(&mut self) -> bool {
        let Some(root) = self.additional_blocks.get(self.current_block_index) else {
            return false;
        };
        self.ifds.push(root.clone());
        self.visited_offsets.clear();
        self.current_block_index += 1;
        true
    }

    /// Check if a tag should be included based on duplicate filtering.
    /// Returns true if the tag should be included, false if it's a duplicate.
    fn should_include_tag(&mut self, ifd_index: usize, kind: IfdKind, tag_code: u16) -> bool {
        let tag_key = (ifd_index, kind, tag_code);
        if self.encountered_tags.contains(&tag_key) {
            tracing::debug!(ifd_index, %kind, tag_code, "Skipping duplicate tag");
            false
        } else {
            self.encountered_tags.insert(tag_key);
            true
        }
    }
}

impl Iterator for ExifIter {
    type Item = ExifIterEntry;

    #[tracing::instrument(skip_all)]
    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if self.ifds.is_empty() {
                // Current block exhausted, try to load next additional block
                if !self.load_next_block() {
                    tracing::debug!(?self, "all IFDs and blocks have been parsed");
                    return None;
                }
                // Continue with the newly loaded block
                continue;
            }

            if self.ifds.len() > MAX_IFD_DEPTH {
                let depth = self.ifds.len();
                self.ifds.clear();
                tracing::error!(
                    ifds_depth = depth,
                    "ifd depth is too deep, just go back to ifd0"
                );
                self.ifds.push(self.active_ifd0().clone());
            }

            let mut ifd = self.ifds.pop()?;
            let cur_ifd_idx = ifd.ifd_idx;
            // A pointer entry belongs to the directory that *holds* it, not to
            // the one it points at -- capture before `ifd` is moved below.
            let parent_kind = ifd.kind;
            match ifd.next() {
                Some((tag_code, entry)) => {
                    tracing::debug!(ifd = ifd.ifd_idx, ?tag_code, "next tag entry");

                    match entry {
                        IfdEntry::IfdNew(new_ifd) => {
                            if new_ifd.offset > 0 {
                                if self.visited_offsets.contains(&new_ifd.offset) {
                                    // Ignore repeated ifd parsing to avoid dead looping
                                    continue;
                                }
                                self.visited_offsets.insert(new_ifd.offset);
                            }

                            let is_subifd = if new_ifd.ifd_idx == ifd.ifd_idx {
                                // Push the current ifd before enter sub-ifd.
                                self.ifds.push(ifd);
                                tracing::debug!(?tag_code, ?new_ifd, "got new SUB-IFD");
                                true
                            } else {
                                // Otherwise this is a next ifd. It means that the
                                // current ifd has been parsed, so we don't need to
                                // push it.
                                tracing::debug!("IFD{} parsing completed", cur_ifd_idx);
                                tracing::debug!(?new_ifd, "got new IFD");
                                false
                            };

                            let (ifd_idx, offset) = (new_ifd.ifd_idx, new_ifd.offset);
                            self.ifds.push(new_ifd);

                            if is_subifd {
                                // Check for duplicates before returning sub-ifd entry
                                let tc = tag_code.unwrap();
                                if !self.should_include_tag(ifd_idx, parent_kind, tc.code()) {
                                    continue;
                                }
                                // Return sub-ifd as an entry
                                return Some(ExifIterEntry::make_ok(
                                    ifd_idx,
                                    parent_kind,
                                    tc,
                                    EntryValue::U32(offset as u32),
                                ));
                            }
                        }
                        IfdEntry::Entry(v) => {
                            let tc = tag_code.unwrap();
                            // Check for duplicates before returning entry
                            if !self.should_include_tag(ifd.ifd_idx, ifd.kind, tc.code()) {
                                self.ifds.push(ifd);
                                continue;
                            }
                            // An Apple maker note is yielded as is, then its
                            // IFD is iterated like a sub-IFD.
                            let maker_note = ifd.apple_maker_note(tc.code());
                            let res = Some(ExifIterEntry::make_ok(ifd.ifd_idx, ifd.kind, tc, v));
                            self.ifds.push(ifd);
                            if let Some(note) = maker_note {
                                tracing::debug!(?note, "got Apple maker note IFD");
                                self.ifds.push(note);
                            }
                            return res;
                        }
                        IfdEntry::Err(e) => {
                            tracing::warn!(?tag_code, ?e, "parse ifd entry error");
                            self.ifds.push(ifd);
                            continue;
                        }
                    }
                }
                None => continue,
            }
        }
    }
}

#[derive(Clone)]
pub(crate) struct IfdIter {
    ifd_idx: usize,
    tag_code: Option<TagOrCode>,
    /// Namespace of the entries this IFD yields, derived from `tag_code`
    /// (the tag that pointed here). A directory reached by following the
    /// IFD chain rather than a pointer is `Tiff`.
    kind: IfdKind,

    // starts from TIFF header
    input: Bytes,

    // ifd data offset
    offset: usize,

    header: TiffHeader,
    entry_num: u16,

    pub tz: TzOffsets,

    // Iterating status
    index: u16,
    pos: usize,
}

impl Debug for IfdIter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IfdIter")
            .field("ifd_idx", &self.ifd_idx)
            .field("kind", &self.kind)
            .field("tag", &self.tag_code)
            .field("data len", &self.input.len())
            .field("tz", &self.tz)
            .field("header", &self.header)
            .field("entry_num", &self.entry_num)
            .field("index", &self.index)
            .field("pos", &self.pos)
            .finish()
    }
}

impl IfdIter {
    pub fn tag_code_maybe(mut self, code: Option<u16>) -> Self {
        self.tag_code = code.map(|x| x.into());
        self.kind = Self::kind_for(code);
        self
    }

    pub fn tag_code(self, code: u16) -> Self {
        self.tag_code_maybe(Some(code))
    }

    /// Which namespace a sub-IFD pointer leads into. `None` (an IFD reached
    /// through the chain, not a pointer) stays in the TIFF namespace.
    fn kind_for(code: Option<u16>) -> IfdKind {
        match code {
            Some(c) if c == ExifTag::ExifOffset.code() => IfdKind::Exif,
            Some(c) if c == ExifTag::GPSInfo.code() => IfdKind::Gps,
            Some(c) if c == ExifTag::InteropOffset.code() => IfdKind::Interop,
            _ => IfdKind::Tiff,
        }
    }

    /// The IFD of the Apple maker note held by the entry that was just
    /// read, if that entry (`code`) is the Exif IFD's `MakerNote` and holds
    /// one. Offsets inside the note are relative to its start, so the new
    /// iterator gets the note's bytes as its input.
    fn apple_maker_note(&self, code: u16) -> Option<IfdIter> {
        if self.kind != IfdKind::Exif || code != ExifTag::MakerNote.code() {
            return None;
        }
        let entry_pos = self.pos.checked_sub(IFD_ENTRY_SIZE)?;
        let entry = self
            .input
            .slice_checked(entry_pos..entry_pos.checked_add(IFD_ENTRY_SIZE)?)?;
        let endian = self.header.endian;
        let (_, (data_format, size, offset)) = (
            complete::u16::<_, nom::error::Error<_>>(endian),
            complete::u32(endian),
            complete::u32(endian),
        )
            .parse(&entry[2..])
            .ok()?;
        // UNDEFINED, larger than the 4 bytes that fit in the entry.
        if DataFormat::try_from(data_format).ok()? != DataFormat::Undefined || size <= 4 {
            return None;
        }
        let start = offset as usize;
        let end = start.checked_add(size as usize)?;
        if end > self.input.len() {
            return None;
        }
        let note = self.input.slice(start..end);
        let header = super::apple::maker_note_header(&note)?;
        let offset = header.ifd0_offset as usize;
        let mut iter = IfdIter::try_new(self.ifd_idx, note, header, offset, self.tz.clone())
            .map_err(|e| tracing::warn!(?e, "Apple maker note IFD failed"))
            .ok()?;
        iter.tag_code = Some(code.into());
        iter.kind = IfdKind::AppleMakerNote;
        Some(iter)
    }

    fn is_gps_subifd(&self) -> bool {
        matches!(
            self.tag_code.as_ref().and_then(|t| t.tag()),
            Some(ExifTag::GPSInfo)
        )
    }

    #[allow(unused)]
    pub fn tag(mut self, tag: TagOrCode) -> Self {
        self.tag_code = Some(tag);
        self
    }

    #[tracing::instrument(skip(input))]
    pub fn try_new(
        ifd_idx: usize,
        input: Bytes,
        header: TiffHeader,
        offset: usize,
        tz: TzOffsets,
    ) -> crate::Result<Self> {
        if input.len() < 2 {
            return Err(crate::Error::Malformed {
                kind: crate::error::MalformedKind::TiffHeader,
                message: "ifd data too small to decode entry num".into(),
            });
        }
        // should use the complete header data to parse ifd entry num
        assert!(offset <= input.len());
        let ifd_data = input.slice(offset..);
        let (_, entry_num) =
            TiffHeader::parse_ifd_entry_num(&ifd_data, header.endian).map_err(|e| {
                crate::error::nom_err_to_malformed(e, crate::error::MalformedKind::TiffHeader)
            })?;

        Ok(Self {
            ifd_idx,
            tag_code: None,
            kind: IfdKind::Tiff,
            input,
            offset,
            header,
            entry_num,
            tz,
            // Skip the first two bytes, which is the entry num
            pos: offset + 2,
            index: 0,
        })
    }

    fn parse_tag_entry(&self, entry_data: &[u8]) -> Option<(u16, IfdEntry)> {
        let endian = self.header.endian;
        let (_, (tag, data_format, components_num, value_or_offset)) = (
            complete::u16::<_, nom::error::Error<_>>(endian),
            complete::u16(endian),
            complete::u32(endian),
            complete::u32(endian),
        )
            .parse(entry_data)
            .ok()?;

        // Tag 0 outside the GPS sub-IFD is treated as a sentinel for
        // zero-padded malformed IFDs (overstated `entry_num`) and aborts
        // iteration. Inside the GPS sub-IFD it is the legitimate
        // GPSVersionID — let it parse normally.
        if tag == 0 && !self.is_gps_subifd() {
            return None;
        }

        let df: DataFormat = match DataFormat::try_from(data_format) {
            Ok(df) => df,
            Err(bad) => {
                let t: TagOrCode = tag.into();
                tracing::warn!(tag = ?t, format = bad, "invalid entry data format");
                return Some((
                    tag,
                    IfdEntry::Err(EntryError::InvalidShape {
                        format: bad,
                        count: components_num,
                    }),
                ));
            }
        };
        let (tag, res) = self.parse_entry(tag, df, components_num, entry_data, value_or_offset);
        Some((tag, res))
    }

    fn get_data_pos(&self, value_or_offset: u32) -> usize {
        // value_or_offset.saturating_sub(self.offset)
        value_or_offset as usize
    }

    fn parse_entry(
        &self,
        tag: u16,
        data_format: DataFormat,
        components_num: u32,
        entry_data: &[u8],
        value_or_offset: u32,
    ) -> (u16, IfdEntry) {
        // get component_size according to data format
        let component_size = data_format.component_size();

        // get entry data
        let Some(size) = (components_num as usize).checked_mul(component_size) else {
            let start = self.get_data_pos(value_or_offset);
            tracing::warn!(
                "entry size overflow, tag: {:04x} components_num: {} component_size: {}",
                tag,
                components_num,
                component_size,
            );
            return (
                tag,
                IfdEntry::Err(EntryError::Truncated {
                    needed: usize::MAX,
                    available: self.input.len().saturating_sub(start),
                }),
            );
        };
        let data = if size <= 4 {
            &entry_data[8..8 + size] // Safe-slice
        } else {
            let start = self.get_data_pos(value_or_offset);
            let Some(data) = start
                .checked_add(size)
                .and_then(|end| self.input.slice_checked(start..end))
            else {
                tracing::warn!(
                    "entry data overflow, tag: {:04x} start: {:08x} size: {:08x} ifd data len {:08x}",
                    tag,
                    start,
                    size,
                    self.input.len(),
                );
                return (
                    tag,
                    IfdEntry::Err(EntryError::Truncated {
                        needed: size,
                        available: self.input.len().saturating_sub(start),
                    }),
                );
            };

            data
        };

        // Sub-IFD pointers are only meaningful in the standard namespaces;
        // a maker note's codes are its own.
        if SUBIFD_TAGS.contains(&tag) && self.kind != IfdKind::AppleMakerNote {
            if let Some(value) = self.new_ifd_iter(self.ifd_idx, value_or_offset, Some(tag)) {
                return (tag, value);
            }
        }

        // Resolve in this IFD's namespace so a vendor code that collides with
        // a standard one (e.g. 0x9003 in an Apple maker note) is not parsed
        // as that standard tag.
        let entry = EntryData {
            endian: self.header.endian,
            tag: ExifTag::from_code_in(self.kind, tag),
            data,
            data_format,
            components_num,
        };
        match EntryValue::parse(&entry, self.tz.for_tag(tag)) {
            Ok(v) => (tag, IfdEntry::Entry(v)),
            Err(e) => (tag, IfdEntry::Err(e)),
        }
    }

    fn new_ifd_iter(
        &self,
        ifd_idx: usize,
        value_or_offset: u32,
        tag: Option<u16>,
    ) -> Option<IfdEntry> {
        let offset = self.get_data_pos(value_or_offset);
        if offset < self.input.len() {
            match IfdIter::try_new(
                ifd_idx,
                self.input.clone(),
                self.header.to_owned(),
                offset,
                self.tz.clone(),
            ) {
                Ok(iter) => return Some(IfdEntry::IfdNew(iter.tag_code_maybe(tag))),
                Err(e) => {
                    tracing::warn!(?tag, ?e, "Create next/sub IFD failed");
                }
            }
            // return (
            //     tag,
            //     // IfdEntry::Ifd {
            //     //     idx: self.ifd_idx,
            //     //     offset: value_or_offset,
            //     // },
            //     IfdEntry::IfdNew(),
            // );
        }
        None
    }

    fn find_exif_iter(&self) -> Option<IfdIter> {
        let endian = self.header.endian;
        // find ExifOffset
        for i in 0..self.entry_num {
            let pos = self.pos + i as usize * IFD_ENTRY_SIZE;
            let (_, tag) =
                complete::u16::<_, nom::error::Error<_>>(endian)(&self.input[pos..]).ok()?;
            if tag == 0 {
                break;
            }
            if tag == ExifTag::ExifOffset.code() {
                let entry_data = self.input.slice_checked(pos..pos + IFD_ENTRY_SIZE)?;
                let (_, entry) = self.parse_tag_entry(entry_data)?;
                match entry {
                    IfdEntry::IfdNew(iter) => return Some(iter),
                    IfdEntry::Entry(_) | IfdEntry::Err(_) => return None,
                }
            }
        }
        None
    }

    fn scan_tz_offsets(&self) -> TzOffsets {
        let mut tz = TzOffsets::default();
        let endian = self.header.endian;
        for i in 0..self.entry_num {
            let pos = self.pos + i as usize * IFD_ENTRY_SIZE;
            let Some(entry_data) = self.input.slice_checked(pos..pos + IFD_ENTRY_SIZE) else {
                break;
            };
            let Ok((_, tag)) = complete::u16::<_, nom::error::Error<_>>(endian)(entry_data) else {
                break;
            };
            if tag == 0 {
                // Matches `parse_tag_entry`: tag 0 outside GPS sub-IFD is a
                // zero-padding sentinel that terminates IFD iteration.
                break;
            }
            let slot = match tag {
                t if t == ExifTag::OffsetTime.code() => &mut tz.modify,
                t if t == ExifTag::OffsetTimeOriginal.code() => &mut tz.original,
                t if t == ExifTag::OffsetTimeDigitized.code() => &mut tz.digitized,
                _ => continue,
            };
            if slot.is_none() {
                let Some((_, entry)) = self.parse_tag_entry(entry_data) else {
                    break;
                };
                *slot = entry
                    .as_str()
                    .filter(|x| is_valid_tz_str(x))
                    .map(|x| x.to_owned());
                if tz.modify.is_some() && tz.original.is_some() && tz.digitized.is_some() {
                    break;
                }
            }
        }
        tz
    }

    // Assume the current ifd is GPSInfo subifd.
    pub fn parse_gps_info(&mut self) -> Option<GPSInfo> {
        use crate::exif::gps::{Altitude, LatRef, LonRef, Speed, SpeedUnit};

        let mut latitude_ref = None;
        let mut latitude = None;
        let mut longitude_ref = None;
        let mut longitude = None;
        let mut altitude_ref = None;
        let mut altitude_value = None;
        let mut speed_unit = None;
        let mut speed_value = None;
        let mut has_data = false;

        for (tag, entry) in self {
            let Some(tag) = tag.and_then(|x| x.tag()) else {
                continue;
            };
            has_data = true;
            match tag {
                ExifTag::GPSLatitudeRef => {
                    latitude_ref = entry.as_char().and_then(LatRef::from_char);
                }
                ExifTag::GPSLongitudeRef => {
                    longitude_ref = entry.as_char().and_then(LonRef::from_char);
                }
                ExifTag::GPSAltitudeRef => {
                    altitude_ref = entry.as_u8();
                }
                ExifTag::GPSLatitude => {
                    if let Some(v) = entry.as_urational_slice() {
                        latitude = LatLng::try_from(v).ok();
                    } else if let Some(v) = entry.as_irational_slice() {
                        latitude = LatLng::try_from(v).ok();
                    }
                }
                ExifTag::GPSLongitude => {
                    if let Some(v) = entry.as_urational_slice() {
                        longitude = LatLng::try_from(v).ok();
                    } else if let Some(v) = entry.as_irational_slice() {
                        longitude = LatLng::try_from(v).ok();
                    }
                }
                ExifTag::GPSAltitude => {
                    if let Some(v) = entry.as_urational() {
                        altitude_value = Some(*v);
                    } else if let Some(v) = entry.as_irational() {
                        if let Ok(u) = URational::try_from(*v) {
                            altitude_value = Some(u);
                        }
                    }
                }
                ExifTag::GPSSpeedRef => {
                    speed_unit = entry.as_char().and_then(SpeedUnit::from_char);
                }
                ExifTag::GPSSpeed => {
                    if let Some(v) = entry.as_urational() {
                        speed_value = Some(*v);
                    } else if let Some(v) = entry.as_irational() {
                        if let Ok(u) = URational::try_from(*v) {
                            speed_value = Some(u);
                        }
                    }
                }
                _ => (),
            }
        }

        if !has_data {
            tracing::warn!("GPSInfo data not found");
            return None;
        }

        let altitude = match (altitude_ref, altitude_value) {
            (Some(0), Some(v)) => Altitude::AboveSeaLevel(v),
            (Some(1), Some(v)) => Altitude::BelowSeaLevel(v),
            _ => Altitude::Unknown,
        };

        let speed = match (speed_unit, speed_value) {
            (Some(unit), Some(value)) => Some(Speed { unit, value }),
            _ => None,
        };

        Some(GPSInfo {
            latitude_ref: latitude_ref.unwrap_or(LatRef::North),
            latitude: latitude.unwrap_or_default(),
            longitude_ref: longitude_ref.unwrap_or(LonRef::East),
            longitude: longitude.unwrap_or_default(),
            altitude,
            speed,
        })
    }
}

#[derive(Debug)]
pub(crate) enum IfdEntry {
    IfdNew(IfdIter), // ifd index
    Entry(EntryValue),
    Err(EntryError),
}

impl IfdEntry {
    pub fn as_u8(&self) -> Option<u8> {
        if let IfdEntry::Entry(EntryValue::U8(v)) = self {
            Some(*v)
        } else {
            None
        }
    }

    pub fn as_char(&self) -> Option<char> {
        if let IfdEntry::Entry(EntryValue::Text(s)) = self {
            s.chars().next()
        } else {
            None
        }
    }

    fn as_irational(&self) -> Option<&IRational> {
        if let IfdEntry::Entry(EntryValue::IRational(v)) = self {
            Some(v)
        } else {
            None
        }
    }

    fn as_irational_slice(&self) -> Option<&Vec<IRational>> {
        if let IfdEntry::Entry(EntryValue::IRationalArray(v)) = self {
            Some(v)
        } else {
            None
        }
    }

    fn as_urational(&self) -> Option<&URational> {
        if let IfdEntry::Entry(EntryValue::URational(v)) = self {
            Some(v)
        } else {
            None
        }
    }

    fn as_urational_slice(&self) -> Option<&Vec<URational>> {
        if let IfdEntry::Entry(EntryValue::URationalArray(v)) = self {
            Some(v)
        } else {
            None
        }
    }

    fn as_str(&self) -> Option<&str> {
        if let IfdEntry::Entry(e) = self {
            e.as_str()
        } else {
            None
        }
    }
}

/// Tags whose value is an offset to a nested IFD rather than data. Each one
/// opens a distinct tag namespace — see [`IfdKind`].
pub(crate) const SUBIFD_TAGS: &[u16] = &[
    ExifTag::ExifOffset.code(),
    ExifTag::GPSInfo.code(),
    ExifTag::InteropOffset.code(),
];

impl Iterator for IfdIter {
    type Item = (Option<TagOrCode>, IfdEntry);

    #[tracing::instrument(skip(self))]
    fn next(&mut self) -> Option<Self::Item> {
        tracing::debug!(
            ifd = self.ifd_idx,
            index = self.index,
            entry_num = self.entry_num,
            offset = format!("{:08x}", self.offset),
            pos = format!("{:08x}", self.pos),
            "next IFD entry"
        );
        if self.input.len() < self.pos + IFD_ENTRY_SIZE {
            return None;
        }

        let endian = self.header.endian;
        if self.index > self.entry_num {
            return None;
        }
        if self.index == self.entry_num && self.kind == IfdKind::AppleMakerNote {
            // A maker note holds a single IFD, there is no chain to follow.
            return None;
        }
        if self.index == self.entry_num {
            tracing::debug!(
                self.ifd_idx,
                self.index,
                pos = self.pos,
                "try to get next ifd"
            );
            self.index += 1;

            // next IFD offset
            let (_, offset) =
                complete::u32::<_, nom::error::Error<_>>(endian)(&self.input[self.pos..]).ok()?;

            if offset == 0 {
                // IFD parsing completed
                tracing::debug!(?self, "IFD parsing completed");
                return None;
            }

            return self
                .new_ifd_iter(self.ifd_idx + 1, offset, None)
                .map(|x| (None, x));
        }

        let entry_data = self
            .input
            .slice_checked(self.pos..self.pos + IFD_ENTRY_SIZE)?;
        self.index += 1;
        self.pos += IFD_ENTRY_SIZE;

        let (tag, res) = self.parse_tag_entry(entry_data)?;

        Some((Some(TagOrCode::from_code_in(self.kind, tag)), res)) // Safe-slice
    }
}

#[cfg(test)]
mod tests {

    use crate::exif::extract_exif_with_mime;
    use crate::exif::input_into_iter;
    use crate::file::MediaMimeImage;
    use crate::slice::SubsliceRange;
    use crate::testkit::read_sample;
    use crate::Exif;
    use test_case::test_case;

    #[test_case(
        "exif.jpg",
        "+08:00",
        "2023-07-09T20:36:33+08:00",
        MediaMimeImage::Jpeg
    )]
    #[test_case("exif-no-tz.jpg", "-", "2023-07-09 20:36:33", MediaMimeImage::Jpeg)]
    #[test_case("broken.jpg", "-", "2014-09-21 15:51:22", MediaMimeImage::Jpeg)]
    #[test_case(
        "exif.heic",
        "+08:00",
        "2022-07-22T21:26:32+08:00",
        MediaMimeImage::Heic
    )]
    #[test_case(
        "exif.avif",
        "+08:00",
        "2022-07-22T21:26:32+08:00",
        MediaMimeImage::Avif
    )]
    #[test_case("tif.tif", "-", "-", MediaMimeImage::Tiff)]
    #[test_case(
        "fujifilm_x_t1_01.raf.meta",
        "-",
        "2014-01-30 12:49:13",
        MediaMimeImage::Raf
    )]
    fn exif_iter_tz(path: &str, tz: &str, time: &str, img_type: MediaMimeImage) {
        let buf = read_sample(path).unwrap();
        let (data, _) = extract_exif_with_mime(img_type, &buf, None).unwrap();
        let range = data.and_then(|x| buf.subslice_in_range(x)).unwrap();
        let iter = input_into_iter(bytes::Bytes::from(buf).slice(range), None).unwrap();
        let expect = if tz == "-" {
            None
        } else {
            Some(tz.to_string())
        };
        assert_eq!(
            iter.active_ifd0()
                .tz
                .for_tag(crate::ExifTag::DateTimeOriginal.code()),
            &expect
        );
        let exif: Exif = iter.into();
        let value = exif.get(crate::ExifTag::DateTimeOriginal);
        if time == "-" {
            assert!(value.is_none());
        } else {
            let value = value.unwrap();
            assert_eq!(value.to_string(), time);
        }
    }

    #[test]
    fn ifd_index_constants() {
        use crate::IfdIndex;
        assert_eq!(IfdIndex::MAIN.as_usize(), 0);
        assert_eq!(IfdIndex::THUMBNAIL.as_usize(), 1);
    }

    #[test]
    fn ifd_index_roundtrip_via_new_and_as_usize() {
        use crate::IfdIndex;
        for raw in [0, 1, 2, 3, 7, 99] {
            assert_eq!(IfdIndex::new(raw).as_usize(), raw);
        }
    }

    #[test]
    fn ifd_index_equality_and_hash() {
        use crate::IfdIndex;
        use std::collections::HashSet;
        let mut set: HashSet<IfdIndex> = HashSet::new();
        set.insert(IfdIndex::MAIN);
        set.insert(IfdIndex::new(0)); // duplicate
        set.insert(IfdIndex::THUMBNAIL);
        assert_eq!(set.len(), 2);
    }

    #[test]
    fn ifd_index_display_format() {
        use crate::IfdIndex;
        assert_eq!(format!("{}", IfdIndex::MAIN), "ifd0");
        assert_eq!(format!("{}", IfdIndex::new(7)), "ifd7");
    }

    #[test]
    fn tag_or_code_for_known_tag_resolves_to_tag_variant() {
        use crate::{ExifTag, TagOrCode};
        let t: TagOrCode = ExifTag::Make.code().into();
        assert_eq!(t, TagOrCode::Tag(ExifTag::Make));
        assert_eq!(t.code(), ExifTag::Make.code());
    }

    #[test]
    fn tag_or_code_for_unknown_tag_resolves_to_unknown_variant() {
        use crate::TagOrCode;
        let t: TagOrCode = 0xffff_u16.into();
        assert_eq!(t, TagOrCode::Unknown(0xffff));
        assert_eq!(t.code(), 0xffff);
    }

    #[test]
    fn exif_entry_pub_fields_construct_and_destructure() {
        use crate::{EntryValue, ExifEntry, ExifTag, IfdIndex, TagOrCode};
        let val = EntryValue::Text("vivo X90 Pro+".into());
        let e = ExifEntry {
            ifd: IfdIndex::MAIN,
            tag: TagOrCode::Tag(ExifTag::Model),
            value: &val,
        };
        // Pub fields: just match.
        let ExifEntry { ifd, tag, value } = e;
        assert_eq!(ifd, IfdIndex::MAIN);
        assert_eq!(tag.code(), ExifTag::Model.code());
        assert!(matches!(value, EntryValue::Text(_)));
        // Copy works because EntryValue is borrowed.
        let _e2 = e;
        let _e3 = e;
    }

    #[test]
    fn exif_iter_entry_value_xor_error_invariant() {
        use crate::{MediaParser, MediaSource};
        let mut parser = MediaParser::new();
        let ms = MediaSource::open("testdata/exif.jpg").unwrap();
        for entry in parser.parse_exif(ms).unwrap() {
            // Exactly one of value / error is Some.
            let has_v = entry.value().is_some();
            let has_e = entry.error().is_some();
            assert!(has_v ^ has_e, "entry must be value xor error");
            // result() agrees with value()/error().
            match entry.result() {
                Ok(v) => assert_eq!(Some(v), entry.value()),
                Err(e) => assert_eq!(Some(e), entry.error()),
            }
        }
    }

    #[test]
    fn exif_iter_entry_into_result_consumes_self() {
        use crate::{MediaParser, MediaSource};
        let mut parser = MediaParser::new();
        let ms = MediaSource::open("testdata/exif.jpg").unwrap();
        let mut count_ok = 0usize;
        for entry in parser.parse_exif(ms).unwrap() {
            // into_result consumes; once consumed, we can't call any other
            // method (the entry is gone). This is the spec's panic-free
            // replacement for v2's take_result.
            if entry.into_result().is_ok() {
                count_ok += 1;
            }
        }
        assert!(count_ok > 0);
    }

    #[test]
    fn exif_iter_entry_tag_returns_tag_or_code() {
        use crate::{ExifTag, MediaParser, MediaSource, TagOrCode};
        let mut parser = MediaParser::new();
        let ms = MediaSource::open("testdata/exif.jpg").unwrap();
        let make_present = parser
            .parse_exif(ms)
            .unwrap()
            .any(|e| matches!(e.tag(), TagOrCode::Tag(ExifTag::Make)));
        assert!(make_present);
    }

    #[test]
    fn exif_iter_rewind_resets_iteration_state() {
        use crate::{MediaParser, MediaSource};
        let mut parser = MediaParser::new();
        let ms = MediaSource::open("testdata/exif.jpg").unwrap();
        let mut iter = parser.parse_exif(ms).unwrap();
        let first_count = iter.by_ref().count();
        assert!(first_count > 0);
        // Already exhausted.
        assert_eq!(iter.by_ref().count(), 0);
        iter.rewind();
        let after_rewind = iter.count();
        assert_eq!(first_count, after_rewind);
    }

    #[test]
    fn exif_iter_clone_rewound_yields_independent_full_iter() {
        use crate::{MediaParser, MediaSource};
        let mut parser = MediaParser::new();
        let ms = MediaSource::open("testdata/exif.jpg").unwrap();
        let mut iter = parser.parse_exif(ms).unwrap();
        let _consumed = iter.by_ref().take(2).count();
        let cloned = iter.clone_rewound();
        // cloned starts from entry 0 even though `iter` consumed 2 entries.
        let cloned_total = cloned.count();
        let remaining = iter.count();
        assert!(cloned_total > remaining);
    }

    #[test]
    fn exif_iter_parse_gps_returns_option_no_iteration_advance() {
        use crate::{MediaParser, MediaSource};
        let mut parser = MediaParser::new();
        let ms = MediaSource::open("testdata/exif.jpg").unwrap();
        let iter = parser.parse_exif(ms).unwrap();
        let gps = iter.parse_gps().unwrap();
        assert!(gps.is_some());
        // parse_gps doesn't drive the outer iterator.
        let count = iter.count();
        assert!(count > 0);
    }

    // Regression test for https://github.com/mindeng/nom-exif/issues/50:
    // GPS sub-IFDs whose first entry is GPSVersionID (tag 0x0000), as emitted
    // by Sony A7C2 HIF files. A previous defensive `tag == 0` short-circuit
    // in `parse_tag_entry` aborted iteration on that entry and discarded the
    // whole sub-IFD. This builds the minimal little-endian TIFF that triggers
    // it: IFD0 → GPSInfo → GPS sub-IFD with GPSVersionID up front.
    #[test]
    fn gps_subifd_first_entry_is_gpsversion_id_issue_50() {
        use crate::exif::exif_iter::input_into_iter;
        #[rustfmt::skip]
        let tiff: &[u8] = &[
            // TIFF header: little-endian, IFD0 at 0x08
            b'I', b'I', 0x2a, 0x00,
            0x08, 0x00, 0x00, 0x00,

            // IFD0 @ 0x08: 1 entry → GPSInfo pointer to GPS sub-IFD @ 0x1a
            0x01, 0x00,
            0x25, 0x88, 0x04, 0x00, 0x01, 0x00, 0x00, 0x00,
            0x1a, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00,                         // no IFD1

            // GPS sub-IFD @ 0x1a: 5 entries
            0x05, 0x00,
            // [0] GPSVersionID tag=0, BYTE×4, inline [2,3,0,0]
            0x00, 0x00, 0x01, 0x00, 0x04, 0x00, 0x00, 0x00,
            0x02, 0x03, 0x00, 0x00,
            // [1] GPSLatitudeRef tag=1, ASCII×2 "N\0"
            0x01, 0x00, 0x02, 0x00, 0x02, 0x00, 0x00, 0x00,
            b'N', 0x00, 0x00, 0x00,
            // [2] GPSLatitude tag=2, RATIONAL×3 @ 0x5c
            0x02, 0x00, 0x05, 0x00, 0x03, 0x00, 0x00, 0x00,
            0x5c, 0x00, 0x00, 0x00,
            // [3] GPSLongitudeRef tag=3, ASCII×2 "E\0"
            0x03, 0x00, 0x02, 0x00, 0x02, 0x00, 0x00, 0x00,
            b'E', 0x00, 0x00, 0x00,
            // [4] GPSLongitude tag=4, RATIONAL×3 @ 0x74
            0x04, 0x00, 0x05, 0x00, 0x03, 0x00, 0x00, 0x00,
            0x74, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00,                         // no next sub-IFD

            // GPSLatitude rational data @ 0x5c: 36/1, 0/1, 0/1
            0x24, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,

            // GPSLongitude rational data @ 0x74: 120/1, 0/1, 0/1
            0x78, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,
        ];

        let iter = input_into_iter(tiff.to_vec(), None).unwrap();

        // parse_gps recovers the full sub-IFD despite GPSVersionID being first.
        let gps = iter
            .parse_gps()
            .expect("parse_gps must succeed")
            .expect("GPS sub-IFD with GPSVersionID first must yield GPSInfo");
        assert_eq!(gps.latitude_decimal(), Some(36.0));
        assert_eq!(gps.longitude_decimal(), Some(120.0));

        // GPSVersionID itself is also surfaced through normal iteration —
        // tag 0 is no longer dropped inside the GPS sub-IFD.
        let tags: Vec<u16> = iter.map(|e| e.tag().code()).collect();
        assert!(
            tags.contains(&crate::ExifTag::GPSVersionID.code()),
            "GPSVersionID (tag 0) should be visible to iterators; got {tags:?}"
        );
    }

    /// Build a little-endian TIFF with the three date tags, all set to
    /// `2025:07:01 12:00:00`, and the given offset tags.
    fn tiff_with_offsets(offsets: &[(crate::ExifTag, &str)]) -> Vec<u8> {
        use crate::ExifTag::*;
        const DATE: &str = "2025:07:01 12:00:00";

        fn put_ifd(buf: &mut Vec<u8>, entries: &[(u16, &str)], exif_ifd: bool) {
            let count = entries.len() + exif_ifd as usize;
            let mut data_pos = buf.len() + 2 + count * 12 + 4;
            let mut data = Vec::new();
            buf.extend((count as u16).to_le_bytes());
            for (tag, text) in entries {
                let mut text = text.as_bytes().to_vec();
                text.push(0);
                buf.extend(tag.to_le_bytes());
                buf.extend(2u16.to_le_bytes());
                buf.extend((text.len() as u32).to_le_bytes());
                if text.len() > 4 {
                    buf.extend((data_pos as u32).to_le_bytes());
                    data_pos += text.len();
                    data.extend(text);
                } else {
                    text.resize(4, 0);
                    buf.extend(text);
                }
            }
            if exif_ifd {
                buf.extend(ExifOffset.code().to_le_bytes());
                buf.extend(4u16.to_le_bytes());
                buf.extend(1u32.to_le_bytes());
                buf.extend((data_pos as u32).to_le_bytes());
            }
            buf.extend(0u32.to_le_bytes());
            buf.extend(data);
        }

        let mut buf = b"II*\0\x08\0\0\0".to_vec();
        put_ifd(&mut buf, &[(ModifyDate.code(), DATE)], true);
        let mut entries = vec![(DateTimeOriginal.code(), DATE), (CreateDate.code(), DATE)];
        entries.extend(offsets.iter().map(|(tag, s)| (tag.code(), *s)));
        put_ifd(&mut buf, &entries, false);
        buf
    }

    // Expected offsets are for ModifyDate, DateTimeOriginal and CreateDate.
    // "" means that the date has no time zone.
    #[test_case(&[("OffsetTime", "+01:00"), ("OffsetTimeOriginal", "+02:00"), ("OffsetTimeDigitized", "+03:00")],
        ["+01:00", "+02:00", "+03:00"]; "own offsets")]
    #[test_case(&[("OffsetTime", "+01:00"), ("OffsetTimeOriginal", "+02:00"), ("OffsetTimeDigitized", "+03:00"), ("OffsetTime", "+04:00")],
        ["+01:00", "+02:00", "+03:00"]; "early break before trailing duplicate")]
    #[test_case(&[("OffsetTime", "-05:00"), ("OffsetTimeOriginal", "+05:30"), ("OffsetTimeDigitized", "-03:30")],
        ["-05:00", "+05:30", "-03:30"]; "negative and half-hour offsets")]
    #[test_case(&[("OffsetTime", "+01:00"), ("OffsetTimeOriginal", "+02:00")],
        ["+01:00", "+02:00", "+02:00"]; "no digitized offset")]
    #[test_case(&[("OffsetTimeOriginal", "+02:00"), ("OffsetTimeDigitized", "+03:00")],
        ["+02:00", "+02:00", "+03:00"]; "no modify offset")]
    #[test_case(&[("OffsetTime", "+01:00"), ("OffsetTimeDigitized", "+03:00")],
        ["+01:00", "+03:00", "+03:00"]; "no original offset")]
    #[test_case(&[("OffsetTimeOriginal", "+02:00")],
        ["+02:00", "+02:00", "+02:00"]; "only original offset")]
    #[test_case(&[("OffsetTime", "+01:00")],
        ["+01:00", "+01:00", "+01:00"]; "only modify offset")]
    #[test_case(&[("OffsetTime", "   :  "), ("OffsetTimeOriginal", "+02:00")],
        ["+02:00", "+02:00", "+02:00"]; "blank modify offset")]
    #[test_case(&[("OffsetTime", "+1:00"), ("OffsetTimeOriginal", "+02:00"), ("OffsetTimeDigitized", "UTC+3")],
        ["+02:00", "+02:00", "+02:00"]; "malformed offsets")]
    #[test_case(&[("OffsetTime", "   :  "), ("OffsetTimeOriginal", "   :  "), ("OffsetTimeDigitized", "+03:00")],
        ["+03:00", "+03:00", "+03:00"]; "only digitized offset is valid")]
    #[test_case(&[("OffsetTimeDigitized", "+03:00"), ("OffsetTimeOriginal", "   :  ")],
        ["+03:00", "+03:00", "+03:00"]; "blank original offset after digitized")]
    #[test_case(&[("OffsetTime", "+01:00"), ("OffsetTimeOriginal", "UTC+2")],
        ["+01:00", "+01:00", "+01:00"]; "malformed original offset")]
    #[test_case(&[("OffsetTime", "   :  "), ("OffsetTime", "+01:00"), ("OffsetTime", "+04:00")],
        ["+01:00", "+01:00", "+01:00"]; "duplicate offsets")]
    #[test_case(&[("OffsetTime", "+01:0"), ("OffsetTimeOriginal", "+02:00")],
        ["+01:00", "+02:00", "+02:00"]; "offset without its last digit")]
    #[test_case(&[], ["", "", ""]; "no offsets")]
    fn dates_use_their_own_offset(offsets: &[(&str, &str)], expect: [&str; 3]) {
        use crate::ExifTag::*;
        let offsets: Vec<_> = offsets
            .iter()
            .map(|(name, s)| (name.parse().unwrap(), *s))
            .collect();
        let exif: Exif = input_into_iter(tiff_with_offsets(&offsets), None)
            .unwrap()
            .into();
        let actual = [ModifyDate, DateTimeOriginal, CreateDate].map(|tag| {
            let date = exif.get(tag).unwrap().as_datetime().unwrap();
            assert_eq!(date.into_naive().to_string(), "2025-07-01 12:00:00");
            date.aware()
                .map(|t| t.offset().to_string())
                .unwrap_or_default()
        });
        assert_eq!(actual, expect);
    }

    /// Map tag code -> IfdKind for every entry a file yields.
    fn kinds_by_code(path: &str) -> std::collections::HashMap<u16, crate::IfdKind> {
        use crate::{ExifIter, MediaParser, MediaSource};
        let mut parser = MediaParser::new();
        let ms = MediaSource::open(path).unwrap();
        let iter: ExifIter = parser.parse_exif(ms).unwrap();
        iter.map(|e| (e.tag().code(), e.ifd_kind())).collect()
    }

    #[test]
    fn entries_report_the_ifd_namespace_they_came_from() {
        use crate::{ExifTag, IfdKind};
        let kinds = kinds_by_code("./testdata/exif.jpg");

        assert_eq!(kinds[&ExifTag::Make.code()], IfdKind::Tiff);
        assert_eq!(kinds[&ExifTag::DateTimeOriginal.code()], IfdKind::Exif);
        assert_eq!(kinds[&ExifTag::GPSLatitude.code()], IfdKind::Gps);
    }

    #[test]
    fn subifd_pointer_entries_belong_to_the_parent_namespace() {
        use crate::{ExifTag, IfdKind};
        let kinds = kinds_by_code("./testdata/exif.jpg");

        // The pointer lives in IFD0, only what it points *at* is Exif/GPS.
        assert_eq!(kinds[&ExifTag::ExifOffset.code()], IfdKind::Tiff);
        assert_eq!(kinds[&ExifTag::GPSInfo.code()], IfdKind::Tiff);
    }

    #[test]
    fn thumbnail_ifd_entries_are_tiff_namespace() {
        use crate::{ExifIter, IfdIndex, IfdKind, MediaParser, MediaSource};
        let mut parser = MediaParser::new();
        let ms = MediaSource::open("./testdata/exif.jpg").unwrap();
        let iter: ExifIter = parser.parse_exif(ms).unwrap();
        let thumb: Vec<_> = iter.filter(|e| e.ifd() == IfdIndex::THUMBNAIL).collect();

        assert!(!thumb.is_empty(), "exif.jpg should have a thumbnail IFD");
        for e in thumb {
            assert_eq!(e.ifd_kind(), IfdKind::Tiff, "entry {:?}", e.tag());
        }
    }

    #[test]
    fn cr3_rewind_and_clone_rewound_preserve_primary_block() {
        use crate::{ExifIter, ExifTag, MediaParser, MediaSource};
        let mut parser = MediaParser::new();
        let ms = MediaSource::open("./testdata/canon-r6.cr3").unwrap();
        let mut iter: ExifIter = parser.parse_exif(ms).unwrap();

        let collect_entries = |it: ExifIter| {
            it.map(|e| (e.tag().code(), e.value().map(|v| v.to_string())))
                .collect::<Vec<_>>()
        };

        let first = collect_entries(iter.clone_rewound());
        // Exhaust `iter` so `load_next_block` advances into CMT2.
        let consumed: Vec<_> = iter
            .by_ref()
            .map(|e| (e.tag().code(), e.value().map(|v| v.to_string())))
            .collect();
        assert_eq!(consumed, first);
        assert!(
            first.iter().any(|(c, _)| *c == ExifTag::Make.code()),
            "expected CMT1 tag Make"
        );
        assert!(
            first
                .iter()
                .any(|(c, _)| *c == ExifTag::DateTimeOriginal.code()),
            "expected CMT2 tag DateTimeOriginal"
        );

        let after_clone = collect_entries(iter.clone_rewound());
        assert_eq!(after_clone, first);

        iter.rewind();
        let after_rewind = collect_entries(iter);
        assert_eq!(after_rewind, first);
    }

    #[test]
    fn cr3_missing_or_invalid_cmt2_preserves_primary_dates() {
        use crate::ExifTag::{ModifyDate, OffsetTime};
        let primary = bytes::Bytes::from(tiff_with_offsets(&[(OffsetTime, "+01:00")]));
        for extra in [None, Some(bytes::Bytes::from_static(b"bad TIFF"))] {
            let iter = super::ExifIter::from_cr3(Some(primary.clone()), extra).unwrap();
            let exif: Exif = iter.into();
            assert_eq!(
                exif.get(ModifyDate).unwrap().to_string(),
                "2025-07-01T12:00:00+01:00"
            );
        }
    }

    #[test]
    fn additional_block_syncs_tz_and_gps_buffer() {
        use crate::exif::gps::{LatLng, LatRef, LonRef};
        use crate::values::URational;
        use crate::ExifTag::*;

        // Primary block (34 bytes): intentionally shorter than Block 1's GPS
        // sub-IFD offset (64) so reading Block 0 with Block 1's offset fails.
        let mut block0 = b"II*\0\x08\0\0\0".to_vec();
        block0.extend(1u16.to_le_bytes());
        block0.extend(Make.code().to_le_bytes());
        block0.extend(2u16.to_le_bytes()); // ASCII
        block0.extend(8u32.to_le_bytes()); // "Primary\0"
        block0.extend(26u32.to_le_bytes());
        block0.extend(0u32.to_le_bytes()); // next IFD
        block0.extend(b"Primary\0");
        assert_eq!(block0.len(), 34);

        // Additional block (big-endian): IFD0 -> ExifOffset (38) + GPSInfo (64).
        // Using big-endian (`MM`) here also ensures `tiff_header` endianness is
        // synced on `load_next_block` and restored on `rewind`/`clone_rewound`.
        let mut block1 = b"MM\0*\0\0\0\x08".to_vec();
        block1.extend(2u16.to_be_bytes());
        block1.extend(ExifOffset.code().to_be_bytes());
        block1.extend(4u16.to_be_bytes());
        block1.extend(1u32.to_be_bytes());
        block1.extend(38u32.to_be_bytes());
        block1.extend(GPSInfo.code().to_be_bytes());
        block1.extend(4u16.to_be_bytes());
        block1.extend(1u32.to_be_bytes());
        block1.extend(64u32.to_be_bytes());
        block1.extend(0u32.to_be_bytes()); // next IFD
        assert_eq!(block1.len(), 38);

        // Exif sub-IFD at 38 with OffsetTimeOriginal = "+05:00\0" at 56.
        block1.extend(1u16.to_be_bytes());
        block1.extend(OffsetTimeOriginal.code().to_be_bytes());
        block1.extend(2u16.to_be_bytes());
        block1.extend(7u32.to_be_bytes());
        block1.extend(56u32.to_be_bytes());
        block1.extend(0u32.to_be_bytes()); // next IFD
        assert_eq!(block1.len(), 56);
        block1.extend(b"+05:00\0\0");
        assert_eq!(block1.len(), 64);

        // GPS sub-IFD at 64: 4 entries -> rationals at 118 and 142.
        block1.extend(4u16.to_be_bytes());
        block1.extend(GPSLatitudeRef.code().to_be_bytes());
        block1.extend(2u16.to_be_bytes());
        block1.extend(2u32.to_be_bytes());
        block1.extend(b"N\0\0\0");
        block1.extend(GPSLatitude.code().to_be_bytes());
        block1.extend(5u16.to_be_bytes());
        block1.extend(3u32.to_be_bytes());
        block1.extend(118u32.to_be_bytes());
        block1.extend(GPSLongitudeRef.code().to_be_bytes());
        block1.extend(2u16.to_be_bytes());
        block1.extend(2u32.to_be_bytes());
        block1.extend(b"E\0\0\0");
        block1.extend(GPSLongitude.code().to_be_bytes());
        block1.extend(5u16.to_be_bytes());
        block1.extend(3u32.to_be_bytes());
        block1.extend(142u32.to_be_bytes());
        block1.extend(0u32.to_be_bytes()); // next IFD
        assert_eq!(block1.len(), 118);

        for (n, d) in [(10u32, 1u32), (20, 1), (30, 1), (40, 1), (50, 1), (0, 1)] {
            block1.extend(n.to_be_bytes());
            block1.extend(d.to_be_bytes());
        }

        let mut iter = super::ExifIter::from_cr3(Some(block0.into()), Some(block1.into())).unwrap();

        let expected_lat = LatLng {
            degrees: URational::new(10, 1),
            minutes: URational::new(20, 1),
            seconds: URational::new(30, 1),
        };
        let expected_lon = LatLng {
            degrees: URational::new(40, 1),
            minutes: URational::new(50, 1),
            seconds: URational::new(0, 1),
        };

        let gps = iter.parse_gps().unwrap().unwrap();
        assert_eq!(gps.latitude_ref, LatRef::North);
        assert_eq!(gps.longitude_ref, LonRef::East);
        assert_eq!(gps.latitude, expected_lat);
        assert_eq!(gps.longitude, expected_lon);

        // Exhaust iterator so Block 1 becomes the active block.
        assert!(iter.by_ref().count() > 0);
        assert_eq!(
            iter.active_ifd0().header.endian,
            nom::number::Endianness::Big
        );
        assert_eq!(
            iter.active_ifd0().tz.for_tag(DateTimeOriginal.code()),
            &Some("+05:00".to_string())
        );

        // Calling parse_gps() after exhaustion still recovers Block 0 then Block 1.
        let gps_after = iter.parse_gps().unwrap().unwrap();
        assert_eq!(gps_after.latitude, expected_lat);
        assert_eq!(gps_after.longitude, expected_lon);

        // Rewinding restores the primary block with its inherited CR3 offset.
        iter.rewind();
        assert_eq!(
            iter.active_ifd0().header.endian,
            nom::number::Endianness::Little
        );
        assert_eq!(
            iter.active_ifd0()
                .tz
                .for_tag(DateTimeOriginal.code())
                .as_deref(),
            Some("+05:00")
        );
        let first = iter.next().unwrap();
        assert_eq!(first.tag().tag(), Some(Make));
        assert_eq!(first.value().and_then(|v| v.as_str()), Some("Primary"));
    }

    #[test]
    fn find_tz_offsets_stops_at_zero_tag_sentinel() {
        use crate::ExifTag::*;
        const DATE: &[u8] = b"2025:07:01 12:00:00\0";

        let mut buf = b"II*\0\x08\0\0\0".to_vec();
        // IFD0 at 8: ModifyDate + ExifOffset(58).
        buf.extend(2u16.to_le_bytes());
        buf.extend(ModifyDate.code().to_le_bytes());
        buf.extend(2u16.to_le_bytes());
        buf.extend((DATE.len() as u32).to_le_bytes());
        buf.extend(38u32.to_le_bytes());
        buf.extend(ExifOffset.code().to_le_bytes());
        buf.extend(4u16.to_le_bytes());
        buf.extend(1u32.to_le_bytes());
        buf.extend(58u32.to_le_bytes());
        buf.extend(0u32.to_le_bytes()); // next IFD
        assert_eq!(buf.len(), 38);
        buf.extend(DATE);
        assert_eq!(buf.len(), 58);

        // Exif sub-IFD at 58: DateTimeOriginal, zero sentinel, OffsetTimeOriginal.
        buf.extend(3u16.to_le_bytes());
        buf.extend(DateTimeOriginal.code().to_le_bytes());
        buf.extend(2u16.to_le_bytes());
        buf.extend((DATE.len() as u32).to_le_bytes());
        buf.extend(100u32.to_le_bytes());
        buf.extend([0u8; 12]); // tag == 0 sentinel
        buf.extend(OffsetTimeOriginal.code().to_le_bytes());
        buf.extend(2u16.to_le_bytes());
        buf.extend(7u32.to_le_bytes());
        buf.extend(120u32.to_le_bytes());
        buf.extend(0u32.to_le_bytes()); // next IFD
        assert_eq!(buf.len(), 100);
        buf.extend(DATE);
        assert_eq!(buf.len(), 120);
        buf.extend(b"+02:00\0");

        let iter = input_into_iter(buf, None).unwrap();
        assert_eq!(
            iter.active_ifd0().tz.for_tag(DateTimeOriginal.code()),
            &None
        );
        let exif: Exif = iter.into();
        let date = exif.get(DateTimeOriginal).unwrap().as_datetime().unwrap();
        assert!(date.aware().is_none());
    }

    #[test]
    fn parse_entry_overflow_returns_truncated_error() {
        use crate::error::EntryError;
        use crate::exif::exif_iter::{IfdEntry, IfdIter};
        use crate::ExifTag::Make;

        for (data_format, components_num, value_or_offset, expect_available) in [
            (5u16 /* URational, 8B */, u32::MAX, u32::MAX, 0usize),
            (5u16 /* URational, 8B */, u32::MAX, 0u32, 26usize),
            (2u16 /* ASCII, 1B */, 8u32, u32::MAX, 0usize),
        ] {
            let mut buf = b"II*\0\x08\0\0\0".to_vec();
            buf.extend(1u16.to_le_bytes());
            buf.extend(Make.code().to_le_bytes());
            buf.extend(data_format.to_le_bytes());
            buf.extend(components_num.to_le_bytes());
            buf.extend(value_or_offset.to_le_bytes());
            buf.extend(0u32.to_le_bytes()); // next IFD
            assert_eq!(buf.len(), 26);

            let bytes = bytes::Bytes::from(buf.clone());
            let (_, header) = crate::exif::exif_exif::TiffHeader::parse(&bytes).unwrap();
            let mut ifd =
                IfdIter::try_new(0, bytes, header, 8, super::TzOffsets::default()).unwrap();
            match ifd.next() {
                Some((_, IfdEntry::Err(EntryError::Truncated { needed, available }))) => {
                    assert_eq!(available, expect_available);
                    if data_format == 2 {
                        assert_eq!(needed, 8);
                    }
                }
                other => {
                    panic!("expected EntryError::Truncated for ({data_format}, {components_num}, {value_or_offset}), got {other:?}")
                }
            }

            let exif: Exif = input_into_iter(buf, None).unwrap().into();
            assert!(exif.get(Make).is_none());
        }
    }
}
