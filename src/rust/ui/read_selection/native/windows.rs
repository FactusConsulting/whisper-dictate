use ::windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use ::windows::Win32::UI::Accessibility::{
    CUIAutomation8, IUIAutomation2, IUIAutomationTextPattern, UIA_TextPatternId,
};
use crossbeam_channel::RecvTimeoutError;

use super::{Arc, Duration, Press, Receiver, Result, MAX_CHARS, NO_SELECTION, STALE, UNAVAILABLE};
use crate::hotkey::manager::{win_registerhotkey, NoopRawTap, TrackerOutput};
use crate::hotkey::InjectionGuard;

pub(super) fn listen(
    raw: &str,
    stop: Receiver<()>,
    press: impl Fn() + Send + Sync + 'static,
) -> Result<()> {
    let (handle, thread) = win_registerhotkey::spawn_with_raw_tap(
        Arc::new(InjectionGuard::new()),
        move |event| {
            if event == TrackerOutput::ChordPress {
                press();
            }
        },
        NoopRawTap,
    )
    .map_err(|_| UNAVAILABLE)?;
    let keys = raw.split('+').map(|key| key.trim().to_owned()).collect();
    let result = handle
        .register(keys)
        .map_err(|_| UNAVAILABLE)
        .and_then(|_| {
            while matches!(
                stop.recv_timeout(Duration::from_secs(1)),
                Err(RecvTimeoutError::Timeout)
            ) {
                if !handle.is_listener_alive() {
                    return Err(UNAVAILABLE);
                }
            }
            Ok(())
        });
    handle.shutdown();
    thread.join();
    result
}

pub(super) fn foreground() -> usize {
    // SAFETY: this obtains a borrowed window identifier, never dereferenced.
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() as usize }
}

struct Apartment;

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: paired with the successful initialization on this worker thread.
        unsafe { CoUninitialize() };
    }
}

pub(super) fn selection(press: &Press) -> Result<String> {
    if press.foreground == 0 || foreground() != press.foreground {
        return Err(STALE);
    }
    let text = focused_text().ok_or(NO_SELECTION)?;
    if foreground() != press.foreground {
        return Err(STALE);
    }
    Ok(text)
}

/// Query TextPattern directly. Ctrl+C is ambiguous in editors that copy an
/// entire line for an empty selection, and would overwrite non-text formats.
fn focused_text() -> Option<String> {
    // SAFETY: all COM calls and releases run on this MTA worker. The automation
    // interfaces are dropped before the apartment, including on early returns.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()?;
        let _apartment = Apartment;
        let automation: IUIAutomation2 =
            CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).ok()?;
        automation.SetConnectionTimeout(300).ok()?;
        automation.SetTransactionTimeout(300).ok()?;
        let focus = automation.GetFocusedElement().ok()?;
        if focus.CurrentIsPassword().ok()?.as_bool()
            || !focus.CurrentHasKeyboardFocus().ok()?.as_bool()
        {
            return None;
        }
        let pattern: IUIAutomationTextPattern =
            focus.GetCurrentPatternAs(UIA_TextPatternId).ok()?;
        let selected = pattern.GetSelection().ok()?;
        if selected.Length().ok()? != 1 {
            return None;
        }
        let range = selected.GetElement(0).ok()?;
        let text = range.GetText((2 * MAX_CHARS + 1) as i32).ok()?;
        let current = pattern.GetSelection().ok()?;
        if current.Length().ok()? != 1
            || !range.Compare(&current.GetElement(0).ok()?).ok()?.as_bool()
        {
            return None;
        }
        let now = automation.GetFocusedElement().ok()?;
        if !automation.CompareElements(&focus, &now).ok()?.as_bool()
            || now.CurrentIsPassword().ok()?.as_bool()
        {
            return None;
        }
        String::from_utf16(&text).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_foreground_refuses_to_capture_even_if_focus_recovers() {
        let press = Press {
            at: std::time::Instant::now(),
            foreground: 0,
        };
        assert_eq!(selection(&press), Err(STALE));
    }
}
