use super::*;

const RICH: &str = r#"[
  {
    "color": "blue",
    "match": { "class": "Chrome", "process": ["Code", "Cursor"], "title": "repo" },
    "name": "Editor",
    "settings": { "initial_prompt": "Kubernetes", "lang": "en", "min_record_seconds": 1 }
  }
]"#;

#[test]
fn reading_and_writing_without_an_edit_changes_nothing() {
    let profiles = parse(RICH).unwrap();
    let written: Value = serde_json::from_str(&to_json(&profiles)).unwrap();
    assert_eq!(written, serde_json::from_str::<Value>(RICH).unwrap());
}

#[test]
fn an_edit_keeps_keys_the_form_does_not_know() {
    let mut profiles = parse(RICH).unwrap();
    let profile = &mut profiles[0];
    assert_eq!(
        match_text(profile, "process").as_deref(),
        Some("Code, Cursor")
    );
    assert_eq!(match_text(profile, "title").as_deref(), Some("repo"));
    assert_eq!(setting(profile, "lang"), "en");
    assert_eq!(
        other_settings(profile),
        ["initial_prompt", "min_record_seconds"]
    );

    set_match(profile, "process", "Code, , Zed ");
    set_match(profile, "title", "");
    set_setting(profile, "lang", "");
    set_setting(profile, "post_mode", "clean");
    set_on(profile, false);

    assert_eq!(
        Value::from(profile.clone()),
        json!({
            "color": "blue",
            "enabled": false,
            "match": {"class": "Chrome", "process": ["Code", "Zed"]},
            "name": "Editor",
            "settings": {"initial_prompt": "Kubernetes", "min_record_seconds": 1, "post_mode": "clean"}
        })
    );
    set_on(profile, true);
    assert!(!profile.contains_key("enabled"));
}

#[test]
fn rules_the_form_cannot_show_are_left_to_the_json_editor() {
    for rule in [json!(["a, b"]), json!([1]), json!(true), json!({})] {
        let profile = json!({"match": {"title": rule}});
        assert_eq!(match_text(profile.as_object().unwrap(), "title"), None);
    }
    let profile = json!({"match": "all"});
    assert_eq!(match_text(profile.as_object().unwrap(), "title"), None);
    for text in ["{", r#"{"not": "a list"}"#, r#"["not a profile"]"#] {
        assert!(parse(text).is_none(), "{text}");
    }
}

#[test]
fn a_picked_program_matches_by_its_file_name() {
    for (process, name, rule) in [
        ("Code.exe", "Code", json!({"process": "Code.exe"})),
        ("", "", json!({})),
    ] {
        let profile = new_profile(process);
        assert_eq!(profile["name"], name);
        assert_eq!(profile["match"], rule);
        assert_eq!(profile["settings"], json!({}));
    }
    let profiles = Value::from(vec![Value::from(new_profile("Code.exe"))]);
    let matched = crate::profiles::match_profile(&profiles, Some("main.rs"), Some("Code.exe"));
    assert_eq!(matched.name.as_deref(), Some("Code"));
}

#[test]
fn the_older_language_key_is_shown_and_replaced() {
    for (choice, expected) in [("en", json!({"lang": "en"})), ("", json!({}))] {
        let mut profiles = parse(r#"[{"settings": {"language": "da", "lang": "de"}}]"#).unwrap();
        let profile = &mut profiles[0];
        assert_eq!(setting(profile, "lang"), "da");
        assert!(other_settings(profile).is_empty());
        set_setting(profile, "lang", choice);
        assert_eq!(profile["settings"], expected);
    }
}

#[test]
fn an_empty_language_key_does_not_hide_the_other_one() {
    for empty in [Value::Null, json!("")] {
        let settings = json!({"language": empty, "lang": "en"});
        let mut profiles = parse(&json!([{"settings": settings}]).to_string()).unwrap();
        assert_eq!(setting(&profiles[0], "lang"), "en");
        set_setting(&mut profiles[0], "lang", "");
        assert_eq!(profiles[0]["settings"], json!({}));
    }
}
