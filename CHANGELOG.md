# Changelog

## nom-exif v3.9.1 (2027-01-02)

### Fixed

- **GPS seconds carry in `LatLng::try_from_decimal_degrees`** — decimal
  degrees whose rounded seconds reach 60.00" (such as `12.35`, which is
  slightly below 0.35 in `f64`, or values near a whole minute/degree like
  `10.9999999`) now carry cleanly into minutes and degrees instead of
  producing `60.00"` in the seconds slot. This also fixes ISO 6709 parsing
  via `GPSInfo::from_str`. Thanks @sujal712 for
  [#77](https://github.com/mindeng/nom-exif/pull/77).
- **SPDX license metadata in `Cargo.toml`** — replaced
  `license-file = "LICENSE"` with `license = "MIT"` so crates.io and
  license checkers such as `cargo-deny` recognize the MIT license. The
  `LICENSE` file remains in the published crate. Thanks @morki for
  [#78](https://github.com/mindeng/nom-exif/pull/78).

## rexiftool v0.2.5 (2027-01-01)

### Added

- Text and JSON output now include Apple maker note entries from
  `nom-exif` 3.9.0. The `Apple.` prefix distinguishes keys such as
  `Apple.ContentIdentifier` and `Apple.Unknown(0x001f)` from GPS and
  other EXIF tags with the same codes. Existing GPS keys keep their names.

## nom-exif v3.9.0 (2027-01-01)

### Added

- **Apple maker notes** — the IFD inside the `MakerNote` of iPhone/iPad
  photos (`Apple iOS` signature) is now parsed, and its entries are yielded
  in the new `IfdKind::AppleMakerNote` namespace (lazy and eager paths,
  `ifd()` = the main image). The new `AppleTag` enum names well-known tags
  such as `ContentIdentifier` (`0x0011`, which pairs a Live Photo's still
  image with its video), `BurstUuid` and `PhotoIdentifier`, and
  `Exif::get_apple(AppleTag)` looks one up. The `MakerNote` entry itself is
  still yielded with its raw bytes, and code-only lookups
  (`Exif::get_by_code`) do not scan the new namespace. Offsets inside the
  note are relative to its start. The parser skips sub-IFD pointers and
  next-IFD links inside it. Thanks @morki for
  [#76](https://github.com/mindeng/nom-exif/pull/76).
- **Signed 32-bit arrays** — `SLONG` entries with more than one component
  are now decoded as the new `EntryValue::I32Array` (with
  `EntryValue::as_i32_slice()`) instead of being dropped with an
  `InvalidShape` error. Apple's `AFPerformance` (`0x0023`) is one of them.

### Fixed

- **Tag semantics per IFD namespace** — value decoding resolves the tag in
  the entry's own IFD namespace, so date parsing applies only to the real
  `ModifyDate`, `DateTimeOriginal` and `CreateDate` tags. A vendor or GPS
  code that shares their number is decoded by its data format.

## nom-exif v3.8.4 (2026-12-31)

### Fixed

- **EXIF date offsets** — `ModifyDate`, `DateTimeOriginal`, and `CreateDate`
  now use `OffsetTime`, `OffsetTimeOriginal`, and `OffsetTimeDigitized`,
  respectively. If a matching offset is missing or invalid, the parser
  falls back to another valid offset when available.
  Thanks @conorbronsdon for [#75](https://github.com/mindeng/nom-exif/pull/75).
- **Canon CR3** — both synchronous and async parsers now read time zone
  offsets from CMT2 and apply them to dates in CMT1 and CMT2.
  `ExifIter::rewind()` and `clone_rewound()` return to the primary block,
  and GPS parsing uses the bytes and byte order of the block containing
  the GPS pointer.
- **32-bit TIFF parsing** — the parser checks IFD entry sizes and offsets
  for arithmetic overflow when reading malformed metadata.

### Performance

- The time zone scan skips unrelated EXIF values and stops once it finds
  all three valid offsets. `ExifIter` also stores less duplicate state.

## nom-exif v3.8.3 (2026-12-29)

### Fixed

- **Version 1 `mvhd` and `tkhd` boxes in MP4/MOV** — `mvhd` and `tkhd` boxes
  with `version == 1` store 64-bit timestamps and durations (ISO/IEC 14496-12),
  but were previously read as 32-bit, shifting subsequent fields and producing
  wrong `CreateDate`, `DurationMs`, `Width`, and `Height` values. Version 1
  boxes are now parsed with 64-bit fields, overflowing 64-bit `creation_time`
  values omit `CreateDate` instead of panicking, and unsupported box versions
  (`version > 1`) are rejected cleanly. Thanks @EnzoLaurenceau for
  [#74](https://github.com/mindeng/nom-exif/pull/74).

### Notes

- Minimum `chrono` dependency version is now `0.4.35` (for
  `Duration::try_seconds`).

## nom-exif v3.8.2 (2026-12-26)

### Fixed

- `EntryValue::try_as_float()` now converts `U64` values above `i64::MAX`
  to `f64`. Previously, it returned `None` for these values. Integers with an
  absolute value greater than 2⁵³ may lose precision during conversion.
  `try_as_integer()` still returns `None` for values above `i64::MAX`.
  Thanks @Paradoxicaly for [#72](https://github.com/mindeng/nom-exif/pull/72).

## nom-exif v3.8.1 (2026-12-23)

### Fixed

- **JPEG with XMP before EXIF** — the scanner now skips APP1 segments without
  an EXIF header. Previously, an XMP segment before EXIF caused `Malformed`
  on both streaming and in-memory sources.
  [#70](https://github.com/mindeng/nom-exif/issues/70)
  [#71](https://github.com/mindeng/nom-exif/pull/71)
- **TIFF with IFDs or values beyond the streaming buffer** — the parser now
  requests more bytes when the buffer lacks all or part of an IFD's entry
  count, entries, or values. These files previously returned `Malformed`
  on streaming sources while parsing successfully from memory.
  [#70](https://github.com/mindeng/nom-exif/issues/70)
  [#71](https://github.com/mindeng/nom-exif/pull/71)

### Notes

- **Error variant for truncated or corrupt TIFFs** — when an IFD's entry count,
  entries, or values extend past EOF, parsing now surfaces
  `Error::Io(UnexpectedEof)` instead of `Error::Malformed { kind: IfdEntry }`
  or `Malformed { kind: TiffHeader }`. On the streaming path, an offset beyond
  the 1 GiB parse-buffer cap surfaces `Error::Io(Unsupported)`. This matches
  the existing convention for `Need` in memory-mode sources.

## nom-exif v3.8.0 (2026-09-07)

### Added

- **IFD namespaces** — entries now report *which* IFD namespace they came
  from, via the new `IfdKind` enum (`Tiff` / `Exif` / `Gps` / `Interop`).
  This is orthogonal to `IfdIndex`, which continues to identify a position
  in the IFD chain: a GPS sub-IFD hanging off IFD0 is `IfdIndex::MAIN` +
  `IfdKind::Gps`.
  - `ExifIterEntry::ifd_kind()` on the lazy path.
  - `Exif::entries()` yielding the new `ExifEntryRef` on the eager path,
    plus `Exif::get_by_code_in(ifd, kind, code)`.
  - `TagOrCode::from_code_in(kind, code)` and `ExifTag::namespace()` for
    namespace-aware tag resolution.
  - New `ExifTag` variants that were previously unnameable because their
    code was already taken: `ProcessingSoftware`, `InteropIndex`,
    `InteropVersion`.
  [#68](https://github.com/mindeng/nom-exif/issues/68)

- **Interoperability sub-IFD is now parsed** — `InteropOffset` (`0xa005`)
  is followed like `ExifOffset` and `GPSInfo`, so `InteropIndex` /
  `InteropVersion` entries are exposed instead of silently skipped.
  Files carrying an Interop IFD yield two extra entries.

### Fixed

- **Entries were silently dropped when two IFDs shared a tag code** —
  sub-IFDs inherit their parent's `IfdIndex`, and the duplicate filter
  keyed on `(ifd_index, code)`, so a GPS tag whose code also appeared in
  IFD0 was discarded as a duplicate. A file with `0x000b` in both IFD0
  (`ProcessingSoftware`) and the GPS IFD (`GPSDOP`) lost the GPS value
  entirely. The filter and `Exif`'s internal storage are now keyed on
  `(ifd_index, ifd_kind, code)`.
  [#68](https://github.com/mindeng/nom-exif/issues/68)

- **Tags were labelled with another namespace's name** — codes were
  resolved against a single flat table, so IFD0's `0x000b`
  (`ProcessingSoftware`) was reported as `GPSDOP`. Resolution now happens
  within the entry's namespace.
  [#68](https://github.com/mindeng/nom-exif/issues/68)

- **PNG metadata before a large chunk was discarded on streaming
  sources** — metadata found before a chunk larger than the parser buffer
  was lost when parsing resumed after `ClearAndSkip`, so an `eXIf` chunk
  preceding a large `IDAT` returned `ExifNotFound` for streaming sources
  even though the same bytes parsed fine from memory. The PNG cursor,
  EXIF source, `tEXt` entries and source priority are now carried across
  retries; zero-copy `eXIf` ranges are preserved while the buffer grows
  and materialized only before destructive skips, with retained copies
  bounded at 64 MiB. Thanks @nkgupta-dev.
  [#67](https://github.com/mindeng/nom-exif/pull/67)

### Deprecated

- `Exif::iter()` / `ExifEntry` — `ExifEntry` exposes `pub` fields, so it
  cannot gain an `ifd_kind` accessor without a breaking change. Use
  `Exif::entries()` / `ExifEntryRef` instead. `iter()` keeps working and
  now resolves tag names per namespace, but still cannot tell a GPS entry
  from an IFD0 entry that shares its code.

### Notes

- `ExifTag::from_code` and `From<u16> for TagOrCode` are unchanged and
  still resolve contested codes the way they always have (GPS wins).
- `size_of::<ExifTag>()` grows from 2 to 4 bytes: namespaces are encoded
  in the high 16 bits of the discriminant so that `code()` and the
  pre-existing `ExifTag::X as u16` idiom keep returning the real tag code.
  Note that clippy's `cast_enum_truncation` now fires on `as u16` for the
  three namespaced variants — prefer `.code()`.

## nom-exif v3.7.0 (2026-08-25)

### Added

- **WebP (RIFF/WEBP) image support** — detects RIFF/WEBP files and
  extracts EXIF/GPS from the `EXIF` chunk via the unified `parse_exif` /
  `read_exif` (sync + async) APIs. The chunk walker skips the image
  bitstream to reach the trailing `EXIF` chunk and is bounded by the
  RIFF size field. Scope is EXIF-only (no XMP).
  [#61](https://github.com/mindeng/nom-exif/pull/61)

## nom-exif v3.6.3 (2026-08-25)

### Fixed

- **Read 4-octet float Matroska/WebM `Duration` and stop the cursor
  desync** — a `Duration` element stored as a 4-octet (`f32`) float was
  decoded from a zero-initialized buffer, so it always came back as `0`
  and, because the cursor was never advanced, every element following
  `Duration` inside `Info` was misread (either losing the duration or
  failing the whole parse). The 4-octet branch now reads the bytes and
  advances the cursor, matching the 8-octet form.
  [#65](https://github.com/mindeng/nom-exif/issues/65)

- **Recover altitude from CRS-less ISO 6709 track GPS** — Apple's default
  QuickTime location string (`+lat+lon+alt/`, no `CRS` suffix) lost its
  altitude because `iso6709parse` only decodes the altitude field when a
  `CRS` tag follows. `GPSInfo::from_str` now parses the trailing signed
  altitude field itself, so `+47.7199-117.4931+522.171/` decodes to
  `522.171 m` instead of dropping it.
  [#66](https://github.com/mindeng/nom-exif/issues/66)

## nom-exif v3.6.2 (2026-07-29)

### Fixed

- **Avoid overflow panic on malformed HEIF `iloc` extent offsets** — a
  crafted or corrupt `iloc` box could produce extent/base offsets that
  overflow when summed, panicking in debug builds (and wrapping in
  release). Offset arithmetic in `iloc`/`meta` now uses checked addition
  and returns `None` for out-of-range extents instead of panicking, so
  Exif extraction fails gracefully on such files.
  [#64](https://github.com/mindeng/nom-exif/pull/64)

## nom-exif v3.6.1 (2026-06-11)

### Fixed

- **Support legacy QuickTime MOV files with `pnot` or `mdat` headers** —
  early consumer cameras (Nikon COOLPIX S5/P5000, Casio EX-Z50, Fujifilm
  FinePix, etc., ca. 2003-2008) produce MOV files that start with a `pnot`
  (preview) atom or a huge leading `mdat` instead of `ftyp`/`wide`. These
  files were previously rejected as `UnsupportedFormat` because MIME
  detection required an `ftyp` box within the first 128 bytes. Now:
  - a leading `pnot` is recognized as unambiguously QuickTime;
  - a leading `mdat` falls through to `extract_moov_body_from_buf`, which
    already skips arbitrarily large `mdat` bodies and finds `moov` at EOF.
  `creation_time` and other track metadata now parse correctly for these
  legacy files, matching ExifTool output.
  [#59](https://github.com/mindeng/nom-exif/pull/59)

## nom-exif v3.6.0 (2026-05-28)

### Changed

- **Split `tokio` feature into `tokio` and `tokio-fs`** — the `tokio`
  feature now only pulls in `tokio/io-util`, enabling the async
  streaming API (`AsyncMediaSource::seekable`/`unseekable`/`from_memory`,
  `MediaParser::parse_*_async`) on `wasm32-unknown-unknown`. Path-based
  helpers (`read_exif_async`, `read_track_async`, `read_metadata_async`,
  `AsyncMediaSource::open`) moved to the new `tokio-fs` feature (implies
  `tokio`). Users who previously used `features = ["tokio"]` with
  `read_exif_async` etc. should switch to `features = ["tokio-fs"]`.
  [#53](https://github.com/mindeng/nom-exif/pull/53)

### Fixed

- **Slice coercion in MotionPhoto attribute comparison** — comparing
  `extract_attr_value()` against byte-string literals now uses explicit
  `&b"..."[..]` coercion, fixing a compile error when a crate like rkyv
  is present in the dependency graph. [#58](https://github.com/mindeng/nom-exif/pull/58)

## nom-exif v3.5.1 (2026-05-28)

### Fixed

- **Slice coercion in MotionPhoto attribute comparison** — comparing
  `extract_attr_value()` against byte-string literals now uses explicit
  `&b"..."[..]` coercion, fixing a compile error when a crate like rkyv
  is present in the dependency graph. [#58](https://github.com/mindeng/nom-exif/pull/58)

## nom-exif v3.5.0 (2026-05-23)

### Added

- **`CameraSerialNumber` EXIF tag** (0xa431). Standard EXIF tag for the
  camera body serial number. [#56](https://github.com/mindeng/nom-exif/pull/56)

- **`LensSerialNumber` EXIF tag** (0xa435). Standard EXIF tag for the
  lens serial number. [#57](https://github.com/mindeng/nom-exif/pull/57)

## nom-exif v3.4.2 (2026-05-20)

### Fixed

- **Streaming PNG parsing for files with non-trivial IDAT** — every
  real-world PNG (i.e. anything beyond a stripped-down test fixture)
  surfaced `malformed iso-bmff box: PNG: bad signature` from
  `parse_exif` / `parse_image_metadata`. Root cause was a two-part
  bug in the chunk walker: (a) `ClearAndSkip(total - remaining)`
  under-requested the skip distance by exactly `cursor + remaining`
  bytes — semantically the caller should advance the parser's
  logical position by `cursor + total`, not just past the buffer's
  end — leaving the parser stranded mid-IDAT; (b) on the resumed call
  `extract_chunks` always re-validated `buf[..8]` against the PNG
  signature, but the resumed buffer started mid-stream and the check
  failed. Fixed both: skip request is now `cursor + total`, and a new
  `ParsingState::PngPastSignature` tells the resumed call to skip the
  signature check. In-memory mode (`from_memory`) was unaffected
  because the full file is buffered at once and `ClearAndSkip` never
  fires. Fixes [#55](https://github.com/mindeng/nom-exif/issues/55).

### Fixed (behaviour)

- **`Error::Malformed.kind` correctly identifies the failing
  structural unit.** Previously every parse failure that flowed
  through `From<ParsedError> for Error` or
  `From<nom::Err<...>> for Error` was hard-coded as
  `MalformedKind::IsoBmffBox` / `MalformedKind::TiffHeader`
  respectively — misleading for PNG / JPEG / EBML inputs. The
  `MalformedKind` is now threaded through `ParsingError::Failed`,
  `ParsedError::Failed`, and `LoopAction::Failed`, and surfaced
  unchanged at the `Error` boundary. Downstream code that
  (incorrectly) matched on `kind == IsoBmffBox` to catch *any*
  parse failure will need updating; conformant code that uses a
  `_ =>` arm (required by `#[non_exhaustive]`) is unaffected.

### Added

- `MalformedKind::PngChunk` variant. `MalformedKind` is
  `#[non_exhaustive]`, so adding a variant is non-breaking.

## nom-exif v3.4.1 (2026-05-12)

### Fixed

- **GPS sub-IFD parsing for Sony A7C2 HIF (and any camera that emits
  GPSVersionID first)** — `IfdIter::parse_tag_entry` short-circuited
  on `tag == 0` as a defensive guard against zero-padded malformed
  IFDs. But tag 0 is also the legitimate GPSVersionID — the
  spec-defined first entry of the GPS sub-IFD. Aborting iteration
  there caused the whole sub-IFD to be dropped, silently losing every
  GPS field. Now gated on `!self.is_gps_subifd()` so the defense
  survives in non-GPS contexts while GPSVersionID parses normally.
  Fixes [#50](https://github.com/mindeng/nom-exif/issues/50).

## nom-exif v3.4.0 (2026-05-10)

### Changed (BREAKING for `serde` feature)
- **Structured `Serialize` for `EntryValue`**. The previous impl
  stringified everything via `Display`, which meant numeric arrays
  and `Undefined` byte blobs were truncated with `...` after 8 / 9
  elements — JSON consumers silently lost data, and rationals came
  out as opaque strings like `"175/100 (1.7500)"`. The new shape:
  - Scalar numerics → JSON numbers.
  - `Text` / `DateTime` / `NaiveDateTime` → strings (formats
    unchanged).
  - `URational` / `IRational` → `{"numerator", "denominator"}`
    objects (uses the existing `Rational<T>` `Serialize` derive).
  - `URationalArray` / `IRationalArray` → JSON arrays of those
    objects, never truncated.
  - `Undefined(Vec<u8>)` → continuous lowercase hex string
    (e.g. `"30323230"`), never truncated.
  - `U8Array` / `U16Array` / `U32Array` → JSON arrays of numbers.
### Changed (BREAKING for `Display` / `to_string`)
- **`Display` no longer truncates arrays.** The 8-element ellipsis cap
  on `Undefined`, `U8Array`, `U16Array`, `U32Array`, and the 3-element
  cap on `URationalArray` / `IRationalArray` are gone. `to_string()`
  now emits every element. Callers that need a length cap should
  impose it at their layer (rexiftool already does this).
- **`EntryValue::Undefined` rendering redesigned.** When all bytes are
  printable ASCII (`0x20..=0x7E`), it now displays as a quoted string
  (e.g. `ExifVersion` → `"0220"`, `GPSProcessingMethod` → `"CELLID"`).
  Otherwise it displays as a continuous lowercase hex string prefixed
  with `0x` (e.g. `ComponentsConfiguration` → `0x01020300`). The
  `Undefined[0xNN, 0xNN, ...]` wrapper is gone. `U8Array` /
  `U16Array` / `U32Array` keep their `Name[...]` form.

## nom-exif v3.3.0 (2026-05-10)

### Added
- **PNG support (#18)** — `read_exif("foo.png")` and friends now work
  for PNG files, covering standard `eXIf` chunks and legacy
  hex-encoded EXIF in `Raw profile type exif` / `Raw profile type
  APP1` `tEXt` chunks (ImageMagick / Photoshop pattern). Legacy
  hex-encoded EXIF is transparently merged into `Exif::get(...)`.
- **`MediaParser::parse_image_metadata`** — new entry point that
  returns `ImageMetadata { exif, format }`, surfacing PNG `tEXt`
  chunks via `ImageFormatMetadata::Png(PngTextChunks)`. Single
  method handles file/stream/memory inputs (no `_from_bytes`
  sibling). Async variant under the `tokio` feature.
- **`MediaSource::from_memory`** — replaces `MediaSource::<()>::from_bytes`.
  Returns `MediaSource<std::io::Empty>` so `parse_exif<R: Read>`,
  `parse_track<R: Read>`, and `parse_image_metadata<R: Read>` can
  all accept memory-mode sources directly.
- **`AsyncMediaSource::from_memory`** (tokio feature) — async
  counterpart, returns `AsyncMediaSource<tokio::io::Empty>`. The
  three `parse_*_async` methods all accept memory-mode sources
  directly with the same zero-copy `bytes::Bytes` story as sync.
- **New public types**: `ImageMetadata<E: ExifRepr = Exif>`,
  `ImageFormatMetadata` (`#[non_exhaustive]`), `PngTextChunks`,
  `ExifRepr` sealed trait.
- `examples/rexiftool` prints PNG `tEXt` chunks under a
  `-- Format Metadata --` section (and `_format` JSON key); add
  `--no-format` to suppress.

### Deprecated
- `MediaSource::<()>::from_bytes` — use `MediaSource::from_memory`.
- `MediaParser::parse_exif_from_bytes` — use `parse_exif` directly
  with a `MediaSource::from_memory` source.
- `MediaParser::parse_track_from_bytes` — analogous.
- `read_exif_from_bytes`, `read_exif_iter_from_bytes`,
  `read_track_from_bytes`, `read_metadata_from_bytes` — analogous.
- All deprecated symbols still compile and pass their original
  tests in v3.x. Removal scheduled for v4.

### Notes
- Top-level `read_image_metadata` helpers are deferred to v4
  alongside the planned `Metadata` enum redesign (a single
  `read_metadata` returning `Metadata::Image(ImageMetadata)`).
  Mixed-content batch users on v3.3 still match on
  `MediaSource::kind()` to dispatch between `parse_image_metadata`
  and `parse_track`.
- PNG `iTXt` and `zTXt` chunks are not yet supported (would require
  a `flate2` dependency for `iTXt`'s optional zlib-compressed
  variant). Their addition is non-breaking — `PngTextChunks` is
  shaped to extend.

## nom-exif v3.2.0 (2026-05-09)

### Added

- **AVIF (AV1 Image File Format) support.** Files with `ftyp` major or
  compatible brands `avif`, `avis`, or `avio` are now recognized and
  routed through the existing HEIF Exif extractor — AVIF reuses the
  ISO BMFF `meta` / `Exif` item layout from ISO/IEC 23008-12, so no
  new parser was needed. New `MediaMimeImage::Avif` variant.
  AVIF detection runs before the HEIF compatible-brand check because
  AVIF files commonly include `mif1` / `miaf` in their compatible-brand
  list. Closes #45.

- New test fixture `testdata/exif.avif` (12 KB; transcoded from
  `testdata/exif.heic` via ImageMagick with Exif preserved).

## nom-exif v3.1.1 (2026-05-09)

### Fixed

- Apply `cargo fmt` to long-line breaks introduced in 3.1.0
  (`src/exif/exif_exif.rs`, `src/jpeg.rs`, `src/parser.rs`). Pure
  formatting; no functional changes. The 3.1.0 release passed every CI
  job except `cargo fmt --check`; 3.1.1 closes that gap. Users on
  3.1.0 should upgrade only if their build pipeline runs
  `cargo fmt --check` against the published source.

## nom-exif v3.1.0 (2026-05-09)

### Added

- **Motion Photo extraction for JPEG.** `parse_exif` now content-detects
  three XMP layouts during its APP-marker walk and sets
  [`Exif::has_embedded_track`] / [`ExifIter::has_embedded_track`] to
  `true` when any is present:
  1. **Adobe XMP Container directory** — `<Container:Directory>` with
     a `Container:Item` entry whose `Item:Mime="video/mp4"` and
     `Item:Semantic="MotionPhoto"`. Used by modern Pixel cameras
     (including Pixel 9 Pro XL Ultra HDR Motion Photos) and Samsung
     Galaxy Motion Photos.
  2. **`GCamera:MotionPhotoOffset="N"`** attribute (mid-era Pixel
     `PXL_*.MP.jpg`).
  3. **`GCamera:MicroVideoOffset="N"`** attribute (pre-2018 Pixel
     `MVIMG_*.jpg`).

  When the flag is `true`, `MediaParser::parse_track` on the same
  source locates the trailing MP4 (computing the offset from the
  Container directory or attribute) and returns its `TrackInfo` —
  previously it returned `Error::TrackNotFound` for any image MIME.
  Samsung's `Item:Padding` semantics ("padding bytes between this item
  and the next") are honored: for the final item the padding is
  ignored (no bytes after it).

  Detection is demand-driven: `parse_exif` only reads bytes past the
  EXIF segment when the XMP scanner reports it ran out mid-walk
  (capped at 256 KB extra to bound malformed inputs). Plain JPEGs and
  the common case where XMP fits inside the EXIF-fill pay zero extra
  I/O.

- **`rexiftool --no-track` flag.** When the source is an image with an
  embedded track, the example tool now extracts the track too: under
  an `-- Embedded Track --` separator in text mode, or a nested
  `_embedded_track` object in `--json` mode. Pass `--no-track` to
  suppress.

- New synthetic test fixture `testdata/motion_photo_pixel_synth.jpg`
  built from existing repo files via
  `testdata/scripts/build_motion_photo_fixture.py` (no third-party
  content; legally clean).

### Renamed

- `Exif::has_embedded_media()` → `Exif::has_embedded_track()`
- `ExifIter::has_embedded_media()` → `ExifIter::has_embedded_track()`

The original names implied "any embedded media" but the actual
semantics target a paired media track. Old names remain as
`#[deprecated]` aliases that forward to the new methods.

### Deprecated (no replacement)

- `TrackInfo::has_embedded_media()` is now deprecated and always
  returns `false`. The 3.0.0 method was reserved for "track source
  carries another embedded track" detection (e.g. mka with both
  audio and video) but the detection was never wired up. Without a
  concrete use case there is no symmetric
  `TrackInfo::has_embedded_track()` in v3.1; the deprecated method
  stays as a no-op for source compatibility.

### Changed

- `has_embedded_track` is now **content-detected**, not MIME-guessed.
  In 3.0.0 this flag was `true` for any HEIC/HEIF/RAF source whether
  or not a track actually existed; in 3.1.0 it returns `true` only
  when a real Motion Photo signal is observed in the JPEG's XMP.
  Plain HEIC, plain JPEG, and RAF correctly return `false`.

### Fixed

- `MediaMimeImage::Raf` no longer flips `has_embedded_track()` to
  `true` — RAF's preview is a still JPEG, not a media track.

## nom-exif v3.0.0 (2026-05-09)

**Breaking release.** The public API has been reshaped end-to-end. The
canonical migration guide is [`docs/MIGRATION.md`](docs/MIGRATION.md);
internal design rationale lives in `docs/V3_API_DESIGN.md`.

### Highlights

- One-shot helpers: `read_exif`, `read_exif_iter`, `read_track`, `read_metadata` (and `_async` variants under `feature = "tokio"`).
- Zero-copy memory input: `MediaSource::<()>::from_bytes(impl Into<bytes::Bytes>)` constructor + `MediaParser::parse_exif_from_bytes` / `MediaParser::parse_track_from_bytes` methods + one-shot `read_exif_from_bytes` / `read_exif_iter_from_bytes` / `read_track_from_bytes` / `read_metadata_from_bytes` helpers. Accepts `Vec<u8>`, `&'static [u8]`, `Bytes`, and `Bytes::from_owner(...)`; returned `ExifIter` / sub-IFDs / CR3 CMT blocks share the user's allocation via `bytes::Bytes` refcount.
- Single `MediaParser` (no separate `AsyncMediaParser`); `MediaSource::open(path)` replaces `MediaSource::file_path(path)`.
- Structured errors: `Error::Malformed { kind, message }` / `Error::UnexpectedEof` / `Error::UnsupportedFormat` replace the v2 `ParseFailed(Box<dyn Error>)`.
- `Exif` gains `iter()` / `gps_info()` / `errors()` / `has_embedded_media()` / `get_in()` / `get_by_code()`.
- `ExifIter` gains `clone_rewound()` / `parse_gps()` / `has_embedded_media()`; `ParsedExifEntry` is renamed `ExifIterEntry` with private fields and `into_result()` (consumes `self`).
- New `ExifEntry<'a>` (eager view over `Exif::iter`).
- `IfdIndex` newtype (with `MAIN` / `THUMBNAIL` constants); `TagOrCode` replaces `ExifTagCode`.
- `Rational<T>` fields private; access via `numerator()` / `denominator()` / `to_f64()`.
- `LatRef` / `LonRef` / `Altitude` / `Speed` / `SpeedUnit` enums replace `char` / `u8` GPS fields.
- `LatLng` named fields; `LatLng::try_from_decimal_degrees` replaces panicky `From<f64>`.
- `prelude` module for common imports.
- Cargo features renamed: `async` → `tokio`, `json_dump` → `serde`.
- MSRV: 1.83.

### Migration Table (excerpt — full guide in [`docs/MIGRATION.md`](docs/MIGRATION.md))

| v2 | v3 |
|----|-----|
| `MediaSource::file_path(p)` | `MediaSource::open(p)` or `read_exif(p)` |
| `MediaSource::tcp_stream(s)` | `MediaSource::unseekable(s)` |
| `ms.has_exif()` / `ms.has_track()` | `ms.kind() == MediaKind::Image` / `Track` |
| `parser.parse::<_,_,ExifIter>(ms)` | `parser.parse_exif(ms)` |
| `parser.parse::<_,_,TrackInfo>(ms)` | `parser.parse_track(ms)` |
| `Error::ParseFailed(Box)` | `Error::Malformed { kind, message }` (or `UnexpectedEof` / `UnsupportedFormat`) |
| `Error::IOError(e)` | `Error::Io(e)` |
| `From<&str> for Error` | (deleted — use a structured variant) |
| `value.as_time_components()` | `value.as_datetime()` |
| `value.as_u8array()` / `value.to_u8array()` | `value.as_u8_slice()` |
| `ExifTag::try_from(0x010f)` | `ExifTag::from_code(0x010f)` |
| `<&str as From<ExifTag>>::from(t)` | `t.name()` or `t.to_string()` |
| `exif.get_gps_info()` | `exif.gps_info() -> Option<&GPSInfo>` |
| `exif.get_by_ifd_tag_code(0, 0x0110)` | `exif.get_by_code(IfdIndex::MAIN, 0x0110)` |
| `exif.get_by_ifd_tag_code(ifd, t.code())` | `exif.get_in(IfdIndex::new(ifd), t)` |
| `ParsedExifEntry` | `ExifIterEntry` |
| `entry.tag()` + `entry.tag_code()` | `entry.tag() -> TagOrCode` |
| `entry.take_value()` / `take_result()` | `entry.into_result()` |
| `iter.clone_and_rewind()` | `iter.clone_rewound()` |
| `iter.parse_gps_info()` | `iter.parse_gps()` |
| `info.get_gps_info()` | `info.gps_info() -> Option<&GPSInfo>` |
| `TrackInfoTag::ImageWidth` / `ImageHeight` | `TrackInfoTag::Width` / `Height` (Track context only; `ExifTag::ImageWidth/ImageHeight` unchanged) |
| `g.latitude_ref == 'N'` | `matches!(g.latitude_ref, LatRef::North)` |
| `URational(1, 2)` | `URational::new(1, 2)`; `.to_f64()?` |
| `LatLng::from(f64)` (panicky) | `LatLng::try_from_decimal_degrees(f64)?` |
| `features = ["async"]` | `features = ["tokio"]` |
| `features = ["json_dump"]` | `features = ["serde"]` |
| `AsyncMediaParser` | `MediaParser` (single type, async methods feature-gated) |
| `AsyncMediaSource::file_path(p).await` | `AsyncMediaSource::open(p).await` |
| `parser.parse(ms).await` (async) | `parser.parse_exif_async(ms).await` / `parser.parse_track_async(ms).await` |

### Removed

- `MediaSource::tcp_stream` (was an alias for `unseekable`).
- `MediaSource::has_exif` / `has_track` (use `kind()`).
- `Error::ParseFailed(Box<dyn Error>)`, `From<&str> for Error`, `From<String> for Error`.
- `AsyncMediaParser` (merged into `MediaParser`).
- `EntryValue::as_time_components` / `as_u8array` / `to_u8array`.
- `ParsedExifEntry::take_result` / `take_value` / `tag_code` / `get_result` / `get_value` / `has_value`.
- `ExifIter::clone_and_rewind` / `parse_gps_info`.
- `Exif::get_by_ifd_tag_code` / `get_gps_info` (`Result`-wrapped).
- `TrackInfo::get_gps_info`, `From<BTreeMap<TrackInfoTag, EntryValue>> for TrackInfo`, `IntoIterator for TrackInfo`, `From<TrackInfoTag> for &str`, `TryFrom<&str> for TrackInfoTag`, `UnknownTrackInfoTag` error type.
- `LatLng::from<f64>`, `URational(u32, u32)` tuple-struct field access (now `numerator()` / `denominator()`).

### Internal (no API impact)

- Sync/async parser logic deduplicated via shared `BufParser` / `AsyncBufParser` traits (P2).
- `PartialVec` / `AssociatedInput` deleted; all internal byte-views unified on `bytes::Bytes` (P4.5).
- Multi-slot buffer pool replaced by single `Option<Bytes>` cache + `Bytes::try_into_mut` recycle; `MediaParser::new()` is now zero-alloc (P4.5).
- `BufferedParserState` gains a memory mode (no public surface change); streaming parse path is untouched (P7).

## nom-exif v2.8.0

### Added

- Add Sony XAVC mp4 support [#48](https://github.com/mindeng/nom-exif/pull/48)

### Changed

- Replace `unreachable!()` panics in HEIF/TIFF state machines with proper error returns
- Remove commented-out dead code in `partial_vec.rs`
- Clarify `Load` vs `BufParser` migration path in source comments
- Use macro to generate `TryFromBytes` implementations, reducing repetitive boilerplate

## nom-exif v2.7.0

### Added

- `EntryValue::as_time_components`

### Fixed

- Conversion function as_time(&self) fails with Naive DateTime [#47](https://github.com/mindeng/nom-exif/issues/47)

## nom-exif v2.6.1

### Fixed

- Bug in extracting creation date in iPhone MOV files [#46](https://github.com/mindeng/nom-exif/issues/46)

## nom-exif v2.6.0

### Added

- Added support for Canon CR3 raw file format #44

## nom-exif v2.5.4

### Fixed

- Fixed fuzzing-induced hangs.

## nom-exif v2.5.3

### Fixed

- Fixed fuzzing-induced crashes.

## nom-exif v2.5.2

### Fixed

- IFD parse error for large "MakerNote" entries (TIFF/IIQ source) #40

## nom-exif v2.5.1

### Fixed

- Panic when parsing GPSInfo #37

## nom-exif v2.5.0

### Added

- `EntryValue::NaiveDateTime` #38

### Fixed

- Try to repair broken `OffsetTimeOriginal`/`OffsetTime`,
  if it's not repairable, then parse time as an `NaiveDateTime`. #39

## nom-exif v2.4.3

### Fixed

- Ignore undetermined language flag (0x55c4) when parsing `TrackInfoTag::Author` info #36

## nom-exif v2.4.2

### Fixed

- Fix: panic: skip a large number of bytes #28 #26
- Fix: panic when parsing moov/trak #29

## nom-exif v2.4.1

### Fixed

- Fix: Panic for Nikon D200 raw NEF file (parse_ifd_entry_header) #34

## nom-exif v2.4.0

### Added

- Add `TrackInfoTag::Author` #36
  - Parse `udta/auth` or `com.apple.quicktime.author` info from `mp4`/`mov` files

## nom-exif v2.3.1

[v2.3.0..v2.3.1](https://github.com/mindeng/nom-exif/compare/v2.3.0..v2.3.1)

### Fixed

- parse GPS strings correctly #35

## nom-exif v2.3.0

[v2.2.1..v2.3.0](https://github.com/mindeng/nom-exif/compare/v2.2.1..v2.3.0)

### Added

- `EntryValue::U8Array`

### Fixed

- Doesn't recognize DateTimeOriginal tag in file. #33
- Update to avoid Rust 1.83 lints #30
- println! prints lines to output #27
- range start index panic in src/exif/exif_iter.rs #25
- Panic range end index 131151 out of range for slice of length 129 #24
- Memory allocation failed when decoding invalid file #22
- assertion failed: data.len() >= 6 when checking broken exif file #21
- Panic depth shouldn't be greater than 1 #20
- freeze when checking broken file #19

## nom-exif v2.2.1

[v2.1.1..v2.2.1](https://github.com/mindeng/nom-exif/compare/v2.1.1..v2.2.1)

### Added

- Added support for RAF (Fujifilm RAW) file type.

## nom-exif v2.1.1

[v2.1.0..v2.1.1](https://github.com/mindeng/nom-exif/compare/v2.1.0..v2.1.1)

### Fixed

- Fix endless loop caused by some broken images.

## nom-exif v2.1.0

[v2.0.2..v2.1.0](https://github.com/mindeng/nom-exif/compare/v2.0.2..v2.1.0)

### Added

- Type alias: `IRational`
- Supports 32-bit target platforms, e.g.: `armv7-linux-androideabi`

### Fixed

- Fix compiling errors on 32-bit target platforms

## nom-exif v2.0.2

[v2.0.0..v2.0.2](https://github.com/mindeng/nom-exif/compare/v2.0.0..v2.0.2)

### Changed

- Deprecated
  - `parse_mov_metadata`: Please use `MediaParser` instead.

## nom-exif v2.0.0

[v1.5.2..v2.0.0](https://github.com/mindeng/nom-exif/compare/v1.5.2..v2.0.0)

### Added

- Support more file types
  - `*.tiff`
  - `*.webm`
  - `*.mkv`, `*.mka`
  - `*.3gp`

- rexiftool
  - Add `--debug` command line parameter for printing and saving debug logs

- Structs
  - `MediaSource`
  - `MediaParser`
  - `AsyncMediaSource`
  - `AsyncMediaParser`
  - `TrackInfo`
  
- Enums
  - `TrackInfoTag`
  
- Type Aliases
  - `URational`
  
### Changed

- Deprecated
  - `parse_exif`     : Please use `MediaParser` instead.
  - `parse_exif_async` : Please use `MediaParser` instead.
  - `parse_heif_exif` : Please use `MediaParser` instead.
  - `parse_jpeg_exif` : Please use `MediaParser` instead.
  - `parse_metadata` : Please use `MediaParser` instead.
  - `FileFormat`     : Please use `MediaSource` instead.

## nom-exif v1.5.2

[v1.5.1..v1.5.2](https://github.com/mindeng/nom-exif/compare/v1.5.1..v1.5.2)

### Fixed

- Bug fixed: "Box is too big" error when parsing some mov/mp4 files

  No need to limit box body size when parsing/traveling box headers, only need
  to do that limitation when parsing box body (this restriction is necessary
  for the robustness of the program). Additionally, I also changed the size
  limit on the box body to a more reasonable value.

## nom-exif v1.5.1

[v1.5.0..v1.5.1](https://github.com/mindeng/nom-exif/compare/v1.5.0..v1.5.1)

### Added

- `ParsedExifEntry`

### Changed

- `ExifTag::Unknown`

## nom-exif v1.5.0

[v1.4.1..v1.5.0](https://github.com/mindeng/nom-exif/compare/v1.4.1..v1.5.0)

### Added

- `parse_exif`
- `parse_exif_async`
- `ExifIter`
- `GPSInfo`
- `LatLng`
- `FileFormat`
- `Exif::get`
- `Exif::get_by_tag_code`
- `EntryValue::URationalArray`
- `EntryValue::IRationalArray`
- `Error::InvalidEntry`
- `Error::EntryHasBeenTaken`

### Changed

- `Exif::get_values` deprecated
- `Exif::get_value` deprecated
- `Exif::get_value_by_tag_code` deprecated
- `Error::NotFound` deprecated

## nom-exif v1.4.1

[v1.4.0..v1.4.1](https://github.com/mindeng/nom-exif/compare/v1.4.0..v1.4.1)

### Performance Improved

- Avoid data copying when extracting moov body.

### Added

- impl `Send` + `Sync` for `Exif`, so we can use it in multi-thread environment

## nom-exif v1.4.0

[v1.3.0..v1.4.0](https://github.com/mindeng/nom-exif/compare/v1.3.0..v1.4.0)

### Performance Improved

- Avoid data copying during parsing IFD entries.

## nom-exif v1.3.0

[v1.2.6..v1.3.0](https://github.com/mindeng/nom-exif/compare/v1.2.6..v1.3.0)

### Changed

- Introduce tracing, and replace printing with tracing.

## nom-exif v1.2.6

[v1.2.5..v1.2.6](https://github.com/mindeng/nom-exif/compare/v1.2.5..v1.2.6)

### Fixed

- Bug fixed: [A broken JPEG file - Library cannot read it, that exiftool reads
  properly #2](https://github.com/mindeng/nom-exif/issues/2)
- Bug fixed: [Another Unsupported MP4 file
  #7](https://github.com/mindeng/nom-exif/issues/7#issuecomment-2226853761)

### Internal

- Remove redundant `fn open_sample` definitions in test cases.
- Use `read_sample` instead of `open_sample` when possible.

## nom-exif v1.2.5

[v1.2.4..v1.2.5](https://github.com/mindeng/nom-exif/compare/v1.2.4..v1.2.5)

### Fixed

- Bug fixed: [Unsupported mov file?
  #7](https://github.com/mindeng/nom-exif/issues/7)

### Internal

- Change `travel_while` to return a result of optional `BoxHolder`, so we can
  distinguish whether it is a parsing error or just not found.

## nom-exif v1.2.4

[8c00f1b..v1.2.4](https://github.com/mindeng/nom-exif/compare/8c00f1b..v1.2.4)

### Improved

- **Compatibility** has been greatly improved: compatible brands in ftyp box
  has been checked, and now it can support various compatible MP4/MOV files.

## nom-exif v1.2.3

[2861cbc..8c00f1b](https://github.com/mindeng/nom-exif/compare/2861cbc..8c00f1b)

### Fixed

- **All** clippy warnings has been fixed!

### Changed

- **Deprecated** some less commonly used APIs and introduced several new ones,
  mainly to satisfy clippy requirements, e.g.:

  - `GPSInfo.to_iso6709` -> `format_iso6709`
  - `URational.to_float` -> `as_float`
  
  See commit [8c5dc26](https://github.com/mindeng/nom-exif/commit/8c5dc26).

## nom-exif v1.2.2

[9b7fdf7..2861cbc](https://github.com/mindeng/nom-exif/compare/9b7fdf7..2861cbc)

### Added

- **Fuzz testing**: Added *afl-fuzz* for fuzz testing.

### Changed

### Fixed

- **Robustness improved**: Fixed all crash issues discovered during fuzz
  testing.
- **Clippy warnings**: Checked with the latest clippy and fixed almost all of
  the warnings.
