//! Picker-only view of the device list.
//!
//! ALSA lists the system default under several aliases (`default`,
//! `sysdefault`, `pipewire`, `pulse`) and every microphone under several
//! plugins (`hw`, `plughw`, `dsnoop`). The Settings UI already offers
//! "(System default)", so its picker shows one entry per microphone instead.
//! Name lookups (`devices find`) and capture resolution keep the full list,
//! so a saved alias still resolves exactly.

use super::DeviceInfo;
use crate::audio::alsa_labels::{alsa_picker_entry, AlsaPickerEntry};

/// Drop ALSA system-default aliases and repeated plugins for the same
/// card and device. The first entry for a card and device is kept: it has
/// passed the same capture probe as the others, and capture resamples on
/// its own, so a `hw` entry needs no `plughw` conversion. Labels are
/// classified only on Linux (`is_alsa`), so other platforms are unchanged.
///
/// ALSA names a card by its id (`CARD=sofhdadsp`) and by its index
/// (`CARD=0`). `card_dir` maps either form to one key, the card's
/// directory under `/proc/asound` (`card0`), so both forms count as the
/// same microphone.
pub(super) fn hide_redundant_alsa_entries(
    devices: Vec<DeviceInfo>,
    is_alsa: bool,
    card_dir: impl Fn(&str) -> String,
) -> Vec<DeviceInfo> {
    if !is_alsa {
        return devices;
    }
    let mut seen: Vec<(String, u32)> = Vec::new();
    devices
        .into_iter()
        .filter(|device| match alsa_picker_entry(&device.name) {
            AlsaPickerEntry::SystemDefaultAlias => false,
            AlsaPickerEntry::Pcm(card, dev) => {
                let key = (card_dir(&card), dev);
                if seen.contains(&key) {
                    false
                } else {
                    seen.push(key);
                    true
                }
            }
            AlsaPickerEntry::Other => true,
        })
        .collect()
}

#[cfg(test)]
#[path = "picker_tests.rs"]
mod tests;
