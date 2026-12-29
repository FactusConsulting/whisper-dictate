use super::super::render_test_support::rendered_texts_for_tab;
use super::super::test_support::{test_app, EnvVarGuard};
use super::*;
use std::cell::RefCell;
use std::collections::BTreeSet;

thread_local! {
    static MISSING: RefCell<BTreeSet<String>> = const { RefCell::new(BTreeSet::new()) };
}

pub(in crate::ui) fn note_missing(english: &str) {
    MISSING.with_borrow_mut(|missing| missing.insert(english.to_owned()));
}

/// Names, units and values that are the same in both languages.
fn is_language_neutral(text: &str) -> bool {
    NEUTRAL.contains(&text)
        || EXACT.get(text) == Some(&text)
        || text.split_whitespace().count() == 1 && text.contains(['-', '/', '+', '.'])
        || !text.chars().any(|c| c.is_ascii_lowercase())
        // Sidebar and status texts from `text.rs`, painted with an icon.
        || text.starts_with(|c: char| ('\u{e000}'..='\u{f8ff}').contains(&c))
}

/// Product names, config values and headings that are the same in Danish.
const NEUTRAL: &[&str] = &[
    "Cloud STT",
    "Danish Quality",
    "Danish Turbo",
    "Test",
    "Backend",
    "Model",
    "Status",
    "vtest",
    "auto",
    "cpu",
    "marin",
    "pause",
    "whisper",
    // egui's own warning in debug builds.
    "Unaligned",
];

type State = Box<dyn Fn(&mut WhisperDictateApp)>;

/// Pages whose text is translated.
const TRANSLATED_TABS: &[Tab] = &[Tab::Speech];

fn app(language: &str, adjust: &dyn Fn(&mut WhisperDictateApp)) -> WhisperDictateApp {
    let mut app = test_app(AppSettings {
        ui_language: language.to_owned(),
        ..AppSettings::default()
    });
    app.audio_devices_loaded = true;
    app.settings.update_check = false;
    app.tray.disable();
    adjust(&mut app);
    app
}

/// Page states that together show every setting.
fn states() -> Vec<State> {
    let cloud = |provider: &'static str, model: &'static str| {
        move |app: &mut WhisperDictateApp| {
            app.gpu_total_mb = Some(8192);
            app.settings.stt_backend = "openai".to_owned();
            app.settings.stt_provider = provider.to_owned();
            app.settings.stt_model = model.to_owned();
        }
    };
    let mut states: Vec<State> = vec![
        Box::new(|app| app.gpu_total_mb = Some(8192)),
        Box::new(|app| app.gpu_total_mb = None),
        Box::new(|app| {
            app.gpu_total_mb = Some(8192);
            app.settings.device = "cpu".to_owned();
            app.settings.read_selection_hotkey = "ctrl+alt+r".to_owned();
            app.settings.local_only = true;
            app.saved_settings.local_only = true;
        }),
        Box::new(cloud("openai", crate::cloud_api::OPENAI_LIVE_MODEL)),
        Box::new(cloud("groq", "whisper-large-v3-turbo")),
        Box::new(cloud("custom", "my-model")),
        Box::new(cloud("custom", crate::cloud_api::HVISKE_V6)),
        Box::new(move |app| {
            cloud("openai", "whisper-1")(app);
            app.settings.local_only = true;
            app.saved_settings.local_only = true;
        }),
    ];
    let simple: Vec<State> = states
        .drain(..)
        .flat_map(|state| {
            let state = std::rc::Rc::new(state);
            let again = state.clone();
            [
                Box::new(move |app: &mut WhisperDictateApp| state(app)) as State,
                Box::new(move |app: &mut WhisperDictateApp| {
                    again(app);
                    app.settings.ui_settings_mode = "simple".to_owned();
                }),
            ]
        })
        .collect();
    simple
}

#[test]
fn danish_pages_have_no_english_text_left() {
    let _lock = crate::test_env_lock::lock_env();
    let cache = tempfile::tempdir().unwrap();
    let _cache = EnvVarGuard::set("LOCALAPPDATA", &cache.path().to_string_lossy());
    let _xdg = EnvVarGuard::set("XDG_CACHE_HOME", &cache.path().to_string_lossy());
    let _path = EnvVarGuard::remove(crate::ui::app::WHISPER_MODEL_PATH_ENV);
    let _local_only = EnvVarGuard::remove("VOICEPI_LOCAL_ONLY");
    MISSING.with_borrow_mut(BTreeSet::clear);
    let mut same = BTreeSet::new();
    for state in states() {
        for tab in TRANSLATED_TABS {
            let english = rendered_texts_for_tab(&mut app("en", &state), *tab);
            let danish = rendered_texts_for_tab(&mut app("da", &state), *tab);
            same.extend(english.intersection(&danish).cloned());
        }
    }
    same.extend(MISSING.take());
    same.retain(|text| !is_language_neutral(text));
    assert!(
        same.is_empty(),
        "not translated:\n{}",
        same.into_iter().collect::<Vec<_>>().join("\n")
    );
}

#[test]
fn translations_are_complete_and_unambiguous() {
    let names = |text: &str| -> BTreeSet<String> {
        text.split('{')
            .skip(1)
            .filter_map(|part| Some(part.split_once('}')?.0.to_owned()))
            .collect()
    };
    let mut seen = BTreeSet::new();
    for (english, danish) in TABLES.iter().copied().flatten() {
        assert!(seen.insert(*english), "listed twice: {english}");
        assert!(!danish.trim().is_empty(), "empty: {english}");
        assert_eq!(names(english), names(danish), "values differ: {english}");
    }
}

/// A changed English text silently loses its translation; find those.
#[test]
fn every_translation_belongs_to_a_text_in_the_code() {
    fn read(dir: &std::path::Path, code: &mut String) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path.is_dir() && !["target", "translate", "tests"].contains(&name.as_str()) {
                read(&path, code);
            } else if name.ends_with(".rs") && !name.starts_with("translate") {
                code.push_str(&std::fs::read_to_string(path).unwrap());
            }
        }
    }
    let mut code = String::new();
    read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")), &mut code);
    // Join string literals that continue on the next line.
    let code = code.replace("\r\n", "\n");
    let mut lines = code.split("\\\n");
    let mut joined = lines.next().unwrap().to_owned();
    lines.for_each(|line| joined.push_str(line.trim_start()));
    let joined = joined.replace("\\\"", "\"");
    let unknown: Vec<_> = TABLES
        .iter()
        .copied()
        .flatten()
        .filter(|(english, _)| {
            let parts = english
                .split('{')
                .map(|part| part.split_once('}').map_or(part, |p| p.1));
            !parts.into_iter().all(|part| joined.contains(part))
        })
        .collect();
    assert!(unknown.is_empty(), "no such text in the code: {unknown:#?}");
}

#[test]
fn templates_keep_the_values() {
    assert_eq!(
        match_template("{model} needs {n} MiB.", "large-v3 needs 4352 MiB."),
        Some(vec![("model", "large-v3"), ("n", "4352")])
    );
    assert_eq!(
        match_template("Captured: {chord}", "Captured: ctrl+f9"),
        Some(vec![("chord", "ctrl+f9")])
    );
    assert_eq!(match_template("Captured: {chord}", "Other: x"), None);
    assert_eq!(match_template("{a} is on.", "it is off."), None);
}
