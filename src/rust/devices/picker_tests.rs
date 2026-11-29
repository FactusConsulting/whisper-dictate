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
    let shown = hide_redundant_alsa_entries(devices, true);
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
    let shown = hide_redundant_alsa_entries(devices.clone(), false);
    assert_eq!(names(&shown), names(&devices));
}
