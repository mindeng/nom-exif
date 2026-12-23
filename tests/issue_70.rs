use nom_exif::{Error, ExifIter, MediaParser, MediaSource};
use std::io::{Cursor, ErrorKind};
use test_case::test_case;

fn parse_both(bytes: Vec<u8>) -> [ExifIter; 2] {
    let mut parser = MediaParser::new();
    let stream = MediaSource::seekable(Cursor::new(bytes.clone())).unwrap();
    let memory = MediaSource::from_memory(bytes).unwrap();
    [
        parser.parse_exif(stream).unwrap(),
        parser.parse_exif(memory).unwrap(),
    ]
}

fn collect_entries(iter: ExifIter) -> Vec<(u16, String)> {
    iter.map(|entry| {
        (
            entry.tag().code(),
            format!("{:?}", entry.into_result().unwrap()),
        )
    })
    .collect()
}

fn assert_entries(bytes: Vec<u8>, expected: &[(u16, &str)]) {
    let expected: Vec<(u16, String)> = expected
        .iter()
        .map(|&(tag, value)| (tag, value.to_string()))
        .collect();
    for iter in parse_both(bytes) {
        assert_eq!(collect_entries(iter), expected);
    }
}

fn assert_entries_eq(bytes: Vec<u8>) -> Vec<(u16, String)> {
    let [stream, memory] = parse_both(bytes);
    let stream = collect_entries(stream);
    let memory = collect_entries(memory);
    assert_eq!(stream, memory);
    stream
}

fn entry(tag: u16, format: u16, count: u32, value_or_offset: u32) -> Vec<u8> {
    let mut e = Vec::with_capacity(12);
    e.extend_from_slice(&tag.to_le_bytes());
    e.extend_from_slice(&format.to_le_bytes());
    e.extend_from_slice(&count.to_le_bytes());
    e.extend_from_slice(&value_or_offset.to_le_bytes());
    e
}

fn ifd(entries: &[Vec<u8>]) -> Vec<u8> {
    let mut out = (entries.len() as u16).to_le_bytes().to_vec();
    for e in entries {
        out.extend_from_slice(e);
    }
    out.extend_from_slice(&[0; 4]); // next IFD offset
    out
}

fn app1(jpeg: &mut Vec<u8>, payload: &[u8]) {
    jpeg.extend_from_slice(&[0xff, 0xe1]);
    jpeg.extend_from_slice(&u16::try_from(payload.len() + 2).unwrap().to_be_bytes());
    jpeg.extend_from_slice(payload);
}

#[test]
fn jpeg_skips_xmp_app1_before_exif_app1() {
    let mut exif = b"Exif\0\0II*\0\x08\0\0\0\x01\0".to_vec();
    exif.extend_from_slice(b"\x12\x01\x03\0\x01\0\0\0\x01\0\0\0");
    exif.extend_from_slice(&[0; 4]);

    let mut jpeg = vec![0xff, 0xd8];
    app1(&mut jpeg, b"http://ns.adobe.com/xap/1.0/\0<x:xmpmeta/>");
    app1(&mut jpeg, &exif);
    jpeg.extend_from_slice(&[0xff, 0xda, 0, 2]);
    // Must exceed the 128-byte MIME prefill: streaming sources otherwise
    // exhaust the reader in the initial fill and fail with UnexpectedEof
    // before the JPEG scanner ever runs (only PNG/WebP tolerate that).
    jpeg.resize(130, 0);
    jpeg.extend_from_slice(&[0xff, 0xd9]);

    assert_entries(jpeg, &[(0x0112, "U16(1)")]);
}

#[test]
fn tiff_reads_ifd_value_after_initial_buffer() {
    let mut tiff = b"II*\0\x08\0\0\0\x02\0".to_vec();
    tiff.extend_from_slice(b"\x12\x01\x03\0\x01\0\0\0\x01\0\0\0");
    tiff.extend_from_slice(b"\x73\x87\x07\0\x05\0\0\0\x10\x27\0\0");
    tiff.extend_from_slice(&[0; 4]);
    tiff.resize(10_000, 0);
    tiff.extend_from_slice(&[1, 2, 3, 4, 5]);

    assert_entries(
        tiff,
        &[(0x0112, "U16(1)"), (0x8773, "Undefined([1, 2, 3, 4, 5])")],
    );
}

// The 128-byte MIME prefill and 8 KiB initial read leave 8320 bytes buffered.
#[test_case(8319; "one count byte buffered")]
#[test_case(8320; "no count bytes buffered")]
fn tiff_ifd0_count_at_buffer_boundary(offset: u32) {
    let mut tiff = b"II*\0".to_vec();
    tiff.extend_from_slice(&offset.to_le_bytes());
    tiff.resize(offset as usize, 0);
    tiff.extend_from_slice(&ifd(&[entry(0x0112, 3, 1, 1)]));

    assert_entries(tiff, &[(0x0112, "U16(1)")]);
}

#[test]
fn tiff_truncated_ifd0_count_returns_unexpected_eof() {
    let mut tiff = b"II*\0".to_vec();
    tiff.extend_from_slice(&200u32.to_le_bytes());
    tiff.resize(200, 0);
    tiff.push(1); // Only the first byte of the two-byte entry count.

    let mut parser = MediaParser::new();
    let stream = MediaSource::seekable(Cursor::new(tiff.clone())).unwrap();
    let memory = MediaSource::from_memory(tiff).unwrap();
    for result in [parser.parse_exif(stream), parser.parse_exif(memory)] {
        assert!(matches!(result, Err(Error::Io(e)) if e.kind() == ErrorKind::UnexpectedEof));
    }
}

#[test]
fn tiff_ifd0_crossing_initial_buffer() {
    // IFD0 spans 8 + 2 + 700*12 = 8410 bytes, crossing the streaming
    // parser's initial fill (128-byte MIME prefill + 8 KiB).
    let entries: Vec<Vec<u8>> = (0..700u16)
        .map(|i| entry(0xC000 + i, 3 /* SHORT */, 1, u32::from(i)))
        .collect();
    let mut tiff = b"II*\0".to_vec();
    tiff.extend_from_slice(&8u32.to_le_bytes());
    tiff.extend_from_slice(&ifd(&entries));

    let got = assert_entries_eq(tiff);
    assert_eq!(got.len(), 700);
    assert_eq!(got[0], (0xC000, "U16(0)".to_string()));
    assert_eq!(got[699], (0xC2BB, "U16(699)".to_string()));
}

#[test]
fn tiff_subifd_crossing_initial_buffer() {
    // The initial buffer contains the count at 8200 but only part of the
    // 40-entry Exif sub-IFD.
    const SUB_IFD_OFFSET: u32 = 8200;
    let mut tiff = b"II*\0".to_vec();
    tiff.extend_from_slice(&8u32.to_le_bytes());
    tiff.extend_from_slice(&ifd(&[entry(
        0x8769, /* ExifOffset */
        4,      /* LONG */
        1,
        SUB_IFD_OFFSET,
    )]));
    tiff.resize(SUB_IFD_OFFSET as usize, 0);
    let entries: Vec<Vec<u8>> = (0..40u16)
        .map(|i| entry(0xC000 + i, 3 /* SHORT */, 1, u32::from(i)))
        .collect();
    tiff.extend_from_slice(&ifd(&entries));

    let got = assert_entries_eq(tiff);
    assert_eq!(got.len(), 41); // ExifOffset pointer + 40 sub-IFD entries
    assert_eq!(got[0], (0x8769, "U32(8200)".to_string()));
    assert_eq!(got[40], (0xC027, "U16(39)".to_string()));
}
