//! Apple maker notes: the IFD inside `MakerNote` (`0x927c`) of iPhone/iPad
//! photos is exposed in the `IfdKind::AppleMakerNote` namespace.
//!
//! `testdata/exif.heic` and `testdata/exif.avif` are iPhone photos; the
//! other cases are TIFF files built in memory by [`tiff`].

use nom_exif::*;

const CONTENT_ID: &str = "242684F6-0839-44E0-8E39-A8FE43182C29";

/// Entries in the maker note directories of `exif.heic` and `exif.avif`.
const APPLE_ENTRIES: usize = 45;

fn apple_entries(iter: ExifIter) -> Vec<(TagOrCode, EntryValue)> {
    iter.filter(|e| e.ifd_kind() == IfdKind::AppleMakerNote)
        .filter_map(|e| {
            let tag = e.tag();
            e.into_result().ok().map(|v| (tag, v))
        })
        .collect()
}

#[test]
fn iphone_heic_and_avif() {
    for path in ["./testdata/exif.heic", "./testdata/exif.avif"] {
        let exif = read_exif(path).unwrap();
        let text = |tag| exif.get_apple(tag).and_then(|v| v.as_str());
        assert_eq!(
            text(AppleTag::ContentIdentifier),
            Some(CONTENT_ID),
            "{path}"
        );
        assert_eq!(
            text(AppleTag::PhotoIdentifier),
            Some("84B48415-AE86-47B4-A3C2-7AE89FC9B264")
        );
        assert_eq!(
            exif.get_apple(AppleTag::MakerNoteVersion),
            Some(&EntryValue::I32(14))
        );
        assert_eq!(
            exif.get_apple(AppleTag::ImageCaptureType),
            Some(&EntryValue::I32(10))
        );
        assert_eq!(
            exif.get_apple(AppleTag::CameraType),
            Some(&EntryValue::I32(1))
        );

        // The maker note itself is still there, with its raw bytes.
        let note = exif.get(ExifTag::MakerNote).unwrap();
        assert!(matches!(note, EntryValue::Undefined(b) if b.starts_with(b"Apple iOS\0")));
        // The standard namespaces are unaffected: code 0x0011 still finds
        // only the GPS IFD's GPSImgDirection.
        assert!(matches!(
            exif.get_by_code(IfdIndex::MAIN, 0x0011),
            Some(EntryValue::URational(_))
        ));
        assert_eq!(
            exif.get_by_code(IfdIndex::MAIN, 0x0011),
            exif.get(ExifTag::GPSImgDirection)
        );
        assert_eq!(
            exif.get(ExifTag::Make).and_then(|v| v.as_str()),
            Some("Apple")
        );

        // `AFPerformance` (0x0023) holds two signed 32-bit integers.
        assert_eq!(
            exif.get_by_code_in(IfdIndex::MAIN, IfdKind::AppleMakerNote, 0x0023),
            Some(&EntryValue::I32Array(vec![1070, 268435502]))
        );

        // The note's directory declares 45 entries; all of them decode, on
        // both the eager and the lazy path.
        let eager = exif
            .entries()
            .filter(|e| e.ifd_kind() == IfdKind::AppleMakerNote)
            .count();
        assert_eq!(eager, APPLE_ENTRIES, "{path}");
        assert!(exif.errors().is_empty(), "{:?}", exif.errors());

        // Lazily, every entry of the note is in the Apple namespace, with
        // the raw code as its tag.
        let entries = apple_entries(read_exif_iter(path).unwrap());
        assert_eq!(entries.len(), APPLE_ENTRIES, "{entries:?}");
        assert_eq!(
            read_exif_iter(path)
                .unwrap()
                .filter(|e| e.ifd_kind() == IfdKind::AppleMakerNote)
                .count(),
            APPLE_ENTRIES
        );
        assert!(entries
            .iter()
            .any(|(t, v)| *t == TagOrCode::Unknown(0x0011) && v.as_str() == Some(CONTENT_ID)));
    }
}

#[test]
fn other_files_have_no_apple_entries() {
    for path in ["./testdata/exif.jpg", "./testdata/tif.tif"] {
        assert!(apple_entries(read_exif_iter(path).unwrap()).is_empty());
    }
}

/// One IFD entry: tag, format, count and the value (inline when it fits,
/// otherwise stored after the IFD).
struct Entry {
    tag: u16,
    format: u16,
    count: u32,
    value: Vec<u8>,
}

fn entry(tag: u16, format: u16, count: u32, value: &[u8]) -> Entry {
    Entry {
        tag,
        format,
        count,
        value: value.to_vec(),
    }
}

fn ascii(tag: u16, text: &str) -> Entry {
    let mut value = text.as_bytes().to_vec();
    value.push(0);
    entry(tag, 2, value.len() as u32, &value)
}

/// An IFD at `base` (an offset within the block its value offsets are
/// relative to), followed by its out-of-line values.
fn ifd(base: usize, entries: &[Entry], next: u32, big: bool) -> Vec<u8> {
    let u16b = |v: u16| {
        if big {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        }
    };
    let u32b = |v: u32| {
        if big {
            v.to_be_bytes()
        } else {
            v.to_le_bytes()
        }
    };
    let mut out = u16b(entries.len() as u16).to_vec();
    let mut data: Vec<u8> = Vec::new();
    let data_start = base + 2 + entries.len() * 12 + 4;
    for e in entries {
        out.extend(u16b(e.tag));
        out.extend(u16b(e.format));
        out.extend(u32b(e.count));
        if e.value.len() <= 4 {
            let mut inline = e.value.clone();
            inline.resize(4, 0);
            out.extend(inline);
        } else {
            out.extend(u32b((data_start + data.len()) as u32));
            data.extend(&e.value);
        }
    }
    out.extend(u32b(next));
    out.extend(data);
    out
}

/// An Apple maker note with `entries`, its offsets relative to its start.
fn apple_note(entries: &[Entry], next: u32, big: bool) -> Vec<u8> {
    let mut note = b"Apple iOS\0\0\x01".to_vec();
    note.extend(if big { b"MM" } else { b"II" });
    note.extend(ifd(14, entries, next, big));
    note
}

/// A big-endian TIFF: IFD0 with `ExifOffset`, an Exif IFD with `MakerNote`.
fn tiff(note: &[u8]) -> Vec<u8> {
    let mut out = b"MM\0\x2a\0\0\0\x08".to_vec();
    let ifd0_len = 2 + 12 + 4;
    let exif_at = 8 + ifd0_len;
    out.extend(ifd(
        8,
        &[entry(0x8769, 4, 1, &(exif_at as u32).to_be_bytes())],
        0,
        true,
    ));
    out.extend(ifd(
        exif_at,
        &[entry(0x927c, 7, note.len() as u32, note)],
        0,
        true,
    ));
    out
}

fn parse(file: Vec<u8>) -> ExifIter {
    let mut parser = MediaParser::new();
    parser
        .parse_exif(MediaSource::from_memory(file).unwrap())
        .unwrap()
}

#[test]
fn crafted_big_and_little_endian_notes() {
    for big in [true, false] {
        let id = "1A2B3C4D-0000-4000-8000-123456789ABC";
        let version = if big {
            14i32.to_be_bytes()
        } else {
            14i32.to_le_bytes()
        };
        let note = apple_note(
            &[
                entry(0x0001, 9, 1, &version),
                ascii(0x0011, id),
                ascii(0x000b, "AB"),
            ],
            0,
            big,
        );
        let exif: Exif = parse(tiff(&note)).into();
        assert_eq!(
            exif.get_apple(AppleTag::ContentIdentifier)
                .and_then(|v| v.as_str()),
            Some(id)
        );
        assert_eq!(
            exif.get_apple(AppleTag::BurstUuid).and_then(|v| v.as_str()),
            Some("AB")
        );
        assert_eq!(
            exif.get_apple(AppleTag::MakerNoteVersion),
            Some(&EntryValue::I32(14))
        );
        let kinds: Vec<_> = exif
            .entries()
            .filter(|e| e.ifd_kind() == IfdKind::AppleMakerNote)
            .map(|e| e.tag())
            .collect();
        assert_eq!(kinds.len(), 3, "{kinds:?}");
    }
}

#[test]
fn standard_tag_semantics_do_not_apply_to_apple_codes() {
    // Codes that are dates in the standard namespaces (ModifyDate,
    // DateTimeOriginal, CreateDate) are plain values in an Apple note.
    let note = apple_note(
        &[
            entry(0x0132, 4, 1, &42u32.to_be_bytes()),
            ascii(0x9003, "UNRELATED"),
            ascii(0x9004, "2025:01:01 12:00:00"),
        ],
        0,
        true,
    );
    let expected = [
        (0x0132, EntryValue::U32(42)),
        (0x9003, EntryValue::Text("UNRELATED".into())),
        (0x9004, EntryValue::Text("2025:01:01 12:00:00".into())),
    ];

    let iter = parse(tiff(&note));
    let lazy: Vec<_> = apple_entries(iter.clone())
        .into_iter()
        .map(|(t, v)| (t.code(), v))
        .collect();
    assert_eq!(lazy, expected);

    let exif: Exif = iter.into();
    assert!(exif.errors().is_empty(), "{:?}", exif.errors());
    for (code, value) in &expected {
        assert_eq!(
            exif.get_by_code_in(IfdIndex::MAIN, IfdKind::AppleMakerNote, *code),
            Some(value),
            "0x{code:04x}"
        );
    }
}

#[test]
fn pointers_inside_the_note_are_not_followed() {
    // An `ExifOffset` code and a next-IFD link inside the note: both point
    // back at the note's IFD, and neither may be followed.
    let note = apple_note(
        &[
            ascii(0x0011, "ID-123456"),
            entry(0x8769, 4, 1, &14u32.to_be_bytes()),
        ],
        14,
        true,
    );
    let all: Vec<_> = parse(tiff(&note)).collect();
    let apple: Vec<_> = all
        .iter()
        .filter(|e| e.ifd_kind() == IfdKind::AppleMakerNote)
        .collect();
    assert_eq!(apple.len(), 2, "{all:?}");
    assert!(apple
        .iter()
        .any(|e| e.tag() == TagOrCode::Unknown(0x8769) && e.value() == Some(&EntryValue::U32(14))));
    assert!(all.iter().all(|e| e.ifd() == IfdIndex::MAIN));
}

#[test]
fn malformed_notes_are_skipped() {
    let id = "1A2B3C4D-0000-4000-8000-123456789ABC";
    let good = apple_note(&[ascii(0x0011, id)], 0, true);
    let cases: Vec<Vec<u8>> = vec![
        // Not an Apple note, or a bad byte-order mark.
        b"Nikon\0\x02\x10\0\0MM\0\0\0\0\0\0".to_vec(),
        [&b"Apple iOS\0\0\x01XX"[..], &good[14..]].concat(),
        // Only the signature.
        b"Apple iOS\0\0".to_vec(),
        // The value lies beyond the end of the note.
        good[..good.len() - 8].to_vec(),
        // An entry count far beyond the note.
        [&good[..14], &[0xff, 0xff][..], &good[16..]].concat(),
    ];
    for note in cases {
        let exif: Exif = parse(tiff(&note)).into();
        assert_eq!(exif.get_apple(AppleTag::ContentIdentifier), None);
        // The rest of the Exif data is still read.
        assert!(exif.get(ExifTag::MakerNote).is_some());
    }
}
