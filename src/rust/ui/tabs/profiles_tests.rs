use super::super::render_test_support::{
    click_last_text, click_text, contains_text, rendered_texts_for_tab, type_after_text,
};
use super::super::test_support::test_app;
use super::*;

fn app(profiles: Value) -> WhisperDictateApp {
    let mut app = test_app(AppSettings {
        profiles_json: profiles.to_string(),
        ..AppSettings::default()
    });
    app.audio_devices_loaded = true;
    app.settings.update_check = false;
    app.tray.disable();
    app.selected_tab = Tab::Profiles;
    app
}

fn stored(app: &WhisperDictateApp) -> Value {
    serde_json::from_str(&app.settings.profiles_json).unwrap()
}

fn two_profiles() -> Value {
    serde_json::json!([
        {
            "name": "Editor",
            "match": {"process": ["Code", "Zed"]},
            "settings": {"lang": "en", "inject_mode": "paste", "initial_prompt": "Rust"}
        },
        {"name": "Chat", "match": {"title": "Slack"}, "settings": {}}
    ])
}

#[test]
fn the_form_shows_a_profile_and_does_not_rewrite_it() {
    let mut app = app(two_profiles());
    app.active_profile = Some("Editor".to_owned());
    let before = app.settings.profiles_json.clone();
    let texts = rendered_texts_for_tab(&mut app, Tab::Profiles);
    for text in [
        "Editor",
        "Code, Zed",
        "English",
        "Pasting",
        "Use the normal setting",
        "initial_prompt (edit as JSON)",
        "Profile 1 – used for the last dictation",
        "Slack",
    ] {
        assert!(contains_text(&texts, text), "missing {text}: {texts:?}");
    }
    assert!(!contains_text(&texts, "used everywhere"));
    assert_eq!(app.settings.profiles_json, before);
}

#[test]
fn the_buttons_add_and_remove_profiles() {
    let mut app = app(serde_json::json!([]));
    click_text(&mut app, "Add a profile");
    assert_eq!(
        stored(&app),
        serde_json::json!([{"name": "", "match": {}, "settings": {}}])
    );
    let texts = rendered_texts_for_tab(&mut app, Tab::Profiles);
    assert!(contains_text(&texts, "used everywhere"));

    click_text(&mut app, icons::ICON_DELETE.codepoint);
    assert_eq!(stored(&app), serde_json::json!([]));
}

#[test]
fn moving_up_changes_which_profile_is_tried_first() {
    let mut app = app(two_profiles());
    click_last_text(&mut app, icons::ICON_ARROW_UPWARD.codepoint);
    assert_eq!(stored(&app)[0]["name"], "Chat");
    assert_eq!(stored(&app)[1], two_profiles()[0]);
}

#[test]
fn text_that_is_not_a_profile_list_stays_in_the_json_editor() {
    let mut app = app(serde_json::json!({"not": "a list"}));
    let before = app.settings.profiles_json.clone();
    let texts = rendered_texts_for_tab(&mut app, Tab::Profiles);
    assert!(contains_text(&texts, "not a valid list of profiles"));
    assert!(!contains_text(&texts, "Add a profile"));
    assert_eq!(app.settings.profiles_json, before);
}

#[test]
fn json_and_form_can_be_switched() {
    let mut app = app(two_profiles());
    click_text(&mut app, "Edit as JSON");
    assert!(app.profiles_as_json);
    click_text(&mut app, "Back to the form");
    assert!(!app.profiles_as_json);
    assert_eq!(stored(&app), two_profiles());
}

#[test]
fn several_programs_can_be_typed_with_commas() {
    let mut app = app(two_profiles());
    type_after_text(&mut app, "Slack", ", Teams");
    assert_eq!(
        stored(&app)[1]["match"],
        serde_json::json!({"title": ["Slack", "Teams"]})
    );
}
