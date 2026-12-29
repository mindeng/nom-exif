use nom::{
    bytes::complete::take,
    number::complete::{be_u16, be_u32, be_u64},
    Parser,
};

use crate::error::MalformedKind;

use super::{be_time, find_box, travel_while, BoxHolder, FullBoxHeader, ParseBody, ParseBox};

/// Represents a [movie header atom][1].
///
/// tkhd is a fullbox which contains version & flags.
///
/// atom-path: moov/trak/tkhd
///
/// [1]: https://developer.apple.com/documentation/quicktime-file-format/track_header_atom
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TkhdBox {
    header: FullBoxHeader,

    /// seconds since midnight, January 1, 1904
    creation_time: u64,

    /// seconds since midnight, January 1, 1904
    modification_time: u64,

    track_id: u32,
    // reserved: u32,
    duration: u64,
    // reserved2: u64,
    layer: u16,
    alt_group: u16,
    volume: u16,
    // reserved3: u16,

    // matrix: [u8; 36],
    pub width: u32,
    pub height: u32,
}

impl ParseBody<TkhdBox> for TkhdBox {
    fn parse_body(body: &[u8], header: FullBoxHeader) -> nom::IResult<&[u8], TkhdBox> {
        let time = be_time(header.version);
        let (
            remain,
            (
                creation_time,
                modification_time,
                track_id,
                _,
                duration,
                _,
                layer,
                alt_group,
                volume,
                _,
                _,
                width,
                _,
                height,
                _,
            ),
        ) = (
            time,
            time,
            be_u32,
            be_u32,
            time,
            be_u64,
            be_u16,
            be_u16,
            be_u16,
            be_u16,
            take(36usize),
            be_u16,
            be_u16,
            be_u16,
            be_u16,
        )
            .parse(body)?;

        Ok((
            remain,
            TkhdBox {
                header,
                creation_time,
                modification_time,
                track_id,
                duration,
                layer,
                alt_group,
                volume,
                width: width as u32,
                height: height as u32,
            },
        ))
    }
}

/// Try to find a video track's tkhd in moov body. atom-path: "moov/trak/tkhd".
pub fn parse_video_tkhd_in_moov(input: &[u8]) -> crate::Result<Option<TkhdBox>> {
    let Some(bbox) = find_video_track(input)? else {
        return Ok(None);
    };
    let (_, Some(bbox)) = find_box(bbox.body_data(), "tkhd").map_err(|e| {
        crate::error::nom_err_to_malformed(e, crate::error::MalformedKind::IsoBmffBox)
    })?
    else {
        return Ok(None);
    };
    let (_, tkhd) = TkhdBox::parse_box(bbox.data).map_err(|_| crate::Error::Malformed {
        kind: MalformedKind::IsoBmffBox,
        message: "parse tkhd failed".to_string(),
    })?;
    Ok(Some(tkhd))
}

fn find_video_track(input: &[u8]) -> crate::Result<Option<BoxHolder<'_>>> {
    let (_, bbox) = travel_while(input, |b| {
        // find video track
        if b.box_type() != "trak" {
            true
        } else {
            // got a 'trak', to check if it's a 'vide' trak

            let found = find_box(b.body_data(), "mdia/hdlr");
            let Ok(bbox) = found else {
                return true;
            };
            let Some(hdlr) = bbox.1 else {
                return true;
            };

            // component subtype
            if hdlr.body_data().len() < 12 {
                return true;
            }
            let subtype = &hdlr.body_data()[8..12]; // Safe-slice
            if subtype == b"vide" {
                // found it!
                false
            } else {
                true
            }
        }
    })
    .map_err(|e| crate::Error::Malformed {
        kind: MalformedKind::IsoBmffBox,
        message: format!("find vide trak failed: {e:?}"),
    })?;

    Ok(bbox)
}

#[cfg(test)]
mod tests {
    use crate::{bbox::travel_while, testkit::read_sample};

    use super::*;
    use test_case::test_case;

    #[test_case("meta.mov", 720, 1280)]
    #[test_case("meta.mp4", 1920, 1080)]
    fn tkhd_box(path: &str, width: u32, height: u32) {
        let _ = tracing_subscriber::fmt().with_test_writer().try_init();

        let buf = read_sample(path).unwrap();

        let (_, bbox) = travel_while(&buf, |b| b.box_type() != "moov").unwrap();
        let bbox = bbox.unwrap();
        let tkhd = parse_video_tkhd_in_moov(bbox.body_data()).unwrap().unwrap();

        assert_eq!(tkhd.width, width);
        assert_eq!(tkhd.height, height);
    }

    #[test_case("crash_moov-trak")]
    fn tkhd_crash(path: &str) {
        let _ = tracing_subscriber::fmt().with_test_writer().try_init();

        let buf = read_sample(path).unwrap();

        let (_, bbox) = travel_while(&buf, |b| b.box_type() != "moov").unwrap();
        let bbox = bbox.unwrap();
        let _ = parse_video_tkhd_in_moov(bbox.body_data());
    }

    fn version_1() -> Vec<u8> {
        let mut data = b"\0\0\0\x68tkhd\x01\0\0\x03".to_vec();
        data.extend(3_789_676_800u64.to_be_bytes()); // creation_time
        data.extend(3_789_676_900u64.to_be_bytes()); // modification_time
        data.extend(1u32.to_be_bytes()); // track_id
        data.extend(0u32.to_be_bytes()); // reserved
        data.extend(5_000_000_000u64.to_be_bytes()); // duration
        data.extend(0u64.to_be_bytes()); // reserved2
        data.extend(2u16.to_be_bytes()); // layer
        data.extend(3u16.to_be_bytes()); // alt_group
        data.extend(0x0100u16.to_be_bytes()); // volume
        data.extend(0u16.to_be_bytes()); // reserved3
        data.extend([0; 36]); // matrix
        data.extend(b"\x07\x80\0\0\x04\x38\0\0"); // width=1920, height=1080
        data
    }

    #[test]
    fn tkhd_box_version_1() {
        let data = version_1();
        let (remain, tkhd) = TkhdBox::parse_box(&data).unwrap();
        assert!(remain.is_empty());
        assert_eq!(tkhd.creation_time, 3_789_676_800);
        assert_eq!(tkhd.modification_time, 3_789_676_900);
        assert_eq!(tkhd.track_id, 1);
        assert_eq!(tkhd.duration, 5_000_000_000);
        assert_eq!(tkhd.layer, 2);
        assert_eq!(tkhd.alt_group, 3);
        assert_eq!(tkhd.volume, 0x0100);
        assert_eq!((tkhd.width, tkhd.height), (1920, 1080));
    }

    #[test]
    fn tkhd_box_unsupported_version() {
        let mut data = version_1();
        data[8] = 2;
        assert!(TkhdBox::parse_box(&data).is_err());
    }
}
