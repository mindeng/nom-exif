//! Apple maker notes (iPhone/iPad photos).
//!
//! The `MakerNote` (`0x927c`) of an Apple device starts with the signature
//! `Apple iOS\0`, a 2-byte version and a byte-order mark (`MM` or `II`),
//! followed by one plain IFD at offset 14. Value offsets are relative to the
//! start of the maker note, not to the TIFF header. Its entries are exposed
//! in the [`IfdKind::AppleMakerNote`](crate::IfdKind::AppleMakerNote)
//! namespace; [`AppleTag`] names the well-known ones.

use std::fmt::Display;

use bytes::Bytes;
use nom::number::Endianness;

use super::TiffHeader;

/// Signature at the start of an Apple maker note.
const SIGNATURE: &[u8] = b"Apple iOS\0";

/// Offset of the IFD within the maker note: signature (10), version (2),
/// byte-order mark (2).
const IFD_OFFSET: u32 = 14;

/// The TIFF header to read an Apple maker note with, or `None` if `note` is
/// not one.
///
/// The returned header's `ifd0_offset` is relative to the start of `note`,
/// as are the value offsets inside it.
pub(crate) fn maker_note_header(note: &Bytes) -> Option<TiffHeader> {
    if !note.starts_with(SIGNATURE) {
        return None;
    }
    let endian = match note.get(12..14)? {
        b"MM" => Endianness::Big,
        b"II" => Endianness::Little,
        _ => return None,
    };
    // The entry count must be there too.
    if note.len() < IFD_OFFSET as usize + 2 {
        return None;
    }
    Some(TiffHeader {
        endian,
        ifd0_offset: IFD_OFFSET,
    })
}

/// Well-known tags of the Apple maker note
/// ([`IfdKind::AppleMakerNote`](crate::IfdKind::AppleMakerNote)), named
/// after [ExifTool's Apple tags](https://exiftool.org/TagNames/Apple.html).
///
/// Entries in that namespace are yielded with
/// [`TagOrCode::Unknown`](crate::TagOrCode::Unknown) codes, since
/// [`crate::ExifTag`] only covers the standard namespaces; use
/// [`Self::from_code`] to name them, or [`crate::Exif::get_apple`] to look
/// one up.
///
/// Marked `#[non_exhaustive]`: more tags may be added.
///
/// ```rust
/// use nom_exif::AppleTag;
///
/// assert_eq!(AppleTag::ContentIdentifier.code(), 0x0011);
/// assert_eq!(AppleTag::from_code(0x0011), Some(AppleTag::ContentIdentifier));
/// assert_eq!(AppleTag::ContentIdentifier.to_string(), "ContentIdentifier");
/// ```
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum AppleTag {
    /// `int32s`, the maker note version.
    MakerNoteVersion,
    /// `rational64s[3]`, the acceleration vector in units of g.
    AccelerationVector,
    /// `int32s`, 3 = HDR image, 4 = original image.
    HdrImageType,
    /// `string`, the same for all images of a burst.
    BurstUuid,
    /// `string`, links a Live Photo's still image with its video (the
    /// video's QuickTime `com.apple.quicktime.content.identifier`).
    ContentIdentifier,
    /// `int32s`, 1 = ProRAW, 2 = Portrait, 10 = Photo, 11 = Manual Focus,
    /// 12 = Scene.
    ImageCaptureType,
    /// `string`, a unique ID of the image.
    ImageUniqueId,
    /// `string`, the photo's identifier.
    PhotoIdentifier,
    /// `int32s`, 0 = back wide angle, 1 = back normal, 6 = front.
    CameraType,
}

impl AppleTag {
    const ALL: [AppleTag; 9] = [
        AppleTag::MakerNoteVersion,
        AppleTag::AccelerationVector,
        AppleTag::HdrImageType,
        AppleTag::BurstUuid,
        AppleTag::ContentIdentifier,
        AppleTag::ImageCaptureType,
        AppleTag::ImageUniqueId,
        AppleTag::PhotoIdentifier,
        AppleTag::CameraType,
    ];

    /// The tag's code in the Apple maker note IFD.
    pub const fn code(self) -> u16 {
        match self {
            AppleTag::MakerNoteVersion => 0x0001,
            AppleTag::AccelerationVector => 0x0008,
            AppleTag::HdrImageType => 0x000a,
            AppleTag::BurstUuid => 0x000b,
            AppleTag::ContentIdentifier => 0x0011,
            AppleTag::ImageCaptureType => 0x0014,
            AppleTag::ImageUniqueId => 0x0015,
            AppleTag::PhotoIdentifier => 0x002b,
            AppleTag::CameraType => 0x002e,
        }
    }

    /// The tag with `code`, if it is a known one.
    pub fn from_code(code: u16) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.code() == code)
    }

    fn name(self) -> &'static str {
        match self {
            AppleTag::MakerNoteVersion => "MakerNoteVersion",
            AppleTag::AccelerationVector => "AccelerationVector",
            AppleTag::HdrImageType => "HDRImageType",
            AppleTag::BurstUuid => "BurstUUID",
            AppleTag::ContentIdentifier => "ContentIdentifier",
            AppleTag::ImageCaptureType => "ImageCaptureType",
            AppleTag::ImageUniqueId => "ImageUniqueID",
            AppleTag::PhotoIdentifier => "PhotoIdentifier",
            AppleTag::CameraType => "CameraType",
        }
    }
}

impl Display for AppleTag {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_round_trip() {
        for tag in AppleTag::ALL {
            assert_eq!(AppleTag::from_code(tag.code()), Some(tag));
        }
        assert_eq!(AppleTag::from_code(0x0002), None);
        assert_eq!(AppleTag::BurstUuid.to_string(), "BurstUUID");
    }

    #[test]
    fn header() {
        let big = Bytes::from_static(b"Apple iOS\0\0\x01MM\0\0");
        let h = maker_note_header(&big).unwrap();
        assert!(h.endian == Endianness::Big);
        assert_eq!(h.ifd0_offset, 14);
        let little = Bytes::from_static(b"Apple iOS\0\0\x01II\0\0");
        assert!(maker_note_header(&little).unwrap().endian == Endianness::Little);

        // Not Apple, a bad byte-order mark, or too short for the entry count.
        assert!(maker_note_header(&Bytes::from_static(b"Nikon\0\x02\x10\0\0MM\0\0")).is_none());
        assert!(maker_note_header(&Bytes::from_static(b"Apple iOS\0\0\x01XX\0\0")).is_none());
        assert!(maker_note_header(&Bytes::from_static(b"Apple iOS\0\0\x01MM\0")).is_none());
        assert!(maker_note_header(&Bytes::from_static(b"Apple iOS\0")).is_none());
    }
}
