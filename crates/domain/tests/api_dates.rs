//! Dates and durations as the Python API serialised them.
#![allow(clippy::unwrap_used)]

use cyberarche_domain::pydatetime::{PyDateTime, api_duration};

#[test]
fn durations_match_the_python_api() {
    let expected = [
        (0, "PT0S"),
        (120_000, "PT0.12S"),
        (61_000_500, "PT1M1.0005S"),
        (-1, "-PT0.000001S"),
        (300_000_000, "PT5M"),
        (-176_400_000_000, "-P2DT1H"),
        (2_592_000_000_000, "P30D"),
        (31_536_000_000_000, "P1Y"),
        (-34_542_000_000_000, "-P1Y34DT19H"),
        (34_650_061_000_000, "P1Y36DT1H1M1S"),
        (86_399_913_600_000_000, "P2739Y264D"),
    ];
    for (micros, text) in expected {
        assert_eq!(api_duration(micros), text);
    }
}

#[test]
fn dates_match_the_python_api() {
    let expected = [
        ("2026-01-01T00:00:00+00:00", "2026-01-01T00:00:00Z"),
        ("2026-01-01T00:00:00+05:30", "2026-01-01T00:00:00+05:30"),
        ("2026-01-01T05:06:07.120000", "2026-01-01T05:06:07.120000"),
    ];
    for (source, text) in expected {
        assert_eq!(PyDateTime::parse(source).unwrap().api_text(), text);
    }
}
