use chrono::{DateTime, Duration, FixedOffset, Local, NaiveDate, NaiveDateTime, TimeZone, Utc};
use nom::{bytes::complete::take, number::complete::be_u32, Parser};

use super::{be_time, FullBoxHeader, ParseBody};

/// Represents a [movie header atom][1].
///
/// mvhd is a fullbox which contains version & flags.
///
/// atom-path: moov/mvhd
///
/// [1]: https://developer.apple.com/documentation/quicktime-file-format/movie_header_atom
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MvhdBox {
    header: FullBoxHeader,

    /// seconds since midnight, January 1, 1904
    creation_time: u64,

    /// seconds since midnight, January 1, 1904
    modification_time: u64,

    /// The number of time units that pass per second in its time coordinate
    /// system.
    time_scale: u32,

    /// Indicates the duration of the movie in time scale units.
    ///
    /// # convert to seconds
    ///
    /// seconds = duration / time_scale
    duration: u64,
    // omit 76 bytes...
    next_track_id: u32,
}

impl MvhdBox {
    pub fn duration_ms(&self) -> u64 {
        ((self.duration as f64) / (self.time_scale as f64) * 1000_f64) as u64
    }

    /// `None` if the time is too large to be a date.
    fn creation_time_naive(&self) -> Option<NaiveDateTime> {
        NaiveDate::from_ymd_opt(1904, 1, 1)
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap()
            .checked_add_signed(Duration::try_seconds(self.creation_time.try_into().ok()?)?)
    }

    pub fn creation_time(&self) -> Option<DateTime<FixedOffset>> {
        Some(self.creation_time_utc()?.fixed_offset())
    }

    #[allow(dead_code)]
    pub fn creation_time_local(&self) -> Option<DateTime<Local>> {
        Some(Local.from_utc_datetime(&self.creation_time_naive()?))
    }

    pub fn creation_time_utc(&self) -> Option<DateTime<Utc>> {
        Some(self.creation_time_naive()?.and_utc())
    }
}

impl ParseBody<MvhdBox> for MvhdBox {
    fn parse_body(body: &[u8], header: FullBoxHeader) -> nom::IResult<&[u8], MvhdBox> {
        let time = be_time(header.version);
        let (remain, (creation_time, modification_time, time_scale, duration, _, next_track_id)) =
            (time, time, be_u32, time, take(76usize), be_u32).parse(body)?;

        Ok((
            remain,
            MvhdBox {
                header,
                creation_time,
                modification_time,
                time_scale,
                duration,
                next_track_id,
            },
        ))
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        bbox::{travel_while, ParseBox},
        testkit::read_sample,
    };

    use super::*;
    use chrono::FixedOffset;
    use test_case::test_case;

    #[test_case(
        "meta.mov",
        "2024-02-02T08:09:57.000000Z",
        "2024-02-02T16:09:57+08:00",
        500
    )]
    #[test_case(
        "meta.mp4",
        "2024-02-03T07:05:38.000000Z",
        "2024-02-03T15:05:38+08:00",
        1063
    )]
    fn mvhd_box(path: &str, time_utc: &str, time_east8: &str, milliseconds: u64) {
        let _ = tracing_subscriber::fmt().with_test_writer().try_init();

        let buf = read_sample(path).unwrap();

        let (_, bbox) = travel_while(&buf, |b| b.box_type() != "moov").unwrap();
        let bbox = bbox.unwrap();
        let (_, bbox) = travel_while(bbox.body_data(), |b| b.box_type() != "mvhd").unwrap();
        let bbox = bbox.unwrap();
        let (_, mvhd) = MvhdBox::parse_box(bbox.data).unwrap();

        assert_eq!(mvhd.duration_ms(), milliseconds);

        // time is represented in seconds since midnight, January 1, 1904,
        // preferably using coordinated universal time (UTC).
        let created = mvhd.creation_time_utc().unwrap();
        assert_eq!(created, mvhd.creation_time().unwrap());
        assert_eq!(
            created.to_rfc3339_opts(chrono::SecondsFormat::Micros, true),
            time_utc
        );
        assert_eq!(
            created
                .with_timezone(&FixedOffset::east_opt(8 * 3600).unwrap())
                .to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            time_east8
        );
    }

    fn version_1(creation_time: u64, duration: u64) -> Vec<u8> {
        let mut data = b"\0\0\0\x78mvhd\x01\0\0\0".to_vec();
        data.extend(creation_time.to_be_bytes());
        data.extend(creation_time.saturating_add(1).to_be_bytes());
        data.extend(1000u32.to_be_bytes());
        data.extend(duration.to_be_bytes());
        data.extend([0; 76]);
        data.extend(2u32.to_be_bytes());
        data
    }

    #[test]
    fn mvhd_box_version_1() {
        let data = version_1(3_789_676_800, 5_000_000_000);
        let (remain, mvhd) = MvhdBox::parse_box(&data).unwrap();
        assert!(remain.is_empty());
        assert_eq!(mvhd.creation_time, 3_789_676_800);
        assert_eq!(mvhd.modification_time, 3_789_676_801);
        assert_eq!(mvhd.duration_ms(), 5_000_000_000);
        assert_eq!(mvhd.next_track_id, 2);
        assert_eq!(
            mvhd.creation_time_utc().unwrap().to_rfc3339(),
            "2024-02-02T00:00:00+00:00"
        );

        // Covers all three overflow boundaries in `creation_time_naive`:
        // u64 -> i64 conversion, Duration::try_seconds, and checked_add_signed.
        for creation_time in [u64::MAX, i64::MAX as u64, 10_000_000_000_000] {
            let data = version_1(creation_time, 0);
            let (_, mvhd) = MvhdBox::parse_box(&data).unwrap();
            assert_eq!(mvhd.creation_time(), None, "creation_time={creation_time}");
        }
    }

    #[test]
    fn mvhd_box_unsupported_version() {
        let mut data = version_1(3_789_676_800, 5_000_000_000);
        data[8] = 2;
        assert!(MvhdBox::parse_box(&data).is_err());
    }
}
