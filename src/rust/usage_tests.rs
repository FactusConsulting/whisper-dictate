use super::*;
use std::time::Duration;

#[test]
fn months_are_utc_calendar_months() {
    for (seconds, month) in [
        (0, "1970-01"),
        (951_782_399, "2000-02"),
        (951_868_799, "2000-02"),
        (951_868_800, "2000-03"),
        (1_798_761_599, "2026-12"),
        (1_798_761_600, "2027-01"),
        (4_107_542_400, "2100-03"),
    ] {
        assert_eq!(month_of(UNIX_EPOCH + Duration::from_secs(seconds)), month);
    }
}

#[test]
fn recordings_add_up_per_engine_and_month() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("new folder").join("usage.json");
    add(&path, "2026-12", "openai-live", 30.0).unwrap();
    add(&path, "2026-12", "openai-live", 12.34).unwrap();
    add(&path, "2026-12", "local", 5.0).unwrap();
    add(&path, "2027-01", "local", 1.0).unwrap();
    for ignored in [0.0, -1.0, f64::NAN] {
        add(&path, "2027-01", "local", ignored).unwrap();
    }

    let file = read(&path);
    assert_eq!(file.months["2026-12"]["openai-live"], 42.3);
    assert_eq!(file.months["2026-12"]["local"], 5.0);
    assert_eq!(file.months["2027-01"]["local"], 1.0);
}

#[test]
fn old_months_are_dropped_and_a_damaged_file_starts_over() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("usage.json");
    std::fs::write(&path, "not json").unwrap();
    for year in 2020..2023 {
        for month in 1..=12 {
            add(&path, &format!("{year}-{month:02}"), "local", 1.0).unwrap();
        }
    }
    let file = read(&path);
    assert_eq!(file.months.len(), KEPT_MONTHS);
    assert!(file.months.contains_key("2022-12"));
    assert!(!file.months.contains_key("2020-12"));
}

#[test]
fn engines_are_told_apart_by_where_the_audio_goes() {
    assert_eq!(engine_id(false, false, "openai"), "local");
    assert_eq!(engine_id(true, true, "openai"), "openai-live");
    assert_eq!(engine_id(true, false, "openai"), "openai");
    assert_eq!(engine_id(true, false, "groq"), "groq");
    assert_eq!(engine_id(true, false, "custom"), "custom");
}

#[test]
fn a_file_that_cannot_be_written_does_not_stop_anything() {
    let dir = tempfile::tempdir().unwrap();
    let not_a_folder = dir.path().join("file");
    std::fs::write(&not_a_folder, "x").unwrap();
    let path = not_a_folder.join("usage.json");
    record(&path, "local", 1.0);
    assert!(this_month(&path).is_empty());
}
