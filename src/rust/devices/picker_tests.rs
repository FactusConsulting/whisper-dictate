use super::*;

fn dev(name: &str) -> DeviceInfo {
    DeviceInfo {
        index: 0,
        name: name.to_owned(),
        max_input_channels: 2,
        sample_rates: (48_000, 48_000),
        default: false,
    }
}

fn names(devices: &[DeviceInfo]) -> Vec<&str> {
    devices.iter().map(|d| d.name.as_str()).collect()
}

#[test]
fn alsa_picker_shows_one_entry_per_microphone_and_no_default_aliases() {
    let devices = vec![
        dev("PipeWire Sound Server [pipewire]"),
        dev("ALSA default input (currently PipeWire Media Server) [default]"),
        dev("sof-hda-dsp [sysdefault:CARD=sofhdadsp]"),
        dev("sof-hda-dsp: HDA Analog [hw:CARD=0,DEV=0]"),
        dev("sof-hda-dsp: HDA Analog [plughw:CARD=0,DEV=0]"),
        dev("sof-hda-dsp: DMIC [hw:CARD=0,DEV=6]"),
        dev("sof-hda-dsp: DMIC [dsnoop:CARD=0,DEV=6]"),
        dev("USB Mic"),
    ];
    let shown = hide_redundant_alsa_entries(devices, true, str::to_owned);
    assert_eq!(
        names(&shown),
        vec![
            "sof-hda-dsp: HDA Analog [hw:CARD=0,DEV=0]",
            "sof-hda-dsp: DMIC [hw:CARD=0,DEV=6]",
            "USB Mic",
        ]
    );
}

#[test]
fn non_alsa_picker_list_is_unchanged() {
    let devices = vec![
        dev("default"),
        dev("Mic [hw:CARD=0,DEV=0]"),
        dev("Mic [hw:CARD=0,DEV=0] 2"),
    ];
    let shown = hide_redundant_alsa_entries(devices.clone(), false, str::to_owned);
    assert_eq!(names(&shown), names(&devices));
}

#[test]
fn alsa_card_id_and_card_index_count_as_one_microphone() {
    // Ubuntu's libasound lists each PCM under the card id and the card
    // index; the kernel links /proc/asound/sofhdadsp to card0.
    let card_dir = |card: &str| match card {
        "sofhdadsp" => "card0".to_owned(),
        other => other.to_owned(),
    };
    let devices = vec![
        dev("sof-hda-dsp: HDA Analog [hw:CARD=sofhdadsp,DEV=0]"),
        dev("sof-hda-dsp: DMIC [hw:CARD=sofhdadsp,DEV=6]"),
        dev("sof-hda-dsp: HDA Analog [hw:CARD=0,DEV=0]"),
        dev("sof-hda-dsp: DMIC [plughw:CARD=0,DEV=6]"),
    ];
    let shown = hide_redundant_alsa_entries(devices, true, card_dir);
    assert_eq!(
        names(&shown),
        vec![
            "sof-hda-dsp: HDA Analog [hw:CARD=sofhdadsp,DEV=0]",
            "sof-hda-dsp: DMIC [hw:CARD=sofhdadsp,DEV=6]",
        ]
    );
}
