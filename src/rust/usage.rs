//! Minutes of recording sent to each speech engine, per month. Only totals are
//! stored, never text. Months are UTC, like the providers' own usage pages.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

const KEPT_MONTHS: usize = 24;

/// Seconds per engine id: `local`, `openai`, `openai-live`, `groq`, `custom`.
pub(crate) type Month = BTreeMap<String, f64>;

#[derive(Debug, Default, Serialize, Deserialize)]
struct UsageFile {
    months: BTreeMap<String, Month>,
}

/// Next to the history file, which has the same lifetime and owner.
pub(crate) fn default_path() -> PathBuf {
    crate::config::default_history_path().with_file_name("usage.json")
}

/// The usage id of a backend.
#[cfg_attr(not(native_session), allow(dead_code))]
pub(crate) fn engine_id(cloud: bool, live: bool, provider: &str) -> &'static str {
    match (cloud, live, provider) {
        (false, ..) => "local",
        (true, true, _) => "openai-live",
        (true, false, "openai") => "openai",
        (true, false, "groq") => "groq",
        _ => "custom",
    }
}

/// Add one recording. A failure is logged and never stops a dictation.
#[cfg_attr(not(native_session), allow(dead_code))]
pub(crate) fn record(path: &Path, engine: &str, seconds: f64) {
    // One runtime writes at a time, but its threads may overlap.
    static WRITER: Mutex<()> = Mutex::new(());
    let _writer = WRITER.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Err(error) = add(path, &month_of(SystemTime::now()), engine, seconds) {
        crate::diag::log!("[usage] could not update {}: {error}", path.display());
    }
}

pub(crate) fn this_month(path: &Path) -> Month {
    let mut file = read(path);
    file.months
        .remove(&month_of(SystemTime::now()))
        .unwrap_or_default()
}

fn read(path: &Path) -> UsageFile {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn add(path: &Path, month: &str, engine: &str, seconds: f64) -> std::io::Result<()> {
    if !(seconds.is_finite() && seconds > 0.0) {
        return Ok(());
    }
    let mut file = read(path);
    let total = file
        .months
        .entry(month.to_owned())
        .or_default()
        .entry(engine.to_owned())
        .or_default();
    *total = ((*total + seconds) * 10.0).round() / 10.0;
    while file.months.len() > KEPT_MONTHS {
        file.months.pop_first();
    }
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    crate::atomic_file::write_private(path, &serde_json::to_vec_pretty(&file)?)
}

/// `YYYY-MM` in UTC.
fn month_of(time: SystemTime) -> String {
    let days = time
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() / 86_400);
    // Days to a civil date, counted from 0000-03-01 so leap days come last.
    let days = days + 719_468;
    let era = days / 146_097;
    let day_of_era = days % 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    format!("{year:04}-{month:02}")
}

#[cfg(test)]
#[path = "usage_tests.rs"]
mod tests;
