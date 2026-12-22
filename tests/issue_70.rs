use nom_exif::{ExifIter, MediaParser, MediaSource};
use std::io::Cursor;

fn assert_orientation(bytes: Vec<u8>) {
    let mut parser = MediaParser::new();
    let stream = MediaSource::seekable(Cursor::new(bytes.clone())).unwrap();
    let memory = MediaSource::from_memory(bytes).unwrap();

    for iter in [
        parser.parse_exif(stream).unwrap(),
        parser.parse_exif(memory).unwrap(),
    ] {
        assert_eq!(orientation(iter), ["U16(1)"]);
    }
}

fn orientation(iter: ExifIter) -> Vec<String> {
    iter.filter(|entry| entry.tag().code() == 0x0112)
        .map(|entry| format!("{:?}", entry.into_result().unwrap()))
        .collect()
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
    jpeg.resize(130, 0);
    jpeg.extend_from_slice(&[0xff, 0xd9]);

    assert_orientation(jpeg);
}

#[test]
fn tiff_reads_ifd_value_after_initial_buffer() {
    let mut tiff = b"II*\0\x08\0\0\0\x02\0".to_vec();
    tiff.extend_from_slice(b"\x12\x01\x03\0\x01\0\0\0\x01\0\0\0");
    tiff.extend_from_slice(b"\x73\x87\x07\0\x05\0\0\0\x10\x27\0\0");
    tiff.extend_from_slice(&[0; 4]);
    tiff.resize(10_000, 0);
    tiff.extend_from_slice(&[1, 2, 3, 4, 5]);

    assert_orientation(tiff);
}
