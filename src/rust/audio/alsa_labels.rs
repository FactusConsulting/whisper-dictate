//! Readable microphone labels for ALSA devices.
//!
//! ALSA describes every device on a card with the same card description
//! (for example `"sof-hda-dsp, "` with an empty device part), and labels
//! the `default` PCM as an "Output" even when it is used for capture. This
//! module builds a picker label that names the actual PCM (for example
//! `"sof-hda-dsp: DMIC [hw:CARD=sofhdadsp,DEV=6]"`). Every label ends with
//! the ALSA backend id in brackets, so saved selectors can be resolved by
//! that id even when the readable part changes (see [`trailing_backend_id`]).

/// Build the published label for an ALSA device.
///
/// * `display` is ALSA's description as cpal reports it.
/// * `backend_id` is the ALSA PCM id (`"hw:CARD=x,DEV=6"`, `"default"`).
/// * `pcm_name` is the kernel's name for the PCM (`"DMIC"`), if known.
pub(crate) fn alsa_label(display: &str, backend_id: &str, pcm_name: Option<&str>) -> String {
    if display == backend_id {
        return display.to_owned();
    }
    if backend_id == "default" {
        if let Some(rest) = display.strip_prefix("Default ALSA Output") {
            return format!("ALSA default input{rest} [{backend_id}]");
        }
    }
    let readable = match display.trim_end().strip_suffix(',') {
        // The card description has an empty device part: name the PCM.
        Some(card) => match pcm_name.map(str::trim).filter(|n| !n.is_empty()) {
            Some(pcm) => format!("{}: {pcm}", card.trim_end()),
            None => card.trim_end().to_owned(),
        },
        None => display.trim().to_owned(),
    };
    format!("{readable} [{backend_id}]")
}

/// Card and device number from an ALSA hardware PCM id, for example
/// `"hw:CARD=sofhdadsp,DEV=6"` gives `("sofhdadsp", 6)` and `"hw:0,6"`
/// gives `("card0", 6)`. The card part is the directory name under
/// `/proc/asound`. Returns `None` for ids without a card and device.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn card_and_device(backend_id: &str) -> Option<(String, u32)> {
    let (_, args) = backend_id.split_once(':')?;
    let mut card = None;
    let mut dev = None;
    for (pos, part) in args.split(',').enumerate() {
        match part.split_once('=') {
            Some(("CARD", value)) => card = Some(value.to_owned()),
            Some(("DEV", value)) => dev = value.parse().ok(),
            Some(_) => {}
            None if pos == 0 => card = Some(part.to_owned()),
            None if pos == 1 => dev = part.parse().ok(),
            None => {}
        }
    }
    let card = card.filter(|c| !c.is_empty())?;
    let card = if card.bytes().all(|b| b.is_ascii_digit()) {
        format!("card{card}")
    } else {
        card
    };
    Some((card, dev?))
}

/// The PCM label from a `/proc/asound/<card>/pcm<N>c/info` file: the
/// `name:` value, else the `id:` value. SOF drivers leave `name:` empty
/// and mark ids with a trailing `(*)` (`"DMIC (*)"`), which is dropped.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn parse_pcm_info_name(info: &str) -> Option<String> {
    let field = |key: &str| {
        info.lines()
            .find_map(|line| line.strip_prefix(key))
            .map(|value| value.trim().trim_end_matches("(*)").trim_end().to_owned())
            .filter(|value| !value.is_empty())
    };
    field("name:").or_else(|| field("id:"))
}

/// The trailing `[backend-id]` of a published ALSA label, if present.
/// Only ids shaped like ALSA PCM ids count (see [`is_alsa_pcm_id`]), so a
/// device name that merely ends in brackets (`"Headset [Realtek]"`) is
/// not treated as an id.
pub(crate) fn trailing_backend_id(label: &str) -> Option<&str> {
    let inner = label.trim_end().strip_suffix(']')?;
    let start = inner.rfind(" [")?;
    let id = &inner[start + 2..];
    is_alsa_pcm_id(id).then_some(id)
}

/// Whether `id` has the shape of an ALSA PCM id: a well-known plugin name
/// (`default`, `pipewire`, `pulse`, `sysdefault`, `null`) or
/// `<plugin>:<args>` such as `hw:CARD=x,DEV=0`.
pub(crate) fn is_alsa_pcm_id(id: &str) -> bool {
    const BARE: [&str; 5] = ["default", "pipewire", "pulse", "sysdefault", "null"];
    const PREFIXES: [&str; 6] = [
        "hw:",
        "plughw:",
        "dsnoop:",
        "sysdefault:",
        "front:",
        "default:",
    ];
    BARE.contains(&id)
        || PREFIXES
            .iter()
            .any(|p| id.len() > p.len() && id.starts_with(p))
}

/// How the microphone picker treats a published ALSA label.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum AlsaPickerEntry {
    /// A route to the system default input (`default`, `sysdefault`,
    /// `pipewire`, `pulse`). The picker's "(System default)" entry
    /// already covers it.
    SystemDefaultAlias,
    /// A hardware PCM, keyed by card and device. `hw:`, `plughw:` and
    /// `dsnoop:` ids for the same key open the same microphone.
    Pcm(String, u32),
    /// Any other label.
    Other,
}

/// Classify a published ALSA label for the picker.
pub(crate) fn alsa_picker_entry(label: &str) -> AlsaPickerEntry {
    let id = trailing_backend_id(label).unwrap_or(label.trim());
    let plugin = id.split_once(':').map_or(id, |(plugin, _)| plugin);
    if matches!(plugin, "default" | "sysdefault" | "pipewire" | "pulse") {
        return AlsaPickerEntry::SystemDefaultAlias;
    }
    match card_and_device(id) {
        Some((card, dev)) if is_alsa_pcm_id(id) => AlsaPickerEntry::Pcm(card, dev),
        _ => AlsaPickerEntry::Other,
    }
}

/// The `/proc/asound` directory of an ALSA card: `card0` for both
/// `"card0"` and the card id `"sofhdadsp"`, which the kernel links to
/// `card0`. Returns `card` unchanged when it is not a link.
#[cfg(target_os = "linux")]
pub(crate) fn canonical_card_dir(card: &str) -> String {
    std::fs::read_link(format!("/proc/asound/{card}"))
        .ok()
        .and_then(|target| target.file_name()?.to_str().map(str::to_owned))
        .unwrap_or_else(|| card.to_owned())
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn canonical_card_dir(card: &str) -> String {
    card.to_owned()
}

/// Read the kernel's name for an ALSA capture PCM. Returns `None` when the
/// id has no card and device, or the proc file is missing.
#[cfg(target_os = "linux")]
pub(crate) fn capture_pcm_name(backend_id: &str) -> Option<String> {
    let (card, dev) = card_and_device(backend_id)?;
    let path = format!("/proc/asound/{card}/pcm{dev}c/info");
    parse_pcm_info_name(&std::fs::read_to_string(path).ok()?)
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn capture_pcm_name(_: &str) -> Option<String> {
    None
}

#[cfg(test)]
#[path = "alsa_labels_tests.rs"]
mod tests;
