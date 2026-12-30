//! "Used this month" on the Speech page.

use super::*;

const OPENAI_USAGE_URL: &str = "https://platform.openai.com/usage";

/// Engine ids from [`crate::usage`], in the order they are shown.
const ENGINES: &[(&str, &str)] = &[
    ("openai-live", "{minutes} min with OpenAI – Live"),
    ("openai", "{minutes} min with OpenAI"),
    ("groq", "{minutes} min with Groq"),
    ("custom", "{minutes} min with your own server"),
    ("local", "{minutes} min on this computer"),
];

/// One text per engine that was used, such as "42 min with Groq".
fn usage_parts(month: &crate::usage::Month) -> Vec<String> {
    ENGINES
        .iter()
        .filter_map(|(engine, text)| {
            let seconds = *month.get(*engine)?;
            let minutes = if seconds < 60.0 {
                "<1".to_owned()
            } else {
                format!("{:.0}", seconds / 60.0)
            };
            Some(text.replace("{minutes}", &minutes))
        })
        .collect()
}

impl WhisperDictateApp {
    /// Nothing is shown before the first dictation of the month.
    pub(super) fn usage_row(&self, ui: &mut egui::Ui) {
        const HELP: &str = "How long your recordings were this month (UTC), per speech engine. Cancelled recordings count only for OpenAI – Live, because it receives them while you speak. Files, benchmarks and tests are not counted. The exact bill is with the provider.";
        let parts = usage_parts(&self.usage);
        if parts.is_empty() {
            return;
        }
        let show_help = label_with_help(ui, "Used this month", HELP);
        ui.vertical(|ui| {
            for part in parts {
                ui.label(tr_text(ui, &part));
            }
            if self.usage.keys().any(|engine| engine.starts_with("openai")) {
                ui.hyperlink_to(tr(ui, "See the exact usage at OpenAI"), OPENAI_USAGE_URL);
            }
        });
        ui.end_row();
        grid_help_row(ui, show_help, HELP);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engines_are_listed_with_whole_minutes() {
        let month = [
            ("local", 18_600.0),
            ("openai-live", 20.0),
            ("unknown", 60.0),
        ]
        .map(|(engine, seconds)| (engine.to_owned(), seconds))
        .into();
        assert_eq!(
            usage_parts(&month),
            ["<1 min with OpenAI – Live", "310 min on this computer"]
        );
        assert!(usage_parts(&crate::usage::Month::new()).is_empty());
    }
}
