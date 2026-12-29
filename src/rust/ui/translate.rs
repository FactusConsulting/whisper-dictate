//! Danish text for the settings pages, looked up by the English text.
//!
//! The settings widgets translate their labels, help and choices themselves, so
//! pages keep passing English. Other text goes through [`tr`], or [`tr_text`]
//! when it contains values. Text without a translation stays English.
//!
//! `text.rs` holds the older keyed strings; both use the same language setting.

use super::*;
use std::collections::HashMap;
use std::sync::LazyLock;

mod messages;
mod quality;
mod speech;
mod system;
mod text_output;

const TABLES: &[&[(&str, &str)]] = &[
    speech::TEXTS,
    quality::TEXTS,
    text_output::TEXTS,
    system::TEXTS,
    messages::TEXTS,
];

static EXACT: LazyLock<HashMap<&str, &str>> = LazyLock::new(|| {
    let texts = TABLES.iter().copied().flatten().copied();
    texts
        .filter(|(english, _)| !english.contains('{'))
        .collect()
});
static TEMPLATES: LazyLock<Vec<(&str, &str)>> = LazyLock::new(|| {
    let texts = TABLES.iter().copied().flatten().copied();
    texts.filter(|(english, _)| english.contains('{')).collect()
});

fn language_id() -> egui::Id {
    egui::Id::unique("ui-text-is-danish")
}

/// Called once per frame, before any page renders.
pub(in crate::ui) fn set_text_language(ctx: &egui::Context, raw_language: &str) {
    ctx.data_mut(|data| data.insert_temp(language_id(), raw_language == "da"));
}

fn is_danish(ui: &egui::Ui) -> bool {
    ui.data(|data| data.get_temp(language_id()))
        .unwrap_or(false)
}

/// Translate a fixed text.
pub(in crate::ui) fn tr<'a>(ui: &egui::Ui, english: &'a str) -> &'a str {
    if !is_danish(ui) || english.is_empty() {
        return english;
    }
    if let Some(danish) = EXACT.get(english) {
        return danish;
    }
    #[cfg(test)]
    note_missing(english);
    english
}

/// Translate a text that may contain values, such as a model name, by matching
/// it against the `{name}` templates.
pub(in crate::ui) fn tr_text(ui: &egui::Ui, english: &str) -> String {
    if !is_danish(ui) || english.is_empty() {
        return english.to_owned();
    }
    if let Some(danish) = EXACT.get(english) {
        return (*danish).to_owned();
    }
    translate_template(english).unwrap_or_else(|| {
        #[cfg(test)]
        note_missing(english);
        english.to_owned()
    })
}

/// Translate `text` if it is known; names of devices and models are not.
pub(in crate::ui) fn tr_known(ui: &egui::Ui, text: &str) -> String {
    let known = is_danish(ui)
        .then(|| EXACT.get(text).map(|danish| (*danish).to_owned()))
        .map(|exact| exact.or_else(|| translate_template(text)));
    known.flatten().unwrap_or_else(|| text.to_owned())
}

/// Translate a status message part by part and put it on one line. Error texts
/// from providers and the system stay as they are.
pub(in crate::ui) fn tr_message(ui: &egui::Ui, text: &str) -> String {
    let separators = [("   ·   ", "   ·   "), (" | ", " | "), ("\n", " ")];
    let mut message = String::new();
    let mut rest = text;
    loop {
        let next = separators
            .iter()
            .filter_map(|(from, to)| Some((rest.find(from)?, from.len(), to)))
            .min_by_key(|(at, ..)| *at);
        let Some((at, len, shown)) = next else {
            return message + &tr_sentence(ui, rest);
        };
        message += &tr_sentence(ui, &rest[..at]);
        message += shown;
        rest = &rest[at + len..];
    }
}

/// Titles are listed without the full stop they get in a message.
fn tr_sentence(ui: &egui::Ui, text: &str) -> String {
    let translated = tr_known(ui, text);
    match text.strip_suffix('.') {
        Some(title) if translated == text => tr_known(ui, title) + ".",
        _ => translated,
    }
}

fn translate_template(text: &str) -> Option<String> {
    TEMPLATES.iter().find_map(|(english, danish)| {
        let values = match_template(english, text)?;
        Some(
            values
                .into_iter()
                .fold((*danish).to_owned(), |out, (name, value)| {
                    out.replace(&format!("{{{name}}}"), &translate_value(value))
                }),
        )
    })
}

/// A value may itself be one or more known texts, such as a list of warnings.
fn translate_value(value: &str) -> String {
    let parts: Option<Vec<&str>> = value
        .split(", ")
        .map(|part| EXACT.get(part).copied())
        .collect();
    parts.map_or_else(|| value.to_owned(), |parts| parts.join(", "))
}

/// The values of the `{name}` parts of `template` in `text`, if it matches.
fn match_template<'a>(template: &'a str, text: &'a str) -> Option<Vec<(&'a str, &'a str)>> {
    let (start, mut template) = template.split_once('{')?;
    let mut text = text.strip_prefix(start)?;
    let mut values = Vec::new();
    loop {
        let (name, rest) = template.split_once('}')?;
        let (literal, next) = match rest.split_once('{') {
            Some((literal, next)) => (literal, Some(next)),
            None => (rest, None),
        };
        let Some(next) = next else {
            values.push((name, text.strip_suffix(literal)?));
            return Some(values);
        };
        let (value, remaining) = text.split_once(literal)?;
        values.push((name, value));
        text = remaining;
        template = next;
    }
}

#[cfg(test)]
thread_local! {
    /// Texts that were shown in Danish without a translation.
    static MISSING: std::cell::RefCell<std::collections::BTreeSet<String>> =
        const { std::cell::RefCell::new(std::collections::BTreeSet::new()) };
}

#[cfg(test)]
fn note_missing(english: &str) {
    MISSING.with_borrow_mut(|missing| missing.insert(english.to_owned()));
}

#[cfg(test)]
#[path = "translate_tests.rs"]
mod tests;
