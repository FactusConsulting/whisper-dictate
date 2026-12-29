//! ComboBox helper rows for the settings grid. Extracted from `widgets.rs` so
//! that file stays under the 500-line module size limit while keeping all
//! combo-specific rendering in one cohesive place.

use super::*;

/// Width policy for a settings combo. WIDE combos stretch to fill the row (good
/// for long descriptive option labels like model pickers / compute type); SHORT
/// combos use a fixed narrow width so a three-token dropdown
/// (auto/type/paste, Off/Basic/Verbose) doesn't sprawl across the whole grid.
#[derive(Clone, Copy)]
pub(in crate::ui) enum ComboWidth {
    Wide,
    Short,
}

impl ComboWidth {
    fn px(self, ui: &egui::Ui) -> f32 {
        match self {
            ComboWidth::Wide => settings_control_width(ui),
            ComboWidth::Short => settings_short_control_width(ui),
        }
    }
}

/// Narrow combo over a flat `&[&str]` option list, for short-enum values such as
/// Inject mode (auto/type/paste) or Format commands (off/en/da/both). Use this
/// ONLY when every option is a short token. Flat `&[&str]` lists with LONG
/// values (e.g. the `OPENAI_POST_MODELS` model picker) must keep a wide combo
/// — they render via `combo_enabled` (which sets the wide width), not this
/// helper. Long descriptive labels use the `*_labeled` helpers.
/// Note: egui's `.width()` is a minimum, so a short combo still auto-grows to fit
/// an occasional longer value — but pick the width that matches the common case.
pub(in crate::ui) fn combo_help_short(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut String,
    options: &[&str],
    help: &str,
) {
    let show_help = label_with_help(ui, label, help);
    egui::ComboBox::from_id_salt(label)
        .width(ComboWidth::Short.px(ui))
        .selected_text(if value.is_empty() {
            tr(ui, "(empty)")
        } else {
            value.as_str()
        })
        .show_ui(ui, |ui| {
            for option in options {
                ui.selectable_value(
                    value,
                    (*option).to_owned(),
                    if option.is_empty() {
                        tr(ui, "(empty)")
                    } else {
                        option
                    },
                );
            }
        });
    ui.end_row();
    grid_help_row(ui, show_help, help);
}

pub(in crate::ui) fn combo_help_labeled(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut String,
    options: &[(&str, &str)],
    help: &str,
) {
    combo_help_labeled_w(ui, label, value, options, help, ComboWidth::Wide);
}

pub(in crate::ui) fn combo_help_labeled_short_selection(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut String,
    options: &[(&str, &str)],
    help: &str,
) -> Option<String> {
    let show_help = label_with_help(ui, label, help);
    let mut selected = None;
    egui::ComboBox::from_id_salt(label)
        .width(ComboWidth::Short.px(ui))
        .selected_text(option_text(ui, value, options))
        .show_ui(ui, |ui| {
            for (option, display) in options {
                if ui
                    .selectable_value(value, (*option).to_owned(), tr(ui, display))
                    .clicked()
                {
                    selected = Some((*option).to_owned());
                }
            }
        });
    ui.end_row();
    grid_help_row(ui, show_help, help);
    selected
}

fn combo_help_labeled_w(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut String,
    options: &[(&str, &str)],
    help: &str,
    width: ComboWidth,
) {
    let show_help = label_with_help(ui, label, help);
    egui::ComboBox::from_id_salt(label)
        .width(width.px(ui))
        .selected_text(option_text(ui, value, options))
        .show_ui(ui, |ui| {
            for (option, display) in options {
                ui.selectable_value(value, (*option).to_owned(), tr(ui, display));
            }
        });
    ui.end_row();
    grid_help_row(ui, show_help, help);
}

pub(in crate::ui) fn combo_enabled(
    ui: &mut egui::Ui,
    enabled: bool,
    label: &str,
    value: &mut String,
    options: &[&str],
    help: &str,
) {
    combo_enabled_w(ui, enabled, label, value, options, help, ComboWidth::Wide);
}

#[allow(clippy::too_many_arguments)] // a labelled, enabled, width-policy form row needs them
fn combo_enabled_w(
    ui: &mut egui::Ui,
    enabled: bool,
    label: &str,
    value: &mut String,
    options: &[&str],
    help: &str,
    width: ComboWidth,
) {
    let show_help = label_with_help_enabled(ui, enabled, label, help);
    ui.add_enabled_ui(enabled, |ui| {
        egui::ComboBox::from_id_salt(label)
            .width(width.px(ui))
            .selected_text(if value.is_empty() {
                tr(ui, "(empty)")
            } else {
                value.as_str()
            })
            .show_ui(ui, |ui| {
                for option in options {
                    ui.selectable_value(
                        value,
                        (*option).to_owned(),
                        if option.is_empty() {
                            tr(ui, "(empty)")
                        } else {
                            option
                        },
                    );
                }
            });
    });
    ui.end_row();
    grid_help_row(ui, show_help, help);
}

pub(in crate::ui) fn combo_enabled_labeled(
    ui: &mut egui::Ui,
    enabled: bool,
    label: &str,
    value: &mut String,
    options: &[(&str, &str)],
    help: &str,
) {
    combo_enabled_labeled_w(ui, enabled, label, value, options, help, ComboWidth::Wide);
}

/// Wide labelled combo that reports an explicit click, including re-selecting
/// the value that was already active. This is useful when the choice also
/// applies related settings that may have been edited independently.
pub(in crate::ui) fn combo_enabled_labeled_selection(
    ui: &mut egui::Ui,
    enabled: bool,
    label: &str,
    value: &mut String,
    options: &[(&str, &str)],
    help: &str,
) -> Option<String> {
    let show_help = label_with_help_enabled(ui, enabled, label, help);
    let mut selected = None;
    ui.add_enabled_ui(enabled, |ui| {
        egui::ComboBox::from_id_salt(label)
            .width(ComboWidth::Wide.px(ui))
            .selected_text(option_text(ui, value, options))
            .show_ui(ui, |ui| {
                for (option, display) in options {
                    if ui
                        .selectable_value(value, (*option).to_owned(), tr(ui, display))
                        .clicked()
                    {
                        selected = Some((*option).to_owned());
                    }
                }
            });
    });
    ui.end_row();
    grid_help_row(ui, show_help, help);
    selected
}

/// Narrow variant of [`combo_enabled_labeled`] for short display labels.
pub(in crate::ui) fn combo_enabled_labeled_short(
    ui: &mut egui::Ui,
    enabled: bool,
    label: &str,
    value: &mut String,
    options: &[(&str, &str)],
    help: &str,
) {
    combo_enabled_labeled_w(ui, enabled, label, value, options, help, ComboWidth::Short);
}

#[allow(clippy::too_many_arguments)] // a labelled, enabled, width-policy form row needs them
fn combo_enabled_labeled_w(
    ui: &mut egui::Ui,
    enabled: bool,
    label: &str,
    value: &mut String,
    options: &[(&str, &str)],
    help: &str,
    width: ComboWidth,
) {
    let show_help = label_with_help_enabled(ui, enabled, label, help);
    ui.add_enabled_ui(enabled, |ui| {
        egui::ComboBox::from_id_salt(label)
            .width(width.px(ui))
            .selected_text(option_text(ui, value, options))
            .show_ui(ui, |ui| {
                for (option, display) in options {
                    ui.selectable_value(value, (*option).to_owned(), tr(ui, display));
                }
            });
    });
    ui.end_row();
    grid_help_row(ui, show_help, help);
}

/// Model picker with accuracy/speed annotations and VRAM-aware grey-out.
///
/// `hint(value) -> (note, required_mib)`. Choices need a detected GPU whose
/// total VRAM meets this estimate; runtime checks available VRAM again.
#[allow(clippy::too_many_arguments)] // a labelled, VRAM-gated form row genuinely needs them
pub(in crate::ui) fn combo_model_vram(
    ui: &mut egui::Ui,
    enabled: bool,
    label: &str,
    value: &mut String,
    env_fallback: Option<&str>,
    models: &[&str],
    hint: fn(&str) -> (&'static str, u32),
    availability: impl Fn(&str) -> crate::ui::whisper_models_state::ModelAvailability,
    gpu_total_mb: Option<u32>,
    help: &str,
) {
    let show_help = label_with_help_enabled(ui, enabled, label, help);
    let current = env_fallback.unwrap_or(value).trim();
    let (cur_note, _) = hint(current);
    let current_availability = availability(current);
    let current_label = whisper_model_display_name(current);
    let selected_text = if current.is_empty() {
        tr(ui, "(empty)").to_owned()
    } else if cur_note.is_empty() {
        format!(
            "{current_label} — {}",
            tr(ui, model_download_status(current_availability))
        )
    } else {
        format!(
            "{current_label} — {} — {}",
            tr(ui, cur_note),
            tr(ui, model_download_status(current_availability))
        )
    };
    ui.add_enabled_ui(enabled, |ui| {
        egui::ComboBox::from_id_salt(label)
            .selected_text(selected_text)
            .truncate()
            .width(settings_control_width(ui))
            .show_ui(ui, |ui| {
                for model in models {
                    let (note, required_mib) = hint(model);
                    let availability = availability(model);
                    let fits = gpu_total_mb.is_some_and(|total| required_mib <= total);
                    let model_label = whisper_model_display_name(model);
                    let display = if note.is_empty() {
                        format!("{model_label} — {}", tr(ui, model_download_status(availability)))
                    } else {
                        format!(
                            "{model_label} — {} (~{required_mib} MiB) — {}",
                            tr(ui, note),
                            tr(ui, model_download_status(availability))
                        )
                    };
                    let selected = env_fallback.unwrap_or(value).trim() == *model;
                    // egui 0.34: `SelectableLabel::new(sel, text)` is replaced by
                    // `Button::selectable(sel, text)` (same selectable-row look).
                    let response =
                        ui.add_enabled(fits, egui::Button::selectable(selected, display));
                    let response = match gpu_total_mb {
                        Some(total) if !fits => response.on_disabled_hover_text(tr_text(
                            ui,
                            &format!(
                                "Needs about {required_mib} MiB VRAM; this GPU has {total} MiB total."
                            ),
                        )),
                        _ => response,
                    };
                    if response.clicked() {
                        *value = (*model).to_owned();
                    }
                }
            });
    });
    ui.end_row();
    grid_help_row(ui, show_help, help);
}

/// The translated label of the selected choice. A value outside `options` is
/// the user's own and stays as it is.
fn option_text(ui: &egui::Ui, value: &str, options: &[(&str, &str)]) -> String {
    // Lets the translation test see the choices of closed dropdowns.
    #[cfg(test)]
    options.iter().for_each(|(_, label)| {
        tr(ui, label);
    });
    let label = selected_option_label(value, options);
    if value.is_empty() || labeled_options_contain(options, value) {
        tr(ui, &label).to_owned()
    } else {
        label
    }
}

pub(in crate::ui) fn model_download_status(
    availability: crate::ui::whisper_models_state::ModelAvailability,
) -> &'static str {
    match availability {
        crate::ui::whisper_models_state::ModelAvailability::Available => "downloaded",
        crate::ui::whisper_models_state::ModelAvailability::Checking => "checking download",
        crate::ui::whisper_models_state::ModelAvailability::Missing => "not downloaded",
    }
}

pub(in crate::ui) fn model_download_warning(
    model: &str,
    availability: crate::ui::whisper_models_state::ModelAvailability,
    visible_in_picker: bool,
    local_only: bool,
) -> Option<String> {
    match availability {
        crate::ui::whisper_models_state::ModelAvailability::Available => return None,
        crate::ui::whisper_models_state::ModelAvailability::Checking => {
            return Some(format!(
                "{model} is still being verified. Wait for verification before recording."
            ));
        }
        crate::ui::whisper_models_state::ModelAvailability::Missing => {}
    }
    if local_only {
        return Some(if visible_in_picker {
            format!(
                "{model} is not downloaded. Install it manually or disable local-only mode before recording."
            )
        } else {
            format!(
                "{model} is not downloaded. Choose a listed model, install it manually, or disable local-only mode before recording."
            )
        });
    }
    if visible_in_picker {
        Some(format!(
            "{model} is not downloaded. Download it below before recording."
        ))
    } else {
        Some(format!(
            "{model} is not downloaded. Choose a listed model or run `wd models download {model}`."
        ))
    }
}

/// A labelled combo over a dynamically built `(value, display)` list (owned
/// strings), as opposed to the `&'static` tables `combo_help_labeled` takes.
/// Used by the Microphone picker whose options come from the worker at runtime.
pub(in crate::ui) fn combo_help_dynamic_selection(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut String,
    options: &[(String, String)],
    help: &str,
) -> Option<String> {
    let show_help = label_with_help(ui, label, help);
    let mut selected = None;
    egui::ComboBox::from_id_salt(label)
        .width(settings_control_width(ui))
        .selected_text(tr_known(ui, &dynamic_selected_label(value, options)))
        .show_ui(ui, |ui| {
            for (option, display) in options {
                if ui
                    .selectable_value(value, option.clone(), tr_known(ui, display))
                    .clicked()
                {
                    selected = Some(option.clone());
                }
            }
        });
    ui.end_row();
    grid_help_row(ui, show_help, help);
    selected
}
