//! Typed, embedded translations. Locale changes never alter profile or theme identity.
mod de;
mod en;
mod es;
mod labels;

use crate::{Design, Op, Pod, settings};
pub(crate) use labels::Labels;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Language {
    English,
    German,
    Spanish,
}

impl Language {
    pub(crate) const ALL: [Self; 3] = [Self::English, Self::German, Self::Spanish];

    pub(crate) fn load() -> Self {
        match settings::load(settings::Key::Language)
            .as_deref()
            .map(str::trim)
        {
            Some("en") => Self::English,
            Some("es") => Self::Spanish,
            _ => Self::German,
        }
    }

    pub(crate) fn save(self) -> std::io::Result<()> {
        let code = match self {
            Self::English => "en",
            Self::German => "de",
            Self::Spanish => "es",
        };
        settings::write(settings::Key::Language, code)
    }

    pub(crate) fn labels(self) -> &'static Labels {
        match self {
            Self::English => &en::LABELS,
            Self::German => &de::LABELS,
            Self::Spanish => &es::LABELS,
        }
    }
}

impl fmt::Display for Language {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::English => "English",
            Self::German => "Deutsch",
            Self::Spanish => "Español",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Choice<T> {
    pub value: T,
    label: &'static str,
}

impl<T> fmt::Display for Choice<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label)
    }
}

impl Labels {
    pub(crate) fn api_error(&self, error: runpod_cockpit::runpod::Error) -> &'static str {
        use runpod_cockpit::runpod::Error;
        match error {
            Error::Conflict => self.conflict,
            Error::Rejected => self.rejected,
            Error::UnknownOutcome => self.uncertain,
            Error::Authentication => self.auth_error,
            Error::Forbidden => self.forbidden,
            Error::RateLimited => self.limited,
            Error::Network => self.unreachable,
            Error::InvalidResponse => self.invalid_response,
        }
    }

    pub(crate) fn theme_choice(&self, value: Design) -> Choice<Design> {
        let label = match value {
            Design::Aurora => "Aurora",
            Design::Darkmode => self.dark,
            Design::Paper => self.paper,
        };
        Choice { value, label }
    }

    pub(crate) fn group_choice(&self, value: &'static str) -> Choice<&'static str> {
        let label = match value {
            "LLM" => self.llm,
            "ComfyUI" => self.comfy,
            _ => value,
        };
        Choice { value, label }
    }

    pub(crate) fn pod_state(&self, pod: Pod) -> &'static str {
        match pod {
            Pod::Running => self.running,
            Pod::Stopped => self.stopped,
            Pod::Missing => self.removed,
            Pod::Offline => self.tunnel_missing,
        }
    }

    pub(crate) fn operation(&self, op: Op) -> &'static str {
        match op {
            Op::Start => self.start,
            Op::Stop => self.stop,
            Op::Restart => self.restart,
            Op::Delete | Op::DeleteVolumes => self.delete,
            Op::Switch => self.switch,
        }
    }
}
