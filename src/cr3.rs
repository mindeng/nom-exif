use std::ops::Range;

use nom::IResult;

use crate::{
    bbox::Cr3MoovBox,
    error::{
        nom_error_to_parsing_error_with_state, MalformedKind, ParsingError, ParsingErrorState,
    },
    exif::{check_exif_header2, TiffHeader},
    parser::ParsingState,
};

pub(crate) fn parse_moov_box(input: &[u8]) -> IResult<&[u8], Option<Cr3MoovBox>> {
    Cr3MoovBox::parse(input)
}

/// Result containing all CMT ranges for CR3 files.
/// Each tuple contains (block_id, data_range).
#[derive(Debug, Clone)]
pub(crate) struct Cr3CmtRanges {
    /// All CMT ranges: (block_id, range)
    pub ranges: Vec<(&'static str, Range<usize>)>,
}

/// Extract all CMT data ranges from a CR3 file buffer.
/// Returns the moov box and all CMT ranges if available.
pub(crate) fn extract_all_cmt_ranges(
    buf: &[u8],
) -> Result<Option<Cr3CmtRanges>, ParsingErrorState> {
    let (_, moov) = parse_moov_box(buf)
        .map_err(|e| nom_error_to_parsing_error_with_state(e, MalformedKind::IsoBmffBox, None))?;

    let Some(moov) = moov else {
        return Ok(None);
    };

    let ranges = moov.all_cmt_data_offsets();
    if ranges.is_empty() {
        return Err(ParsingErrorState::new(
            ParsingError::Failed {
                kind: MalformedKind::IsoBmffBox,
                message:
                    "CR3 file contains no EXIF data: Canon UUID box found but no CMT offsets available"
                        .into(),
            },
            None,
        ));
    }

    // Enforce the invariant that parse_moov_box's streaming::take guarantees:
    // when we reach here all CMT blocks are fully loaded. parse_cr3_exif_iter
    // (which slices each range out of the shared buffer upfront) relies on
    // this; better to surface a structured error here than to let Bytes::slice
    // panic later.
    for (block_id, range) in &ranges {
        if range.end > buf.len() {
            tracing::error!(
                block_id,
                range_end = range.end,
                buf_len = buf.len(),
                "CMT range extends beyond loaded buffer (parse_moov_box invariant violated)"
            );
            return Err(ParsingErrorState::new(
                ParsingError::Failed {
                    kind: MalformedKind::IsoBmffBox,
                    message: format!(
                        "CR3 CMT block {block_id} range {range:?} extends past loaded buffer ({} bytes)",
                        buf.len()
                    ),
                },
                None,
            ));
        }
    }

    Ok(Some(Cr3CmtRanges { ranges }))
}

pub(crate) fn extract_exif_data(
    state: Option<ParsingState>,
    buf: &[u8],
) -> Result<(Option<&[u8]>, Option<ParsingState>), ParsingErrorState> {
    let (data, state) = match state {
        Some(ParsingState::Cr3ExifSize(size)) => {
            let (_, data) = nom::bytes::streaming::take(size)(buf).map_err(|e| {
                nom_error_to_parsing_error_with_state(e, MalformedKind::IsoBmffBox, state.clone())
            })?;
            (Some(data), state)
        }
        None => {
            let (_, moov) = parse_moov_box(buf).map_err(|e| {
                nom_error_to_parsing_error_with_state(e, MalformedKind::IsoBmffBox, state)
            })?;

            if let Some(moov) = moov {
                if let Some(range) = moov.exif_data_offset() {
                    if range.end > buf.len() {
                        let state = ParsingState::Cr3ExifSize(range.len());
                        let clear_and_skip = ParsingError::ClearAndSkip(range.start);
                        return Err(ParsingErrorState::new(clear_and_skip, Some(state)));
                    } else {
                        (Some(&buf[range]), None)
                    }
                } else {
                    return Err(ParsingErrorState::new(
                        ParsingError::Failed {
                            kind: MalformedKind::IsoBmffBox,
                            message:
                                "CR3 file contains no EXIF data: Canon UUID box found but no CMT1 offset available"
                                    .into(),
                        },
                        None,
                    ));
                }
            } else {
                (None, None)
            }
        }
        _ => unreachable!(),
    };

    // For CR3 files, the CMT1 data already contains TIFF header, so we don't need to check for EXIF header
    let data = data.and_then(|x| {
        if TiffHeader::parse(x).is_ok() {
            Some(x)
        } else {
            // Try to find TIFF header if not at the beginning
            check_exif_header2(x).map(|x| x.0).ok()
        }
    });

    Ok((data, state))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bbox::Cr3MoovBox;
    use crate::testkit::*;
    use crate::{MediaParser, MediaSource};
    use std::io::Read;
    use test_case::test_case;

    #[test_case("canon-r6.cr3")]
    fn cr3_parse_with_media_parser(path: &str) {
        let _ = tracing_subscriber::fmt().with_test_writer().try_init();

        let mut parser = MediaParser::new();
        let ms = MediaSource::open(format!("testdata/{}", path)).unwrap();
        assert_eq!(ms.kind(), crate::MediaKind::Image);

        let iter: crate::ExifIter = parser.parse_exif(ms).unwrap();
        let exif: crate::Exif = iter.into();

        let mut expect = String::new();
        open_sample(&format!("{path}.sorted.txt"))
            .unwrap()
            .read_to_string(&mut expect)
            .unwrap();

        assert_eq!(sorted_exif_entries(&exif).join("\n"), expect.trim());
    }

    fn assert_cr3_dates(iter: crate::ExifIter, expected: [&str; 3]) {
        use crate::ExifTag::{CreateDate, DateTimeOriginal, ModifyDate};
        let exif: crate::Exif = iter.into();
        for (tag, offset) in [ModifyDate, DateTimeOriginal, CreateDate]
            .into_iter()
            .zip(expected)
        {
            let date = exif.get(tag).unwrap().as_datetime().unwrap();
            assert_eq!(
                date.aware().map(|dt| dt.to_rfc3339()),
                Some(format!("2025-09-06T20:24:47{offset}")),
                "{tag:?}"
            );
        }
    }

    #[test]
    fn cr3_dates_use_distinct_cmt2_offsets_across_rewinds() {
        let mut data = read_sample("canon-r6.cr3").unwrap();
        let ranges = extract_all_cmt_ranges(&data).unwrap().unwrap();
        let (_, range) = ranges.ranges.iter().find(|(id, _)| *id == "CMT2").unwrap();
        let cmt2 = &mut data[range.clone()];
        // The R6 stores OffsetTime, OffsetTimeOriginal and OffsetTimeDigitized
        // consecutively. Give them distinct values to catch incorrect fallback.
        let offsets = b"-08:00\0-08:00\0-08:00\0";
        let pos = cmt2
            .windows(offsets.len())
            .position(|w| w == offsets)
            .unwrap();
        cmt2[pos..pos + offsets.len()].copy_from_slice(b"+01:00\0+05:30\0-03:30\0");
        let mut iter = MediaParser::new()
            .parse_exif(MediaSource::from_memory(data).unwrap())
            .unwrap();
        let expected = ["+01:00", "+05:30", "-03:30"];
        iter.by_ref().for_each(drop);
        assert_cr3_dates(iter.clone_rewound(), expected);
        iter.rewind();
        assert_cr3_dates(iter, expected);
    }

    #[cfg(feature = "tokio")]
    #[tokio::test]
    async fn cr3_async_dates_use_cmt2_offsets() {
        let data = read_sample("canon-r6.cr3").unwrap();
        let ms = crate::AsyncMediaSource::from_memory(data).unwrap();
        let iter = MediaParser::new().parse_exif_async(ms).await.unwrap();
        assert_cr3_dates(iter, ["-08:00"; 3]);
    }

    #[test]
    fn cr3_without_cmt1_still_reads_cmt2_dates() {
        use crate::ExifTag::{CreateDate, DateTimeOriginal, ModifyDate};
        let mut data = read_sample("canon-r6.cr3").unwrap();
        let ranges = extract_all_cmt_ranges(&data).unwrap().unwrap();
        let (_, range) = ranges.ranges.iter().find(|(id, _)| *id == "CMT1").unwrap();
        // Make the CMT1 box unrecognized without shifting any other box.
        data[range.start - 4..range.start].copy_from_slice(b"free");
        let exif: crate::Exif = MediaParser::new()
            .parse_exif(MediaSource::from_memory(data).unwrap())
            .unwrap()
            .into();
        assert!(exif.get(ModifyDate).is_none());
        for tag in [DateTimeOriginal, CreateDate] {
            assert_eq!(
                exif.get(tag).unwrap().to_string(),
                "2025-09-06T20:24:47-08:00"
            );
        }
    }

    #[test_case("canon-r6.cr3")]
    fn cr3_moov_box_parsing(path: &str) {
        let _ = tracing_subscriber::fmt().with_test_writer().try_init();

        let buf = read_sample(path).unwrap();
        let (_, moov_box) = Cr3MoovBox::parse(&buf[..]).unwrap();

        assert!(moov_box.is_some(), "Moov box should be found");
        let moov_box = moov_box.unwrap();

        let canon_box = moov_box.uuid_canon_box().unwrap();

        assert!(
            canon_box.exif_data_offset().is_some(),
            "CMT1 box should be found"
        );
        assert!(
            canon_box.cmt2_data_offset().is_some(),
            "CMT2 box should be found"
        );
        assert!(
            canon_box.cmt3_data_offset().is_some(),
            "CMT3 box should be found"
        );

        // Verify the offsets are reasonable
        let cmt1 = canon_box.exif_data_offset().unwrap();
        assert!(cmt1.start < cmt1.end, "CMT1 offset range should be valid");
        assert!(
            cmt1.end <= buf.len(),
            "CMT1 offset should be within file bounds"
        );
    }

    #[test_case("canon-r6.cr3")]
    fn test_cmt_api_access(path: &str) {
        let _ = tracing_subscriber::fmt().with_test_writer().try_init();

        let buf = read_sample(path).unwrap();
        let (_, moov_box) = Cr3MoovBox::parse(&buf[..]).unwrap();
        let moov_box = moov_box.expect("Should have moov box");

        // Test CMT1 access (should be available)
        assert!(
            moov_box.exif_data_offset().is_some(),
            "Should have CMT1 data"
        );
    }

    #[test_case("canon-r6.cr3")]
    fn cr3_truncated_before_moov(path: &str) {
        // Truncate the file early — must produce an error, not a panic
        // (covers Incomplete paths in extract_exif_data, lines 73-92).
        let buf = read_sample(path).unwrap();
        let small = &buf[..64];
        let result = extract_exif_data(None, small);
        assert!(result.is_err());
    }

    #[test_case("canon-r6.cr3")]
    fn cr3_extract_exif_happy_path(path: &str) {
        // The full file should yield exif data — exercises lines 84-94.
        let buf = read_sample(path).unwrap();
        let (data, _) = extract_exif_data(None, &buf).unwrap();
        assert!(data.is_some());
    }

    #[test_case("canon-r6.cr3")]
    fn cr3_extract_all_cmt_ranges(path: &str) {
        // Drives extract_all_cmt_ranges (lines 29-71).
        let buf = read_sample(path).unwrap();
        let ranges = extract_all_cmt_ranges(&buf).unwrap();
        let ranges = ranges.expect("Canon CR3 must have CMT ranges");
        assert!(!ranges.ranges.is_empty());
        for (id, r) in &ranges.ranges {
            assert!(*id == "CMT1" || *id == "CMT2" || *id == "CMT3");
            assert!(r.end <= buf.len());
        }
    }

    #[test_case("canon-r6.cr3")]
    fn cr3_second_pass_with_state(path: &str) {
        // Drive the Some(Cr3ExifSize(size)) state branch (lines 78-82).
        let buf = read_sample(path).unwrap();
        let ranges = extract_all_cmt_ranges(&buf).unwrap().unwrap();
        let (_, cmt1) = ranges
            .ranges
            .iter()
            .find(|(id, _)| *id == "CMT1")
            .expect("Canon CR3 must have CMT1");
        let exif_bytes = &buf[cmt1.start..cmt1.end];
        let state = Some(ParsingState::Cr3ExifSize(exif_bytes.len()));
        let (data, _) = extract_exif_data(state, exif_bytes).unwrap();
        // CR3 CMT1 starts with TIFF header — should pass through.
        assert!(data.is_some());
    }
}
