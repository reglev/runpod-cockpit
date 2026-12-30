//! Typed, embedded translations. Locale changes never alter profile or theme identity.
mod de;
mod en;
mod es;
mod labels;

use crate::{Design, settings};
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
        Self::from_saved(settings::load(settings::Key::Language).as_deref())
    }

    /// The saved choice, or English while none has been made.
    fn from_saved(code: Option<&str>) -> Self {
        match code.map(str::trim) {
            Some("de") => Self::German,
            Some("es") => Self::Spanish,
            _ => Self::English,
        }
    }

    /// Keep the language for the next start. A failure is reported on stderr.
    pub(crate) fn save(self) {
        let code = match self {
            Self::English => "en",
            Self::German => "de",
            Self::Spanish => "es",
        };
        settings::remember(settings::Key::Language, code);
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_is_used_until_a_language_is_saved() {
        assert_eq!(Language::from_saved(None), Language::English);
        assert_eq!(Language::from_saved(Some("")), Language::English);
        assert_eq!(Language::from_saved(Some("fr")), Language::English);
        assert_eq!(Language::from_saved(Some("en\n")), Language::English);
        assert_eq!(Language::from_saved(Some("de\n")), Language::German);
        assert_eq!(Language::from_saved(Some("es")), Language::Spanish);
    }
}
