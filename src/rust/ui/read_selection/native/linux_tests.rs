use super::*;

#[test]
fn invalid_shortcut_is_rejected_before_opening_a_device() {
    let (_stop, stopping) = crossbeam_channel::bounded(1);
    assert_eq!(
        listen("ctrl+ctrl+r", stopping, || panic!("invalid binding fired")),
        Err(UNAVAILABLE)
    );
}

#[test]
fn evdev_requires_exact_modifiers_and_a_fresh_trigger_press() {
    let mut down = AttributeSet::new();
    let mut key = |code: KeyCode, value| {
        let event = InputEvent::new(EventType::KEY.0, code.code(), value);
        shortcut_pressed(&mut down, event, KeyCode::KEY_F8, SHIFT | CTRL)
    };
    assert!(!key(KeyCode::KEY_RIGHTCTRL, 1));
    assert!(!key(KeyCode::KEY_F8, 1));
    assert!(!key(KeyCode::KEY_F8, 0));
    assert!(!key(KeyCode::KEY_LEFTSHIFT, 1));
    assert!(!key(KeyCode::KEY_RIGHTSHIFT, 1));
    assert!(!key(KeyCode::KEY_LEFTSHIFT, 0));
    assert!(key(KeyCode::KEY_F8, 1));
    assert!(!key(KeyCode::KEY_F8, 2));
    assert!(!key(KeyCode::KEY_F8, 0));
    assert!(!key(KeyCode::KEY_LEFTALT, 1));
    assert!(!key(KeyCode::KEY_F8, 1));
    assert!(!key(KeyCode::KEY_F8, 0));
    assert!(!key(KeyCode::KEY_LEFTALT, 0));
    assert!(key(KeyCode::KEY_F8, 1));
}

#[test]
fn evdev_non_key_events_cannot_change_modifiers() {
    let mut down = AttributeSet::new();
    let event = InputEvent::new(EventType::MISC.0, KeyCode::KEY_LEFTCTRL.code(), 1);
    assert!(!shortcut_pressed(&mut down, event, KeyCode::KEY_R, 0));
    let press = InputEvent::new(EventType::KEY.0, KeyCode::KEY_R.code(), 1);
    assert!(shortcut_pressed(&mut down, press, KeyCode::KEY_R, 0));
}

// enigo enables x11rb's XTEST extension with rust-injection.
#[cfg(feature = "rust-injection")]
mod x11_tests {
    use super::*;
    use std::io::{BufRead, BufReader, ErrorKind};
    use std::process::{Child, Command, Stdio};
    use x11rb::protocol::xproto::{KEY_PRESS_EVENT, KEY_RELEASE_EVENT};
    use x11rb::protocol::xtest::ConnectionExt as _;

    struct Xvfb(Child);

    impl Xvfb {
        fn start() -> Option<(Self, String)> {
            let mut server = match Command::new("Xvfb")
                .args(["-displayfd", "1", "-nolisten", "tcp", "-noreset"])
                .stdout(Stdio::piped())
                .spawn()
            {
                Ok(child) => Self(child),
                Err(error) if error.kind() == ErrorKind::NotFound => {
                    eprintln!("Skipping X11 shortcut test: Xvfb is not installed");
                    return None;
                }
                Err(error) => panic!("Could not start Xvfb: {error}"),
            };
            // -displayfd reports the private display only once it accepts connections.
            let mut line = String::new();
            BufReader::new(server.0.stdout.take().unwrap())
                .read_line(&mut line)
                .unwrap();
            let number: u16 = line.trim().parse().expect("Xvfb did not report a display");
            Some((server, format!(":{number}")))
        }
    }

    impl Drop for Xvfb {
        fn drop(&mut self) {
            // SIGTERM lets Xvfb remove its socket and display lock before exiting.
            // SAFETY: this is our own unreaped child process.
            unsafe { libc::kill(self.0.id() as libc::pid_t, libc::SIGTERM) };
            let _ = self.0.wait();
        }
    }

    #[test]
    fn supported_triggers_grab_distinct_keys_and_reject_conflicts() {
        let Some((_server, display)) = Xvfb::start() else {
            return;
        };
        let grab = |raw: &str| grab_shortcut(parse(raw, false).unwrap(), Some(&display));
        let mut active = Vec::new();
        for trigger in ["space", "esc", "tab", "enter", "pause", "r", "f8"] {
            active.push(grab(trigger).unwrap());
        }
        assert!(grab("f8").is_err());
        assert!(grab("not-a-key").is_err());
        assert!(grab("f99").is_err());
        drop(active);
        assert!(grab("f8").is_ok());
    }

    #[test]
    fn locks_preserve_shortcut_and_disabling_it_releases_the_grab() {
        let Some((_server, display)) = Xvfb::start() else {
            return;
        };
        let grab = || grab_shortcut(parse("ctrl+shift+f8", false).unwrap(), Some(&display));
        let (connection, keycode) = grab().unwrap();
        let (input, _) = x11rb::connect(Some(&display)).unwrap();
        let send = |event, key: KeyCode| {
            // Xvfb's evdev layout reserves the first eight X keycodes.
            let code = u8::try_from(key.code() + 8).unwrap();
            input
                .xtest_fake_input(event, code, 2, x11rb::NONE, 0, 0, 0)
                .unwrap()
                .check()
                .unwrap();
        };
        let tap = |key| {
            send(KEY_PRESS_EVENT, key);
            send(KEY_RELEASE_EVENT, key);
        };
        tap(KeyCode::KEY_F8);
        send(KEY_PRESS_EVENT, KeyCode::KEY_RIGHTCTRL);
        tap(KeyCode::KEY_F8);
        send(KEY_PRESS_EVENT, KeyCode::KEY_LEFTSHIFT);
        tap(KeyCode::KEY_F8);
        for lock in [
            KeyCode::KEY_CAPSLOCK,
            KeyCode::KEY_NUMLOCK,
            KeyCode::KEY_CAPSLOCK,
        ] {
            tap(lock);
            tap(KeyCode::KEY_F8);
        }
        let (stop, stopping) = crossbeam_channel::bounded(1);
        let (press, presses) = crossbeam_channel::unbounded();
        let listener = std::thread::spawn(move || {
            x11(connection, keycode, stopping, || press.send(()).unwrap())
        });
        presses
            .recv_timeout(Duration::from_secs(2))
            .expect("shortcut did not fire");
        drop(stop);
        listener.join().unwrap().unwrap();
        assert_eq!(1 + presses.iter().count(), 4);
        assert!(grab().is_ok());
    }
}
