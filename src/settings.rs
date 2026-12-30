//! Small independent preferences, one file per key, compatible with the
//! original theme file.
use std::{
    fs, io,
    path::{Path, PathBuf},
};

/// Every preference the cockpit persists. The file names are part of the
/// on-disk format and must not change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Key {
    Theme,
    Language,
    Connection,
    Profiles,
    Plugins,
}

impl Key {
    const fn file(self) -> &'static str {
        match self {
            Self::Theme => "theme",
            Self::Language => "language",
            Self::Connection => "connection",
            Self::Profiles => "profiles.json",
            Self::Plugins => "plugins.json",
        }
    }
}

fn directory() -> io::Result<PathBuf> {
    dirs::config_dir()
        .map(|dir| dir.join("runpod-cockpit"))
        .ok_or_else(|| io::Error::other("No configuration directory available"))
}

fn read_from(dir: &Path, key: Key) -> io::Result<Option<String>> {
    match fs::read_to_string(dir.join(key.file())) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn report(action: &str, key: Key, error: &io::Error) {
    eprintln!(
        "runpod-cockpit: cannot {action} preference `{}`: {error}",
        key.file()
    );
}

/// Read a preference. `Ok(None)` means it has never been saved; an error
/// means it exists but could not be read, so it must not be overwritten
/// with a default.
pub(crate) fn read(key: Key) -> io::Result<Option<String>> {
    read_from(&directory()?, key)
}

/// Read a preference whose absence and unreadability both select the
/// default. An unreadable preference is reported on stderr.
pub(crate) fn load(key: Key) -> Option<String> {
    read(key).unwrap_or_else(|error| {
        report("read", key, &error);
        None
    })
}

pub(crate) fn write(key: Key, value: &str) -> io::Result<()> {
    let dir = directory()?;
    fs::create_dir_all(&dir)?;
    fs::write(dir.join(key.file()), value)
}

/// Save a convenience preference such as the last connection. A failure is
/// reported on stderr and never blocks the action that triggered it.
pub(crate) fn remember(key: Key, value: &str) {
    if let Err(error) = write(key, value) {
        report("save", key, &error);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_separates_a_missing_preference_from_an_unreadable_one() {
        let dir = tempfile::tempdir().expect("temporary directory");
        assert_eq!(read_from(dir.path(), Key::Theme).expect("missing"), None);
        fs::write(dir.path().join("theme"), "Paper").expect("write");
        assert_eq!(
            read_from(dir.path(), Key::Theme).expect("saved").as_deref(),
            Some("Paper")
        );
        fs::create_dir(dir.path().join("plugins.json")).expect("directory");
        assert!(read_from(dir.path(), Key::Plugins).is_err());
    }
}
