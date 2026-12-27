use crate::runtime::RuntimeState;
use crate::ui::{
    egui, test_support::test_app, AppSettings, HotkeyCaptureState, HotkeyVerificationSession,
};

#[test]
fn applying_a_captured_shortcut_updates_settings_and_status() {
    let mut app = test_app(AppSettings::default());
    app.hotkey_capture = HotkeyCaptureState::Pending("ctrl_l+f9".to_owned());

    app.apply_captured_hotkey("ctrl_l+f9");

    assert_eq!(app.settings.key, "ctrl_l+f9");
    assert_eq!(app.hotkey_capture, HotkeyCaptureState::Idle);
    assert!(app.settings_status.contains("Shortcut set to ctrl_l+f9"));
}

#[test]
fn applying_an_unsupported_shortcut_cancels_capture_without_changing_settings() {
    let mut app = test_app(AppSettings::default());
    let original = app.settings.key.clone();
    app.hotkey_capture = HotkeyCaptureState::Pending("no-such-key".to_owned());

    app.apply_captured_hotkey("no-such-key");

    assert_eq!(app.settings.key, original);
    assert_eq!(app.hotkey_capture, HotkeyCaptureState::Idle);
    assert!(app.settings_status.contains("not supported"));
}

#[test]
fn capture_requires_a_stopped_runtime() {
    let mut app = test_app(AppSettings::default());
    app.runtime_state = RuntimeState::Running;

    app.start_hotkey_capture();

    assert_eq!(app.hotkey_capture, HotkeyCaptureState::Idle);
    assert!(app.settings_status.contains("Stop the runtime"));
}

#[test]
fn capture_cannot_overlap_an_active_guided_verification() {
    let mut app = test_app(AppSettings::default());
    let (session, _tx) = HotkeyVerificationSession::synthetic("pause", "test-stub");
    app.hotkey_verification_session = Some(session);

    app.start_hotkey_capture();

    assert_eq!(app.hotkey_capture, HotkeyCaptureState::Idle);
    assert!(app.hotkey_verification_session.is_some());
    assert!(app
        .settings_status
        .contains("Stop the guided shortcut test"));
}

#[test]
fn clicked_links_are_opened_once_and_other_commands_are_kept() {
    let ctx = egui::Context::default();
    let mut app = test_app(AppSettings::default());
    let opened = std::cell::RefCell::new(Vec::new());
    let url = "https://platform.openai.com/api-keys";

    let mut frame = |events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(400.0, 200.0),
            )),
            events,
            ..Default::default()
        };
        let mut at = egui::Pos2::ZERO;
        let mut output = ctx.run_ui(input, |ui| {
            at = ui.hyperlink_to("Open OpenAI API keys", url).rect.center();
            ui.ctx().copy_text("kept".to_owned());
            app.open_clicked_links(ui.ctx(), |url| {
                opened.borrow_mut().push(url.to_owned());
                anyhow::bail!("no browser")
            });
        });
        output.textures_delta.clear();
        let commands = &output.platform_output.commands;
        assert!(commands.iter().any(
            |command| matches!(command, egui::OutputCommand::CopyText(text) if text == "kept")
        ));
        assert!(!commands
            .iter()
            .any(|command| matches!(command, egui::OutputCommand::OpenUrl(_))));
        at
    };

    let at = frame(Vec::new());
    frame(vec![egui::Event::PointerMoved(at)]);
    for pressed in [true, false] {
        frame(vec![egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::default(),
        }]);
    }
    frame(Vec::new());

    assert_eq!(*opened.borrow(), [url]);
    assert!(app.settings_status.contains("no browser"));
}
