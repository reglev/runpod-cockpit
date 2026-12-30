//! Store demo events rather than translated text so language changes preserve history.
use crate::{Action, App, Content, Language, Motion, Op};

#[derive(Debug)]
pub(crate) enum LogEntry {
    Initial,
    PreferenceError(String),
    Refreshed,
    Starting,
    Cancelled,
    Repaired,
    Selected(String),
    Completed(Op),
    InvalidSelection,
    Ready,
    AutoRefreshed,
    Renamed(String),
    Resized(u32),
}

impl LogEntry {
    fn render(&self, language: Language) -> String {
        let labels = language.labels();
        match self {
            Self::Initial => format!(
                "{}\n[Pods] qwen-32b · NVIDIA A100 · EU-RO-1\n[vLLM] {}\n[SSH] {}\n[API] {}",
                labels.loaded, labels.model_loaded, labels.tunnel_up, labels.api_up
            ),
            Self::PreferenceError(error) => format!("{}: {error}", labels.save_error),
            Self::Refreshed => labels.refreshed.into(),
            Self::Starting => labels.starting.into(),
            Self::Cancelled => labels.cancelled.into(),
            Self::Repaired => labels.repaired.into(),
            Self::Selected(name) => format!("{}: {name}", labels.profile),
            Self::Completed(op) => format!("{}: {}", labels.completed, labels.operation(*op)),
            Self::InvalidSelection => labels.invalid.into(),
            Self::Ready => labels.ready.into(),
            Self::AutoRefreshed => labels.auto_refreshed.into(),
            Self::Renamed(name) => format!("{}: {name}", labels.renamed),
            Self::Resized(gb) => labels.resized.replace("{size}", &gb.to_string()),
        }
    }
}

impl App {
    pub(super) fn note(&mut self, entry: LogEntry) {
        const MAX_EVENTS: usize = 200;
        if self.entries.len() == MAX_EVENTS {
            self.entries.pop_front();
        }
        self.entries.push_back(entry);
        self.render_log();
    }

    pub(super) fn render_log(&mut self) {
        let lines = self
            .entries
            .iter()
            .map(|entry| format!("[Demo] {}", entry.render(self.language)))
            .collect::<Vec<_>>();
        self.log = Content::with_text(&lines.join("\n"));
        self.log.perform(Action::Move(Motion::DocumentEnd));
    }
}
