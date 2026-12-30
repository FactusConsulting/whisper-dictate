use super::super::render_test_support::{painted_texts_after_frames, rendered_texts_for_tab};
use super::super::test_support::{test_app, EnvVarGuard};
use super::*;
use std::collections::BTreeSet;

/// Names, units and values that are the same in both languages.
fn is_language_neutral(text: &str) -> bool {
    NEUTRAL.contains(&text)
        || EXACT.get(text) == Some(&text)
        || text.split_whitespace().count() == 1 && text.contains(['-', '/', '+', '.'])
        || !text.chars().any(|c| c.is_ascii_lowercase())
        || is_keyed_danish_text(text)
        // The first item of the benchmark corpus.
        || text.ends_with("Okay, lad os prøve at køre testen igen.")
        // The starter profile and other profile values.
        || text == "Example (change or remove it)"
        || ["ExampleApp.exe", "Example Window"].contains(&text)
        || text.starts_with("[  {")
        // Sidebar and status texts from `text.rs`, painted with an icon.
        || text.starts_with(|c: char| ('\u{e000}'..='\u{f8ff}').contains(&c))
}

/// Already Danish: one of the keyed strings.
fn is_keyed_danish_text(text: &str) -> bool {
    static KEYED: LazyLock<String> = LazyLock::new(|| {
        let source = include_str!("text.rs");
        let danish = &source[source.find("fn label_danish").unwrap()..];
        join_literals(&[danish, include_str!("corpus_record.rs")].concat())
    });
    KEYED.contains(&format!("\"{text}\""))
}

/// Rust source with string literals that span lines put on one line, and
/// escaped quotes shown as plain ones.
fn join_literals(code: &str) -> String {
    let code = code.replace("\r\n", "\n");
    let mut lines = code.split("\\\n");
    let mut joined = lines.next().unwrap().to_owned();
    lines.for_each(|line| joined.push_str(line.trim_start()));
    joined.replace("\\\"", "\"")
}

/// Product names, config values and headings that are the same in Danish.
const NEUTRAL: &[&str] = &[
    "Danish Quality",
    "Danish Turbo",
    "Test",
    "Backend",
    "Model",
    "Status",
    "vtest",
    "auto",
    "cpu",
    "pause",
    "whisper",
    "groq",
    "off",
    "ollama",
    "openai",
    "vtest — vtest",
    // egui's own warning in debug builds.
    "Unaligned",
];

type State = Box<dyn Fn(&mut WhisperDictateApp)>;

/// Pages whose text is translated.
const TRANSLATED_TABS: &[Tab] = &[
    Tab::Speech,
    Tab::Shortcuts,
    Tab::Quality,
    Tab::Dictionary,
    Tab::Output,
    Tab::Post,
    Tab::Profiles,
    Tab::System,
];

fn app(language: &str, adjust: &dyn Fn(&mut WhisperDictateApp)) -> WhisperDictateApp {
    let mut app = test_app(AppSettings {
        ui_language: language.to_owned(),
        ..AppSettings::default()
    });
    app.audio_devices_loaded = true;
    app.settings.update_check = false;
    app.tray.disable();
    app.gpu_total_mb = Some(8192);
    adjust(&mut app);
    app
}

fn cloud(provider: &'static str, model: &'static str) -> State {
    Box::new(move |app| {
        app.settings.stt_backend = "openai".to_owned();
        app.settings.stt_provider = provider.to_owned();
        app.settings.stt_model = model.to_owned();
    })
}

fn local_only(app: &mut WhisperDictateApp) {
    app.settings.local_only = true;
    app.saved_settings.local_only = true;
}

fn post(processor: &'static str) -> State {
    Box::new(move |app| {
        app.settings.post_mode = "email".to_owned();
        app.settings.post_processor = processor.to_owned();
        app.normalize_postprocessor_settings();
        app.settings.post_redact = true;
    })
}

/// States of a page that together show every setting on it.
fn states(tab: Tab) -> Vec<State> {
    let mut states: Vec<State> = vec![Box::new(|_| {})];
    states.extend::<Vec<State>>(match tab {
        Tab::Speech => vec![
            Box::new(|app| app.gpu_total_mb = None),
            Box::new(|app| {
                local_only(app);
                app.settings.device = "cpu".to_owned();
            }),
            Box::new(|app| {
                local_only(app);
                cloud("openai", "whisper-1")(app);
            }),
            cloud("openai", crate::cloud_api::OPENAI_LIVE_MODEL),
            cloud("groq", "whisper-large-v3-turbo"),
            cloud("custom", "my-model"),
            cloud("custom", crate::cloud_api::HVISKE_V6),
            Box::new(|app| {
                app.usage = ["local", "openai", "openai-live", "groq", "custom"]
                    .map(|engine| (engine.to_owned(), 90.0))
                    .into();
            }),
        ],
        Tab::Shortcuts => vec![Box::new(|app| {
            local_only(app);
            app.runtime_state = RuntimeState::Running;
            app.settings.copy_last_hotkey = "ctrl+shift+f8".to_owned();
        })],
        Tab::Quality => vec![
            cloud("openai", crate::cloud_api::OPENAI_LIVE_MODEL),
            Box::new(|app| app.settings.audio_ducking = true),
        ],
        Tab::Dictionary => vec![Box::new(|app| app.dictionary_preview = "vtest".to_owned())],
        Tab::Output => vec![Box::new(|app| {
            app.settings.command_hook = "vtest".to_owned();
            app.history_preview = "vtest".to_owned();
        })],
        Tab::Post => vec![
            Box::new(|app| app.settings.post_mode = "clean".to_owned()),
            post("ollama"),
            post("openai"),
            post("groq"),
        ],
        Tab::Profiles => vec![
            Box::new(|app| {
                app.window_options = vec![("vtest".to_owned(), "vtest".to_owned())];
                app.active_profile = Some("vtest".to_owned());
                app.settings.profiles_json = r#"[
                    {"name": "vtest", "match": {}, "settings": {"model": "vtest"}},
                    {"name": "vtest", "match": {"title": [1]}, "enabled": false}
                ]"#
                .to_owned();
            }),
            Box::new(|app| app.profiles_as_json = true),
            Box::new(|app| app.settings.profiles_json = "vtest".to_owned()),
        ],
        Tab::System => vec![Box::new(|app| {
            app.settings.feedback_sounds = true;
            app.settings.inject_json = true;
            app.settings.update_check = true;
            app.metrics_preview = "vtest".to_owned();
        })],
        Tab::Log => vec![],
    });
    states
}

/// No downloaded models and no overrides from this machine.
fn clean_environment() -> impl Sized {
    let cache = tempfile::tempdir().unwrap();
    let path = cache.path().to_string_lossy().into_owned();
    let variables = [
        EnvVarGuard::set("LOCALAPPDATA", &path),
        EnvVarGuard::set("XDG_CACHE_HOME", &path),
        EnvVarGuard::remove(crate::ui::app::WHISPER_MODEL_PATH_ENV),
        EnvVarGuard::remove("VOICEPI_LOCAL_ONLY"),
    ];
    (variables, cache)
}

#[test]
fn danish_pages_have_no_english_text_left() {
    let _lock = crate::test_env_lock::lock_env();
    let _environment = clean_environment();
    MISSING.with_borrow_mut(BTreeSet::clear);
    let mut same = BTreeSet::new();
    for tab in TRANSLATED_TABS {
        for state in states(*tab) {
            for mode in ["advanced", "simple"] {
                let render = |language| {
                    let mut app = app(language, &state);
                    app.settings.ui_settings_mode = mode.to_owned();
                    rendered_texts_for_tab(&mut app, *tab)
                };
                same.extend(render("en").intersection(&render("da")).cloned());
            }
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

/// Danish is often longer: check the smallest window at a large text size.
/// Columns take their width from the previous frame, so let them settle first.
#[test]
fn pages_fit_the_smallest_window_at_large_text() {
    const WIDTH: f32 = 1000.0;
    let _lock = crate::test_env_lock::lock_env();
    let _environment = clean_environment();
    let mut outside = BTreeSet::new();
    let mut overlapping = BTreeSet::new();
    for tab in TRANSLATED_TABS {
        for (state, language) in states(*tab)
            .iter()
            .flat_map(|state| [(state, "en"), (state, "da")])
        {
            let mut app = app(language, state);
            app.settings.ui_settings_mode = "advanced".to_owned();
            app.settings.ui_text_scale = "1.3".to_owned();
            // A long value scrolls inside its field.
            app.settings.dictionary.clear();
            app.selected_tab = *tab;
            let painted = painted_texts_after_frames(&mut app, egui::vec2(WIDTH, 5_000.0), 4);
            for (index, text) in painted.iter().enumerate() {
                if text.rect.right() > WIDTH {
                    outside.insert(format!(
                        "{:.0} {language}: {}",
                        text.rect.right(),
                        text.text
                    ));
                }
                for other in &painted[index + 1..] {
                    let overlap = text.lines.iter().any(|line| {
                        other.lines.iter().any(|other| {
                            let shared = line.intersect(*other);
                            shared.width() > 2.0 && shared.height() > 4.0
                        })
                    });
                    if overlap {
                        overlapping
                            .insert(format!("{language}: {:?} and {:?}", text.text, other.text));
                    }
                }
            }
        }
    }
    assert!(outside.is_empty(), "runs past the edge: {outside:#?}");
    assert!(overlapping.is_empty(), "overlaps: {overlapping:#?}");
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

/// The code in `folder`, except the translations and tests.
fn source_code(folder: &str) -> String {
    fn read(dir: &std::path::Path, code: &mut String) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path.is_dir() && !["target", "translate", "tests"].contains(&name.as_str()) {
                read(&path, code);
            } else if name.ends_with(".rs")
                && !name.starts_with("translate")
                && !name.ends_with("_tests.rs")
            {
                code.push_str(&std::fs::read_to_string(path).unwrap());
            }
        }
    }
    let mut code = String::new();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    read(&root.join(folder), &mut code);
    code
}

/// A changed English text silently loses its translation; find those.
#[test]
fn every_translation_belongs_to_a_text_in_the_code() {
    let joined = join_literals(&source_code(""));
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

#[test]
fn values_that_are_known_texts_are_translated_too() {
    assert_eq!(
        translate_template(
            "Usable, but input is quiet, speech/noise contrast is marginal. \
             The levels are set. Save settings to keep them."
        )
        .unwrap(),
        "Kan bruges, men lyden er svag, der er en del baggrundsstøj. \
         Niveauerne er sat. Gem indstillingerne for at beholde dem."
    );
}

/// The fixed parts of a text with `{…}` values.
fn fixed_parts(text: &str) -> Vec<&str> {
    text.split('{')
        .map(|part| part.split_once('}').map_or(part, |(_, fixed)| fixed))
        .collect()
}

#[test]
fn every_status_message_is_translated() {
    let assignment = regex::Regex::new(
        r#"(?:settings_status|api_key_status|last_runtime_error|let (?:mut )?(?:message|status))\s*=\s*(?:Some\()?(?:format!\(\s*)?"((?:[^"\\]|\\.)*)""#,
    )
    .unwrap();
    // Escaped quotes stay escaped, so a literal ends at its closing quote.
    let code = source_code("ui").replace("\r\n", "\n");
    let code = regex::Regex::new(r"\\\n\s*")
        .unwrap()
        .replace_all(&code, "");
    let known: BTreeSet<_> = TABLES
        .iter()
        .copied()
        .flatten()
        .map(|(english, _)| fixed_parts(english))
        .collect();
    let mut found = 0;
    let missing: BTreeSet<_> = assignment
        .captures_iter(&code)
        .map(|captures| captures.get(1).unwrap().as_str())
        .inspect(|_| found += 1)
        .flat_map(|text| text.split(" | "))
        .filter(|text| {
            let fixed = fixed_parts(text);
            let has_words = fixed.iter().any(|part| part.contains(char::is_alphabetic));
            has_words && !known.contains(&fixed)
        })
        .collect();
    assert!(found > 40, "only {found} messages found");
    assert!(missing.is_empty(), "not translated: {missing:#?}");
}

#[test]
fn messages_are_translated_part_by_part() {
    let context = egui::Context::default();
    set_text_language(&context, "da");
    let mut shown = Vec::new();
    let mut output = context.run_ui(egui::RawInput::default(), |ui| {
        shown = [
            "API key rejected.\nCheck the key in Speech settings.\nInvalid key: sk-1",
            "Saved settings: C:\\a | Cleared saved Groq API key.   ·   No Groq API key saved.",
        ]
        .map(|text| tr_message(ui, text))
        .to_vec();
    });
    output.textures_delta.clear();
    assert_eq!(
        shown,
        [
            "API-nøglen blev afvist. Tjek nøglen under Tale. Invalid key: sk-1",
            "Indstillingerne er gemt: C:\\a | Den gemte API-nøgle til Groq er fjernet.   ·   \
             Der er ikke gemt en API-nøgle til Groq.",
        ]
    );
}

/// The UI fonts draw a box for a character they lack.
#[test]
fn every_shown_character_is_in_the_fonts() {
    let context = egui::Context::default();
    let mut missing = BTreeSet::new();
    let mut output = context.run_ui(egui::RawInput::default(), |ui| {
        for (english, danish) in TABLES.iter().copied().flatten() {
            for text in [english, danish] {
                for style in [egui::TextStyle::Body, egui::TextStyle::Small] {
                    let font = style.resolve(ui.style());
                    let has_all = ui.fonts_mut(|fonts| fonts.has_glyphs(&font, text));
                    if !has_all {
                        missing.insert((*text).to_owned());
                    }
                }
            }
        }
    });
    output.textures_delta.clear();
    assert!(missing.is_empty(), "not in the fonts: {missing:#?}");
}
