//! The Profiles page: a form per profile, with the JSON behind a button for
//! settings and rules the form does not cover.

use super::output::INSERT_OPTIONS;
use super::profile_form as form;
use super::speech_choices::LANGUAGES;
use super::*;
use egui_material_icons::icons;
use serde_json::{Map, Value};

type Profile = Map<String, Value>;

/// Without "Auto", which a profile cannot store, and without the pair that
/// only some OpenAI models accept.
const LANGUAGES_OF_A_PROFILE: &[(&str, &str)] =
    LANGUAGES.split_at(LANGUAGES.len() - 1).0.split_at(1).1;

/// Changes to the list itself, applied after all profiles are drawn.
enum ListEdit {
    Remove(usize),
    MoveUp(usize),
}

impl WhisperDictateApp {
    pub(in crate::ui) fn profiles_tab(&mut self, ui: &mut egui::Ui) {
        let palette = ui_palette(&self.settings.ui_theme);
        ui.heading(tr(ui, "Profiles"));
        let intro = tr(ui, "Use other settings in some programs, for example English in your code editor. The first profile that fits the active window is used, so the order matters.");
        ui.label(egui::RichText::new(intro).color(palette.text_muted));
        ui.add_space(6.0);

        let profiles = form::parse(&self.settings.profiles_json);
        match profiles {
            Some(profiles) if !self.profiles_as_json => {
                self.profile_list(ui, palette, profiles);
                ui.add_space(8.0);
                if ui.button(tr(ui, "Edit as JSON")).clicked() {
                    self.profiles_as_json = true;
                }
            }
            profiles => self.profiles_json_editor(ui, palette, profiles.is_some()),
        }
    }

    fn profile_list(&mut self, ui: &mut egui::Ui, palette: UiPalette, before: Vec<Profile>) {
        let mut profiles = before.clone();
        let mut edit = None;
        for (index, profile) in profiles.iter_mut().enumerate() {
            ui.push_id(("profile", index), |ui| {
                let in_use = self.active_profile.as_deref() == Some(form::name(profile).as_str());
                edit = profile_card(ui, palette, index, profile, in_use).or(edit.take());
            });
            ui.add_space(6.0);
        }
        match edit {
            Some(ListEdit::Remove(index)) => {
                profiles.remove(index);
            }
            Some(ListEdit::MoveUp(index)) => profiles.swap(index - 1, index),
            None => {}
        }
        if ui.button(tr(ui, "Add a profile")).clicked() {
            profiles.push(form::new_profile(""));
        }
        ui.add_space(8.0);
        self.program_picker(ui, palette, &mut profiles);
        if profiles != before {
            self.settings.profiles_json = form::to_json(&profiles);
        }
    }

    /// Add a profile for a program that is open now. Windows only.
    fn program_picker(
        &mut self,
        ui: &mut egui::Ui,
        palette: UiPalette,
        profiles: &mut Vec<Profile>,
    ) {
        if !cfg!(windows) {
            return;
        }
        let idle = self.background_task.is_none();
        let list = egui::Button::new(tr(ui, "Choose from open programs"));
        if ui.add_enabled(idle, list).clicked() {
            self.run_list_windows();
        }
        egui::ScrollArea::vertical()
            .max_height(260.0)
            .id_salt("window_picker_scroll")
            .show(ui, |ui| {
                for (title, process) in &self.window_options {
                    if process.is_empty() {
                        continue;
                    }
                    ui.horizontal(|ui| {
                        if ui.small_button(tr(ui, "Add")).clicked() {
                            profiles.push(form::new_profile(process));
                        }
                        let text = format!("{process} — {}", compact_label(title, 60));
                        ui.label(egui::RichText::new(text).color(palette.text_muted));
                    });
                }
            });
    }

    fn profiles_json_editor(&mut self, ui: &mut egui::Ui, palette: UiPalette, valid: bool) {
        if valid {
            if ui.button(tr(ui, "Back to the form")).clicked() {
                self.profiles_as_json = false;
            }
        } else {
            let notice = tr(
                ui,
                "This is not a valid list of profiles. Correct it to get the form back.",
            );
            ui.colored_label(palette.warn_text, notice);
        }
        let hint = tr(ui, "Each profile has a \"name\", a \"match\" on \"process\" and \"title\" (part of the name is enough), and the \"settings\" to change. All details are in docs/CONFIGURATION.md, under Target profiles.");
        ui.label(egui::RichText::new(hint).color(palette.text_muted));
        ui.add_space(4.0);
        ui.add(
            egui::TextEdit::multiline(&mut self.settings.profiles_json)
                .font(egui::TextStyle::Monospace)
                .desired_rows(14)
                .desired_width(f32::INFINITY),
        );
    }
}

fn profile_card(
    ui: &mut egui::Ui,
    palette: UiPalette,
    index: usize,
    profile: &mut Profile,
    in_use: bool,
) -> Option<ListEdit> {
    let mut edit = None;
    let number = index + 1;
    let heading = if in_use {
        format!("Profile {number} – used for the last dictation")
    } else {
        format!("Profile {number}")
    };
    let heading = tr_text(ui, &heading);
    scope_group(ui, palette, &heading, "profile", |ui| {
        edit = name_row(ui, index, profile);
        match_row(ui, profile, "process", "Program", "Part of the program's name, for example Code or slack. Separate several with commas. Leave it empty for any program.");
        match_row(ui, profile, "title", "Window title", "Part of the window's title. Separate several with commas. Leave it empty for any title.");
        if ["process", "title"]
            .iter()
            .all(|rule| form::match_text(profile, rule).is_some_and(|text| text.is_empty()))
        {
            ui.label("");
            let notice = tr(
                ui,
                "No program or title is given, so this profile is used everywhere.",
            );
            wrapped(ui, egui::RichText::new(notice).color(palette.warn_text));
            ui.end_row();
        }
        setting_row(
            ui,
            profile,
            "lang",
            "Spoken language",
            LANGUAGES_OF_A_PROFILE,
        );
        setting_row(ui, profile, "inject_mode", "Insert text by", INSERT_OPTIONS);
        setting_row(ui, profile, "post_mode", "Rewrite text", POST_MODE_OPTIONS);
        let others = form::other_settings(profile);
        if !others.is_empty() {
            row_label(ui, "Also changes");
            let text = format!("{} (edit as JSON)", others.join(", "));
            wrapped(ui, tr_text(ui, &text));
            ui.end_row();
        }
    });
    edit
}

/// Name, on/off, and the buttons that change the list.
fn name_row(ui: &mut egui::Ui, index: usize, profile: &mut Profile) -> Option<ListEdit> {
    let mut edit = None;
    row_label(ui, "Name");
    ui.horizontal_wrapped(|ui| {
        let mut name = form::name(profile);
        let field = egui::TextEdit::singleline(&mut name).desired_width(200.0);
        if ui.add(field).changed() {
            profile.insert("name".to_owned(), Value::from(name));
        }
        let mut on = form::is_on(profile);
        if ui.checkbox(&mut on, tr(ui, "On")).changed() {
            form::set_on(profile, on);
        }
        let up = egui::Button::new(icons::ICON_ARROW_UPWARD.codepoint);
        if ui
            .add_enabled(index > 0, up)
            .on_hover_text(tr(ui, "Move up, so it is tried before the one above"))
            .clicked()
        {
            edit = Some(ListEdit::MoveUp(index));
        }
        if ui
            .button(icons::ICON_DELETE.codepoint)
            .on_hover_text(tr(ui, "Remove this profile"))
            .clicked()
        {
            edit = Some(ListEdit::Remove(index));
        }
    });
    ui.end_row();
    edit
}

fn match_row(ui: &mut egui::Ui, profile: &mut Profile, rule: &str, label: &str, help: &str) {
    let show_help = label_with_help(ui, label, help);
    if let Some(stored) = form::match_text(profile, rule) {
        // Keep what is typed while the field has focus: "Code, " would lose
        // its comma on the way through the list.
        let id = ui.scope_id().with(rule);
        let typed = ui.data(|data| data.get_temp::<String>(id));
        let mut text = typed
            .filter(|_| ui.memory(|memory| memory.has_focus(id)))
            .unwrap_or(stored);
        let width = text_input_width(ui);
        let field = egui::TextEdit::singleline(&mut text)
            .id(id)
            .desired_width(width);
        if ui.add(field).changed() {
            form::set_match(profile, rule, &text);
        }
        ui.data_mut(|data| data.insert_temp(id, text));
    } else {
        ui.label(tr(ui, "Edited as JSON"));
    }
    ui.end_row();
    grid_help_row(ui, show_help, help);
}

fn setting_row(
    ui: &mut egui::Ui,
    profile: &mut Profile,
    key: &str,
    label: &str,
    choices: &[(&str, &str)],
) {
    let mut options = vec![("", "Use the normal setting")];
    options.extend_from_slice(choices);
    let before = form::setting(profile, key);
    let mut value = before.clone();
    combo_help_labeled(ui, label, &mut value, &options, "");
    if value != before {
        form::set_setting(profile, key, &value);
    }
}

#[cfg(test)]
#[path = "profiles_tests.rs"]
mod tests;
