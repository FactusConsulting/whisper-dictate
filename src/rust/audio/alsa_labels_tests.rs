use super::*;

#[test]
fn label_names_the_pcm_when_the_card_description_has_no_device_part() {
    assert_eq!(
        alsa_label("sof-hda-dsp, ", "hw:CARD=sofhdadsp,DEV=6", Some("DMIC")),
        "sof-hda-dsp: DMIC [hw:CARD=sofhdadsp,DEV=6]"
    );
    assert_eq!(
        alsa_label(
            "sof-hda-dsp, ",
            "hw:CARD=sofhdadsp,DEV=0",
            Some("HDA Analog")
        ),
        "sof-hda-dsp: HDA Analog [hw:CARD=sofhdadsp,DEV=0]"
    );
}

#[test]
fn label_drops_the_dangling_comma_when_the_pcm_name_is_unknown() {
    assert_eq!(
        alsa_label("sof-hda-dsp, ", "hw:CARD=sofhdadsp,DEV=6", None),
        "sof-hda-dsp [hw:CARD=sofhdadsp,DEV=6]"
    );
    assert_eq!(
        alsa_label("sof-hda-dsp, ", "hw:CARD=sofhdadsp,DEV=6", Some("  ")),
        "sof-hda-dsp [hw:CARD=sofhdadsp,DEV=6]"
    );
}

#[test]
fn label_keeps_a_card_description_that_already_names_the_device() {
    assert_eq!(
        alsa_label(
            "Yeti Stereo Microphone, USB Audio",
            "hw:CARD=Microphone,DEV=0",
            Some("USB Audio")
        ),
        "Yeti Stereo Microphone, USB Audio [hw:CARD=Microphone,DEV=0]"
    );
}

#[test]
fn label_marks_the_default_pcm_as_an_input() {
    assert_eq!(
        alsa_label(
            "Default ALSA Output (currently PipeWire Media Server)",
            "default",
            None
        ),
        "ALSA default input (currently PipeWire Media Server) [default]"
    );
}

#[test]
fn label_keeps_other_descriptions_and_ids() {
    assert_eq!(
        alsa_label("PipeWire Sound Server", "pipewire", None),
        "PipeWire Sound Server [pipewire]"
    );
    assert_eq!(alsa_label("hw:0,6", "hw:0,6", None), "hw:0,6");
}

#[test]
fn card_and_device_parses_named_and_numeric_ids() {
    assert_eq!(
        card_and_device("hw:CARD=sofhdadsp,DEV=6"),
        Some(("sofhdadsp".to_owned(), 6))
    );
    assert_eq!(
        card_and_device("dsnoop:CARD=sofhdadsp,DEV=0"),
        Some(("sofhdadsp".to_owned(), 0))
    );
    assert_eq!(card_and_device("hw:0,6"), Some(("card0".to_owned(), 6)));
    assert_eq!(card_and_device("sysdefault:CARD=sofhdadsp"), None);
    assert_eq!(card_and_device("default"), None);
    assert_eq!(card_and_device("pipewire"), None);
}

#[test]
fn pcm_info_name_reads_the_name_line() {
    let info = "card: 0\ndevice: 6\nsubdevice: 0\nstream: CAPTURE\nid: DMIC (*)\nname: DMIC\nsubname: subdevice #0\n";
    assert_eq!(parse_pcm_info_name(info).as_deref(), Some("DMIC"));
    assert_eq!(parse_pcm_info_name("name: \n"), None);
    assert_eq!(parse_pcm_info_name("card: 0\n"), None);
}

#[test]
fn pcm_info_name_falls_back_to_the_id_when_the_name_is_empty() {
    // SOF (sof-hda-dsp) leaves name: empty and marks ids with "(*)".
    let info = "card: 0\ndevice: 6\nstream: CAPTURE\nid: DMIC (*)\nname: \nsubname: subdevice #0\n";
    assert_eq!(parse_pcm_info_name(info).as_deref(), Some("DMIC"));
    assert_eq!(parse_pcm_info_name("id: (*)\nname:\n"), None);
}

#[test]
fn trailing_backend_id_reads_the_bracketed_suffix() {
    assert_eq!(
        trailing_backend_id("sof-hda-dsp,  [hw:CARD=sofhdadsp,DEV=6]"),
        Some("hw:CARD=sofhdadsp,DEV=6")
    );
    assert_eq!(
        trailing_backend_id("sof-hda-dsp: DMIC [hw:CARD=sofhdadsp,DEV=6]"),
        Some("hw:CARD=sofhdadsp,DEV=6")
    );
    assert_eq!(
        trailing_backend_id("ALSA default input [default]"),
        Some("default")
    );
    assert_eq!(trailing_backend_id("USB Mic"), None);
    assert_eq!(trailing_backend_id("Headset [Realtek]"), None);
    assert_eq!(trailing_backend_id("Mic [2]"), None);
    assert_eq!(trailing_backend_id("Mic [hw:]"), None);
    assert_eq!(trailing_backend_id("[x]"), None);
    assert_eq!(trailing_backend_id("Mic []"), None);
}

#[test]
fn picker_entry_marks_system_default_routes() {
    for label in [
        "ALSA default input (currently PipeWire Media Server) [default]",
        "PipeWire Sound Server [pipewire]",
        "PulseAudio Sound Server [pulse]",
        "sof-hda-dsp [sysdefault:CARD=sofhdadsp]",
        "default",
    ] {
        assert_eq!(
            alsa_picker_entry(label),
            AlsaPickerEntry::SystemDefaultAlias,
            "{label}"
        );
    }
}

#[test]
fn picker_entry_keys_hardware_pcms_by_card_and_device() {
    let dmic = AlsaPickerEntry::Pcm("card0".to_owned(), 6);
    assert_eq!(
        alsa_picker_entry("sof-hda-dsp: DMIC [hw:CARD=0,DEV=6]"),
        dmic
    );
    assert_eq!(
        alsa_picker_entry("sof-hda-dsp: DMIC [plughw:CARD=0,DEV=6]"),
        dmic
    );
    assert_eq!(
        alsa_picker_entry("sof-hda-dsp: DMIC [dsnoop:CARD=0,DEV=6]"),
        dmic
    );
    assert_eq!(alsa_picker_entry("hw:0,6"), dmic);
}

#[test]
fn picker_entry_leaves_other_labels_alone() {
    assert_eq!(alsa_picker_entry("USB Mic"), AlsaPickerEntry::Other);
    assert_eq!(
        alsa_picker_entry("Headset [Realtek]"),
        AlsaPickerEntry::Other
    );
    assert_eq!(alsa_picker_entry("Default Mic"), AlsaPickerEntry::Other);
}

#[cfg(target_os = "linux")]
#[test]
fn canonical_card_dir_keeps_a_card_without_a_proc_link() {
    assert_eq!(canonical_card_dir("no-such-card-xyz"), "no-such-card-xyz");
}
