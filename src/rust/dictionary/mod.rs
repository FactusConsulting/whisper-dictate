//! Custom dictionary support: parse + apply the user's prompt vocabulary and
//! deterministic replacement table. Split into sub-modules to keep each file
//! ≤500 LOC (see the file-by-file responsibility map in issue #348):
//!
//! * `parse` – JSON / plain-text parsers for the dictionary on-disk shape
//! * `store` – disk IO: path resolution, sanitisation, ensure / add / write
//! * `runtime` – `dictionary` CLI command handlers and status/management
//!   operations
//! * `runtime_loader` – session snapshots, dictionary loading, cache, and live
//!   reload providers used by runtime consumers
//! * `runtime_settings` – effective env/config settings and dictionary path
//!   resolution used by the runtime entry points
//! * `training` – pure corpus-mining helpers plus the `build-from-corpus`
//!   `suggest-terms` CLI adapters. This module is the shipping implementation
//!   for the dictionary training features; the retired compatibility code is
//!   not part of the shipped runtime (see `docs/ARCHITECTURE.md`).
//! * `suggest` – fuzzy replacement suggestions (Ratcliff–Obershelp ratio)
//!   plus the `suggest-replacements` CLI adapter — likewise the sole
//!   implementation post audit item 4.

use std::collections::HashSet;
use std::env;
use std::path::PathBuf;

use anyhow::Result;
use regex::RegexBuilder;
use serde::Serialize;

mod parse;
mod prompt;
mod runtime;
mod runtime_loader;
mod runtime_settings;
#[cfg(test)]
mod runtime_tests;
mod store;
mod suggest;
mod training;

pub use parse::{parse_dictionary, parse_json_dictionary, parse_text_dictionary};
pub use prompt::{
    build_prompt, effective_settings, handle_list, handle_prompt, load_or_empty, resolve_source,
    BuiltPrompt, ListJson, PromptJson, PromptSettings,
};
pub(crate) use runtime::load_session_dictionary_with;
pub use runtime::{
    handle_command, load_session_dictionary, preview_dictionary, DictionaryPreview,
    DictionaryProvider, ReloadPrecedence, ReloadingDictionary, SessionDictionary, StaticDictionary,
};
pub use runtime_settings::RuntimeDictionarySettings;
pub use store::{
    add_replacement, add_term, default_dictionary_path, ensure_json_dictionary, load_dictionary,
    load_dictionary_document, resolve_dictionary_path, sanitize_dictionary_path,
    terms_from_document, write_terms,
};
pub use suggest::{
    run_suggest_replacements, suggest_replacements_from_rows, ReplacementSuggestion,
};
pub use training::{
    extract_candidate_terms, merge_terms, run_build_from_corpus, run_suggest_from_misses,
    suggest_terms_from_misses, BuildFromCorpusOptions, MergePreview, SuggestFromMissesOptions,
    TermCandidate, TermSuggestion,
};

/// The parsed dictionary: prompt vocabulary `terms` and deterministic
/// `replacements` applied to the transcript.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Dictionary {
    pub terms: Vec<String>,
    pub replacements: Vec<Replacement>,
}

/// A single deterministic replacement (case-insensitive, whole-word, applied
/// longest-first).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Replacement {
    pub from: String,
    pub to: String,
}

/// A successful replacement and how many times it fired in one transcript.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReplacementChange {
    pub from: String,
    pub to: String,
    pub count: usize,
}

impl Dictionary {
    /// Pick the prefix of `terms` that fits inside the term-count + character
    /// budget. Used to build the Whisper `initial_prompt`. Terms past either
    /// cap are dropped (the prompt is short by design — extra terms past the
    /// cap stop helping and start eating into the audio context window).
    pub fn prompt_terms(&self, max_terms: usize, max_chars: usize) -> Vec<String> {
        let mut out = Vec::new();
        let mut chars = 0;
        for term in &self.terms {
            let added = term.chars().count() + if out.is_empty() { 0 } else { 2 };
            if out.len() >= max_terms || chars + added > max_chars {
                break;
            }
            out.push(term.clone());
            chars += added;
        }
        out
    }

    /// Build the Whisper `initial_prompt` from the user's base prompt and the
    /// budget-fitted vocabulary terms. Returns `None` when both are empty so
    /// the caller can pass through the empty string instead of " ".
    pub fn build_prompt(
        &self,
        base_prompt: Option<&str>,
        max_terms: usize,
        max_chars: usize,
    ) -> Option<String> {
        Self::prompt_from_terms(base_prompt, &self.prompt_terms(max_terms, max_chars))
    }

    /// Format an already budgeted selection for models without keyword fields.
    pub(crate) fn prompt_from_terms(base_prompt: Option<&str>, terms: &[String]) -> Option<String> {
        let base = base_prompt.unwrap_or_default().trim();
        if terms.is_empty() {
            return (!base.is_empty()).then(|| base.to_owned());
        }
        let mut prompt = base.to_owned();
        if !prompt.is_empty() {
            prompt.push('\n');
        }
        prompt.push_str("Vocabulary: ");
        for (index, term) in terms.iter().enumerate() {
            if index != 0 {
                prompt.push_str(", ");
            }
            prompt.push_str(term);
        }
        Some(prompt)
    }

    /// Apply every replacement to `text` case-insensitively, whole-word, in
    /// **longest-from-first** order so "Cloud Code" rewrites before "Code".
    /// Returns the rewritten text plus the per-replacement hit counts (for
    /// telemetry / the dictation overlay).
    pub fn apply_replacements(&self, text: &str) -> Result<(String, Vec<ReplacementChange>)> {
        if text.is_empty() || self.replacements.is_empty() {
            return Ok((text.to_owned(), Vec::new()));
        }

        let mut out = text.to_owned();
        let mut changes = Vec::new();
        let mut replacements = self.replacements.clone();
        replacements.sort_by_key(|replacement| std::cmp::Reverse(replacement.from.chars().count()));

        for replacement in replacements {
            if replacement.from.is_empty() {
                continue;
            }
            let pattern = format!(
                r"(^|[^\p{{Alphabetic}}\p{{Number}}_])({})([^\p{{Alphabetic}}\p{{Number}}_]|$)",
                regex::escape(&replacement.from)
            );
            let regex = RegexBuilder::new(&pattern).case_insensitive(true).build()?;
            let mut count = 0;
            let rewritten = regex.replace_all(&out, |captures: &regex::Captures<'_>| {
                count += 1;
                format!("{}{}{}", &captures[1], replacement.to, &captures[3])
            });
            if count > 0 {
                out = rewritten.into_owned();
                changes.push(ReplacementChange {
                    from: replacement.from,
                    to: replacement.to,
                    count,
                });
            }
        }

        Ok((out, changes))
    }
}

/// Deduplicate term strings case-insensitively while preserving insertion
/// order. The first surface form for a given casefolded key wins so user
/// capitalisation is preserved.
pub(crate) fn dedupe_terms(terms: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for term in terms {
        let term = term.trim();
        let key = term.to_lowercase();
        if !term.is_empty() && seen.insert(key) {
            out.push(term.to_owned());
        }
    }
    out
}

pub(crate) fn env_bool(name: &str) -> Option<bool> {
    env::var(name)
        .ok()
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| !value.is_empty())
        .map(|value| !matches!(value.as_str(), "0" | "false" | "no" | "off"))
}

pub(crate) fn env_usize(name: &str) -> Option<usize> {
    env::var(name)
        .ok()
        .and_then(|value| value.trim().parse::<usize>().ok())
}

pub(crate) fn env_paths(name: &str) -> Option<Vec<PathBuf>> {
    let value = env::var_os(name)?;
    Some(
        env::split_paths(&value)
            .filter(|path| !path.as_os_str().is_empty())
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_terms_respect_term_and_character_caps() {
        let dictionary = Dictionary {
            terms: vec![
                "Slack".to_owned(),
                "Claude Code".to_owned(),
                "Codex".to_owned(),
            ],
            replacements: Vec::new(),
        };

        assert_eq!(
            dictionary.prompt_terms(2, 1200),
            vec!["Slack", "Claude Code"]
        );
        assert_eq!(
            dictionary.prompt_terms(80, 18),
            vec!["Slack", "Claude Code"]
        );
        assert_eq!(dictionary.prompt_terms(80, 17), vec!["Slack"]);
    }

    #[test]
    fn build_prompt_appends_vocabulary_to_base_prompt() {
        let dictionary = Dictionary {
            terms: vec!["Slack".to_owned(), "Claude Code".to_owned()],
            replacements: Vec::new(),
        };

        assert_eq!(
            dictionary.build_prompt(Some("Base prompt"), 80, 1200),
            Some("Base prompt\nVocabulary: Slack, Claude Code".to_owned())
        );
    }

    #[test]
    fn replacements_are_case_insensitive_whole_word_and_sequential() {
        let dictionary = Dictionary {
            terms: Vec::new(),
            replacements: vec![
                Replacement {
                    from: "Code".to_owned(),
                    to: "Wrong".to_owned(),
                },
                Replacement {
                    from: "Cloud Code".to_owned(),
                    to: "Claude Code".to_owned(),
                },
                Replacement {
                    from: "code X".to_owned(),
                    to: "Codex".to_owned(),
                },
            ],
        };

        let (text, changes) = dictionary
            .apply_replacements("Open Cloud Code and code X. Cloud Codes stay.")
            .unwrap();

        assert_eq!(text, "Open Claude Wrong and Codex. Cloud Codes stay.");
        assert_eq!(
            changes,
            vec![
                ReplacementChange {
                    from: "Cloud Code".to_owned(),
                    to: "Claude Code".to_owned(),
                    count: 1,
                },
                ReplacementChange {
                    from: "code X".to_owned(),
                    to: "Codex".to_owned(),
                    count: 1,
                },
                ReplacementChange {
                    from: "Code".to_owned(),
                    to: "Wrong".to_owned(),
                    count: 1,
                }
            ]
        );
    }
}
