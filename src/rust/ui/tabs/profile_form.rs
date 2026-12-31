//! What the profile form reads from and writes to a profile. A profile is
//! edited in place, so keys the form does not know stay as they are.

use serde_json::{json, Map, Value};

/// Settings the form can change; others are listed as edited in JSON.
pub(in crate::ui) const FORM_SETTINGS: &[&str] =
    &["lang", LANGUAGE_ALIAS, "inject_mode", "post_mode"];

/// Another name for `lang`; the engine prefers it when both are present.
const LANGUAGE_ALIAS: &str = "language";

/// The profiles, or `None` when the text needs the JSON editor.
pub(in crate::ui) fn parse(profiles_json: &str) -> Option<Vec<Map<String, Value>>> {
    serde_json::from_str(profiles_json.trim()).ok()
}

pub(in crate::ui) fn to_json(profiles: &[Map<String, Value>]) -> String {
    serde_json::to_string_pretty(profiles).unwrap_or_else(|_| "[]".to_owned())
}

/// A profile for the program `process`, or an empty one.
pub(in crate::ui) fn new_profile(process: &str) -> Map<String, Value> {
    let file = process.rsplit(['/', '\\']).next().unwrap_or(process);
    let name = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
    let mut profile = Map::new();
    profile.insert("name".to_owned(), json!(name));
    profile.insert("match".to_owned(), json!({}));
    profile.insert("settings".to_owned(), json!({}));
    set_match(&mut profile, "process", process);
    profile
}

pub(in crate::ui) fn name(profile: &Map<String, Value>) -> String {
    profile
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

pub(in crate::ui) fn is_on(profile: &Map<String, Value>) -> bool {
    !crate::profiles::is_switched_off(profile)
}

pub(in crate::ui) fn set_on(profile: &mut Map<String, Value>, on: bool) {
    if on {
        profile.remove("enabled");
    } else {
        profile.insert("enabled".to_owned(), json!(false));
    }
}

/// The texts of a match rule separated by commas, or `None` when the form
/// cannot show the rule without changing it.
pub(in crate::ui) fn match_text(profile: &Map<String, Value>, rule: &str) -> Option<String> {
    let rules = match profile.get("match") {
        None | Some(Value::Null) => return Some(String::new()),
        Some(rules) => rules.as_object()?,
    };
    let texts = match rules.get(rule) {
        None | Some(Value::Null) => return Some(String::new()),
        Some(Value::String(text)) => vec![text.as_str()],
        Some(Value::Array(items)) => items.iter().map(Value::as_str).collect::<Option<_>>()?,
        Some(_) => return None,
    };
    (!texts.iter().any(|text| text.contains(','))).then(|| texts.join(", "))
}

pub(in crate::ui) fn set_match(profile: &mut Map<String, Value>, rule: &str, text: &str) {
    let texts: Vec<&str> = text
        .split(',')
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .collect();
    let value = match texts.as_slice() {
        [] => None,
        [one] => Some(json!(one)),
        many => Some(json!(many)),
    };
    set_key(profile, "match", rule, value);
}

/// The value of a setting; empty means the normal setting is used.
pub(in crate::ui) fn setting(profile: &Map<String, Value>, key: &str) -> String {
    let settings = profile.get("settings");
    // The engine ignores empty values, so they must not hide the other key.
    let stored = |key: &str| {
        settings
            .and_then(|settings| settings.get(key))
            .filter(|value| !value.is_null() && value.as_str() != Some(""))
    };
    let value = match key {
        "lang" => stored(LANGUAGE_ALIAS).or_else(|| stored(key)),
        _ => stored(key),
    };
    match value {
        None => String::new(),
        Some(Value::String(text)) => text.clone(),
        Some(other) => other.to_string(),
    }
}

pub(in crate::ui) fn set_setting(profile: &mut Map<String, Value>, key: &str, value: &str) {
    if key == "lang" {
        set_key(profile, "settings", LANGUAGE_ALIAS, None);
    }
    let value = (!value.is_empty()).then(|| json!(value));
    set_key(profile, "settings", key, value);
}

/// Settings of the profile that only the JSON editor can change.
pub(in crate::ui) fn other_settings(profile: &Map<String, Value>) -> Vec<String> {
    profile
        .get("settings")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(Map::keys)
        .filter(|key| !FORM_SETTINGS.contains(&key.as_str()))
        .cloned()
        .collect()
}

fn set_key(profile: &mut Map<String, Value>, group: &str, key: &str, value: Option<Value>) {
    let entry = profile.entry(group).or_insert_with(|| json!({}));
    if !entry.is_object() {
        *entry = json!({});
    }
    if let Some(object) = entry.as_object_mut() {
        match value {
            Some(value) => object.insert(key.to_owned(), value),
            None => object.remove(key),
        };
    }
}

#[cfg(test)]
#[path = "profile_form_tests.rs"]
mod tests;
