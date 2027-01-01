use std::{path::Path, process::Command};

use serde_json::{json, Value};

const SAMPLES: [&str; 2] = ["exif.heic", "exif.avif"];
const CONTENT_ID: &str = "242684F6-0839-44E0-8E39-A8FE43182C29";

fn run(sample: &str, args: &[&str]) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata")
        .join(sample);
    let output = Command::new(env!("CARGO_BIN_EXE_rexiftool"))
        .args(args)
        .arg(path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{sample}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn json_preserves_apple_and_gps_values_with_the_same_codes() {
    for sample in SAMPLES {
        let data: Value = serde_json::from_str(&run(sample, &["--json"])).unwrap();
        // Both directories contain 0x001f (unknown) and 0x0011 (named).
        assert_eq!(data["Apple.Unknown(0x001f)"], 0, "{sample}");
        assert_eq!(
            data["Unknown(0x001f)"],
            json!({"numerator": 33708, "denominator": 7163}),
            "{sample}"
        );
        assert_eq!(data["Apple.ContentIdentifier"], CONTENT_ID, "{sample}");
        assert_eq!(
            data["GPSImgDirection"],
            json!({"numerator": 443187, "denominator": 1672}),
            "{sample}"
        );
    }
}

#[test]
fn text_distinguishes_apple_keys_from_gps_keys() {
    for sample in SAMPLES {
        let text = run(sample, &[]);
        let pairs: Vec<_> = text
            .lines()
            .filter_map(|line| line.split_once(": "))
            .map(|(key, value)| (key.trim_end(), value))
            .collect();
        assert!(
            pairs.contains(&("Apple.ContentIdentifier", CONTENT_ID)),
            "{sample}"
        );
        assert!(pairs.contains(&("Apple.Unknown(0x001f)", "0")), "{sample}");
        assert!(
            pairs
                .iter()
                .any(|(key, value)| *key == "Unknown(0x001f)" && value.starts_with("33708/7163")),
            "{sample}"
        );
    }
}
