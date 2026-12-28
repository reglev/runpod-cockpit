//! Typed, embedded translations. Locale changes never alter profile or theme identity.
mod de;
mod en;
mod es;
mod labels;

use crate::{Design, settings};
pub(crate) use labels::Labels;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    English,
    German,
    Spanish,
}

impl Language {
    pub const ALL: [Self; 3] = [Self::English, Self::German, Self::Spanish];

    pub fn load() -> Self {
        match settings::read("language").trim() {
            "en" => Self::English,
            "es" => Self::Spanish,
            _ => Self::German,
        }
    }

    pub fn save(self) -> std::io::Result<()> {
        let code = match self {
            Self::English => "en",
            Self::German => "de",
            Self::Spanish => "es",
        };
        settings::write("language", code)
    }

    pub fn labels(self) -> &'static Labels {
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

#[derive(Clone, Copy, PartialEq)]
pub struct Choice<T> {
    pub value: T,
    label: &'static str,
}

impl<T> fmt::Display for Choice<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label)
    }
}

impl Labels {
    pub fn api_error(&self, error: runpod_cockpit::runpod::Error) -> &'static str {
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

    pub fn theme_choice(&self, value: Design) -> Choice<Design> {
        let label = match value {
            Design::Aurora => "Aurora",
            Design::Darkmode => self.dark,
            Design::Paper => self.paper,
        };
        Choice { value, label }
    }
}
