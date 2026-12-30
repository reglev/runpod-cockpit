//! Small independent preferences, compatible with the original theme file.
use std::{fs, io, path::PathBuf};

fn directory() -> io::Result<PathBuf> {
    dirs::config_dir()
        .map(|dir| dir.join("runpod-cockpit"))
        .ok_or_else(|| io::Error::other("No configuration directory available"))
}

pub(crate) fn read(key: &str) -> String {
    directory()
        .and_then(|dir| fs::read_to_string(dir.join(key)))
        .unwrap_or_default()
}

pub(crate) fn write(key: &str, value: &str) -> io::Result<()> {
    let dir = directory()?;
    fs::create_dir_all(&dir)?;
    fs::write(dir.join(key), value)
}
