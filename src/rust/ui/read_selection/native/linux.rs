//! An X11 grab coexists with the PTT driver's process-wide rdev callback. On
//! Wayland, read only the trigger and modifiers using nonblocking evdev devices
//! so disabling the shortcut also releases the file descriptors.

mod atspi;

use crossbeam_channel::RecvTimeoutError;
use evdev::{AttributeSet, Device, EventType, InputEvent, KeyCode};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt, GrabMode, ModMask};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;

use super::super::{parse, Binding, ALT, CTRL, META, SHIFT};
use super::{Duration, Press, Receiver, Result, UNAVAILABLE};

pub(super) fn selection(press: &Press) -> Result<String> {
    atspi::selection(press)
}

pub(super) fn listen(raw: &str, stop: Receiver<()>, press: impl Fn()) -> Result<()> {
    let binding = parse(raw, false).ok_or(UNAVAILABLE)?;
    if std::env::var("XDG_SESSION_TYPE").is_ok_and(|s| s.eq_ignore_ascii_case("wayland"))
        || std::env::var_os("WAYLAND_DISPLAY").is_some_and(|s| !s.is_empty())
    {
        wayland(binding, stop, press)
    } else {
        let (connection, keycode) = grab_shortcut(binding, None).map_err(|_| UNAVAILABLE)?;
        x11(connection, keycode, stop, press).map_err(|_| UNAVAILABLE)
    }
}

fn listening(stop: &Receiver<()>) -> bool {
    matches!(
        stop.recv_timeout(Duration::from_millis(15)),
        Err(RecvTimeoutError::Timeout)
    )
}

fn keysym(name: &str) -> Option<u32> {
    match name {
        "space" => Some(0x20),
        "esc" => Some(0xff1b),
        "tab" => Some(0xff09),
        "enter" => Some(0xff0d),
        "pause" => Some(0xff13),
        _ if name.len() == 1 => Some(u32::from(name.as_bytes()[0])),
        _ => Some(0xffbd + name.strip_prefix('f')?.parse::<u32>().ok()?),
    }
}

fn grab_shortcut(
    binding: Binding<'_>,
    display: Option<&str>,
) -> anyhow::Result<(RustConnection, u8)> {
    let (connection, screen) = x11rb::connect(display)?;
    let setup = connection.setup();
    let root = setup.roots[screen].root;
    let symbol = keysym(binding.trigger).ok_or_else(|| anyhow::anyhow!(UNAVAILABLE))?;
    let count = setup.max_keycode - setup.min_keycode + 1;
    let map = connection
        .get_keyboard_mapping(setup.min_keycode, count)?
        .reply()?;
    let position = map
        .keysyms
        .chunks_exact(usize::from(map.keysyms_per_keycode))
        .position(|group| group[0] == symbol)
        .ok_or_else(|| anyhow::anyhow!(UNAVAILABLE))?;
    let keycode = setup.min_keycode + position as u8;
    let mut mods = ModMask::default();
    for (flag, mask) in [
        (CTRL, ModMask::CONTROL),
        (SHIFT, ModMask::SHIFT),
        (ALT, ModMask::M1),
        (META, ModMask::M4),
    ] {
        if binding.mods & flag != 0 {
            mods |= mask;
        }
    }
    // Caps Lock and Num Lock must not disable the shortcut.
    for locks in [
        ModMask::default(),
        ModMask::LOCK,
        ModMask::M2,
        ModMask::LOCK | ModMask::M2,
    ] {
        connection
            .grab_key(
                false,
                root,
                mods | locks,
                keycode,
                GrabMode::ASYNC,
                GrabMode::ASYNC,
            )?
            .check()?;
    }
    Ok((connection, keycode))
}

fn x11(
    connection: RustConnection,
    keycode: u8,
    stop: Receiver<()>,
    press: impl Fn(),
) -> anyhow::Result<()> {
    let mut held = false;
    let mut released = None;
    while listening(&stop) {
        while let Some(event) = connection.poll_for_event()? {
            match event {
                Event::KeyPress(key) if key.detail == keycode && key.response_type & 0x80 == 0 => {
                    // X11 auto-repeat may synthesize a same-timestamp release/press pair.
                    if !held && released != Some(key.time) {
                        press();
                    }
                    held = true;
                }
                Event::KeyRelease(key)
                    if key.detail == keycode && key.response_type & 0x80 == 0 =>
                {
                    held = false;
                    released = Some(key.time);
                }
                _ => {}
            }
        }
    }
    Ok(())
}

const MODIFIERS: [(KeyCode, KeyCode, u8); 4] = [
    (KeyCode::KEY_LEFTCTRL, KeyCode::KEY_RIGHTCTRL, CTRL),
    (KeyCode::KEY_LEFTALT, KeyCode::KEY_RIGHTALT, ALT),
    (KeyCode::KEY_LEFTSHIFT, KeyCode::KEY_RIGHTSHIFT, SHIFT),
    (KeyCode::KEY_LEFTMETA, KeyCode::KEY_RIGHTMETA, META),
];

struct Keyboard {
    device: Device,
    down: AttributeSet<KeyCode>,
}

impl Keyboard {
    fn open(device: Device, trigger: KeyCode) -> Option<Self> {
        if device
            .name()
            .is_some_and(crate::hotkey::manager::evdev_driver::name_is_injection_device)
            || !device.supported_keys()?.contains(trigger)
        {
            return None;
        }
        device.set_nonblocking(true).ok()?;
        let down = device.get_key_state().ok()?;
        Some(Self { device, down })
    }

    fn poll(&mut self, trigger: KeyCode, expected: u8, press: &impl Fn()) -> bool {
        let events = match self.device.fetch_events() {
            Ok(events) => events,
            Err(error) => return error.kind() == std::io::ErrorKind::WouldBlock,
        };
        for event in events {
            if shortcut_pressed(&mut self.down, event, trigger, expected) {
                press();
            }
        }
        true
    }
}

fn shortcut_pressed(
    down: &mut AttributeSet<KeyCode>,
    event: InputEvent,
    trigger: KeyCode,
    expected: u8,
) -> bool {
    if event.event_type() != EventType::KEY {
        return false;
    }
    let key = KeyCode(event.code());
    if key == trigger && event.value() == 1 && modifiers(down) == expected {
        return true;
    }
    if MODIFIERS
        .iter()
        .any(|&(left, right, _)| key == left || key == right)
    {
        if event.value() == 0 {
            down.remove(key);
        } else {
            down.insert(key);
        }
    }
    false
}

fn modifiers(down: &AttributeSet<KeyCode>) -> u8 {
    let mut flags = 0;
    for (left, right, bit) in MODIFIERS {
        if down.contains(left) || down.contains(right) {
            flags |= bit;
        }
    }
    flags
}

fn wayland(binding: Binding<'_>, stop: Receiver<()>, press: impl Fn()) -> Result<()> {
    let trigger = format!("KEY_{}", binding.trigger.to_ascii_uppercase())
        .parse::<KeyCode>()
        .map_err(|_| UNAVAILABLE)?;
    let mut devices: Vec<_> = evdev::enumerate()
        .filter_map(|(_, device)| Keyboard::open(device, trigger))
        .collect();
    while listening(&stop) {
        devices.retain_mut(|device| device.poll(trigger, binding.mods, &press));
        if devices.is_empty() {
            return Err(
                "The Wayland read-aloud shortcut needs read access to a keyboard in /dev/input.",
            );
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "linux_tests.rs"]
mod tests;
