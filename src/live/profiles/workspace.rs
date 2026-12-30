//! Portable, deliberately small workspace installation for profile plugins.
//!
//! A workspace only receives data that the native controller needs: the plugin
//! manifest, bundled `config.env` files, model manifests, ComfyUI workflows and
//! public LLM provider templates. Executables, scripts, credentials, user batch
//! data and generated state never enter a new workspace.

use runpod_plugin_api::{Kind, catalog};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsStr,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
};
use tempfile::Builder;

const MANIFEST: &str = "runpod-plugin.toml";
const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
const MAX_CONFIG_BYTES: u64 = 1024 * 1024;
const MAX_ASSET_BYTES: u64 = 64 * 1024 * 1024;
const STAGING_PREFIX: &str = ".runpod-cockpit-";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Error {
    Invalid,
    NotEmpty,
    Io,
}

// Diagnostic text only. The interface shows translated labels instead.
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Invalid => "the workspace source or destination is invalid",
            Self::NotEmpty => "the destination folder is not empty",
            Self::Io => "the workspace could not be copied",
        })
    }
}

impl std::error::Error for Error {}

pub(super) fn install(source: &Path, destination: &Path, kind: Kind) -> Result<PathBuf, Error> {
    let source = validate_source_root(source)?;
    let source_id = validate_manifest(&source, kind)?;
    let plan = build_plan(&source, kind)?;

    let destination_abs = absolute_clean(destination)?;
    match fs::symlink_metadata(&destination_abs) {
        Ok(metadata) if metadata.file_type().is_symlink() => Err(Error::Invalid),
        Ok(metadata) if metadata.is_dir() => {
            let destination_canon = fs::canonicalize(&destination_abs).map_err(|_| Error::Io)?;
            if destination_canon == source {
                return Ok(destination_canon);
            }
            if destination_canon.starts_with(&source) || source.starts_with(&destination_canon) {
                return Err(Error::Invalid);
            }
            if dir_is_empty(&destination_abs)? {
                return stage_and_commit(&plan, &destination_abs);
            }

            match fs::symlink_metadata(destination_abs.join(MANIFEST)) {
                Ok(metadata) if metadata.file_type().is_symlink() => Err(Error::Invalid),
                Ok(metadata) if metadata.is_file() => {
                    if validate_manifest(&destination_abs, kind)? != source_id {
                        return Err(Error::Invalid);
                    }
                    let existing = catalog(&destination_abs, kind).map_err(|_| Error::Invalid)?;
                    if existing.profiles.is_empty() {
                        return Err(Error::Invalid);
                    }
                    Ok(destination_canon)
                }
                Ok(_) => Err(Error::Invalid),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Err(Error::NotEmpty),
                Err(_) => Err(Error::Io),
            }
        }
        Ok(_) => Err(Error::NotEmpty),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let resolved = resolve_missing(&destination_abs)?;
            if resolved == source {
                return Err(Error::Invalid);
            }
            if resolved.starts_with(&source) || source.starts_with(&resolved) {
                return Err(Error::Invalid);
            }
            stage_and_commit(&plan, &destination_abs)
        }
        Err(_) => Err(Error::Io),
    }
}

fn validate_source_root(source: &Path) -> Result<PathBuf, Error> {
    if source.as_os_str().is_empty() {
        return Err(Error::Invalid);
    }
    let metadata = fs::symlink_metadata(source).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            Error::Invalid
        } else {
            Error::Io
        }
    })?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(Error::Invalid);
    }
    fs::canonicalize(source).map_err(|_| Error::Io)
}

fn validate_manifest(root: &Path, kind: Kind) -> Result<String, Error> {
    super::plugins::manifest(root)
        .filter(|p| p.kind() == kind)
        .map(|p| p.id)
        .ok_or(Error::Invalid)
}

pub(super) fn safe_relative(value: &str) -> Option<PathBuf> {
    if value.is_empty()
        || value.chars().any(char::is_control)
        || value.starts_with('/')
        || value.starts_with('\\')
        || value.as_bytes().get(1) == Some(&b':')
    {
        return None;
    }
    let normalized = value.replace('\\', "/");
    let mut path = PathBuf::new();
    for part in normalized.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            return None;
        }
        path.push(part);
    }
    (!path.as_os_str().is_empty()).then_some(path)
}

fn profile_root(source: &Path) -> Result<PathBuf, Error> {
    let conf = source.join("conf");
    match fs::symlink_metadata(&conf) {
        Ok(metadata) if metadata.file_type().is_symlink() => Err(Error::Invalid),
        Ok(metadata) if metadata.is_dir() => Ok(source.to_path_buf()),
        Ok(_) => Err(Error::Invalid),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let example = source.join("example");
            let example_conf = example.join("conf");
            match fs::symlink_metadata(&example) {
                Ok(metadata) if metadata.file_type().is_symlink() => return Err(Error::Invalid),
                Ok(metadata) if !metadata.is_dir() => return Err(Error::Invalid),
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    return Ok(source.to_path_buf());
                }
                Err(_) => return Err(Error::Io),
            }
            match fs::symlink_metadata(&example_conf) {
                Ok(metadata) if metadata.file_type().is_symlink() => Err(Error::Invalid),
                Ok(metadata) if metadata.is_dir() => Ok(example),
                Ok(_) => Err(Error::Invalid),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(source.to_path_buf()),
                Err(_) => Err(Error::Io),
            }
        }
        Err(_) => Err(Error::Io),
    }
}

fn build_plan(source: &Path, kind: Kind) -> Result<Plan, Error> {
    let profile_root = profile_root(source)?;
    let catalog = catalog(&profile_root, kind).map_err(|_| Error::Invalid)?;
    if catalog.profiles.is_empty() {
        return Err(Error::Invalid);
    }

    let mut templates = Vec::new();
    let root_entries = fs::read_dir(source).map_err(|_| Error::Io)?;
    for entry in root_entries {
        let entry = entry.map_err(|_| Error::Io)?;
        let file_type = entry.file_type().map_err(|_| Error::Io)?;
        if file_type.is_symlink() {
            return Err(Error::Invalid);
        }
        if kind == Kind::Llm && file_type.is_file() && is_template_name(&entry.file_name()) {
            templates.push(entry.path());
        }
    }

    let mut plan = Plan::default();
    plan.add_file(&source.join(MANIFEST), PathBuf::from(MANIFEST))?;

    if kind == Kind::Llm {
        let config = source.join("config.env");
        match fs::symlink_metadata(&config) {
            Ok(metadata) if metadata.file_type().is_symlink() => return Err(Error::Invalid),
            Ok(metadata) if metadata.file_type().is_file() => {
                let bytes = read_limited(&config, MAX_CONFIG_BYTES)?;
                plan.add_file(&config, PathBuf::from("config.env"))?;
                add_profile_assets(&mut plan, source, Path::new(""), &bytes)?;
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return Err(Error::Io),
        }
    }

    for template in templates {
        let Some(name) = template.file_name() else {
            return Err(Error::Invalid);
        };
        plan.add_file(&template, PathBuf::from(name))?;
    }

    let conf = profile_root.join("conf");
    match fs::symlink_metadata(&conf) {
        Ok(metadata) if metadata.file_type().is_symlink() => return Err(Error::Invalid),
        Ok(metadata) if metadata.is_dir() => ensure_no_symlinks(&conf)?,
        Ok(_) => return Err(Error::Invalid),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(_) => return Err(Error::Io),
    }

    for profile in catalog
        .profiles
        .iter()
        .filter(|profile| profile.id != "@root")
    {
        let directory = conf.join(&profile.id);
        let config = directory.join("config.env");
        let metadata = fs::symlink_metadata(&config).map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                Error::Invalid
            } else {
                Error::Io
            }
        })?;
        if metadata.file_type().is_symlink() || !metadata.file_type().is_file() {
            return Err(Error::Invalid);
        }
        let bytes = read_limited(&config, MAX_CONFIG_BYTES)?;
        let base = Path::new("conf").join(&profile.id);
        plan.add_file(&config, base.join("config.env"))?;
        add_profile_assets(&mut plan, &directory, &base, &bytes)?;
    }

    Ok(plan)
}

fn add_profile_assets(
    plan: &mut Plan,
    directory: &Path,
    destination_base: &Path,
    config: &[u8],
) -> Result<(), Error> {
    let text = String::from_utf8_lossy(config);
    let mut manifests = BTreeSet::new();
    for relative in referenced_manifests(&text)? {
        if denied_reference(&relative) || relative.extension().is_none_or(|v| v != "txt") {
            continue;
        }
        manifests.insert(relative);
    }

    for name in ["models.txt", "llamacpp-models.txt", "vllm-models.txt"] {
        manifests.insert(PathBuf::from(name));
    }
    if let Ok(entries) = fs::read_dir(directory) {
        for entry in entries {
            let entry = entry.map_err(|_| Error::Io)?;
            let file_type = entry.file_type().map_err(|_| Error::Io)?;
            if file_type.is_symlink() {
                return Err(Error::Invalid);
            }
            if !file_type.is_file() {
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if name.ends_with("models.txt") && !denied_name(&name) {
                manifests.insert(PathBuf::from(name));
            }
        }
    }

    for relative in manifests {
        add_referenced_file(plan, directory, destination_base, &relative)?;
    }

    let workflows = directory.join("workflows");
    match fs::symlink_metadata(&workflows) {
        Ok(metadata) if metadata.file_type().is_symlink() => return Err(Error::Invalid),
        Ok(metadata) if metadata.is_dir() => {
            walk_workflows(plan, &workflows, &destination_base.join("workflows"))?;
        }
        Ok(_) => return Err(Error::Invalid),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(_) => return Err(Error::Io),
    }
    Ok(())
}

fn add_referenced_file(
    plan: &mut Plan,
    directory: &Path,
    destination_base: &Path,
    relative: &Path,
) -> Result<(), Error> {
    let components: Vec<&OsStr> = relative
        .components()
        .map(|component| match component {
            Component::Normal(name) => Ok(name),
            _ => Err(Error::Invalid),
        })
        .collect::<Result<_, _>>()?;
    if components.is_empty() {
        return Err(Error::Invalid);
    }

    let mut current = directory.to_path_buf();
    for (index, component) in components.iter().enumerate() {
        current.push(component);
        let metadata = match fs::symlink_metadata(&current) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(_) => return Err(Error::Io),
        };
        if metadata.file_type().is_symlink() {
            return Err(Error::Invalid);
        }
        if index + 1 == components.len() {
            if metadata.file_type().is_file() {
                plan.add_file(&current, destination_base.join(relative))?;
            }
            return Ok(());
        }
        if !metadata.is_dir() {
            return Ok(());
        }
    }
    Ok(())
}

fn referenced_manifests(text: &str) -> Result<Vec<PathBuf>, Error> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut found = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim_start();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let assignment = match trimmed.strip_prefix("export") {
            Some(rest) if rest.starts_with(char::is_whitespace) => rest.trim_start(),
            _ => trimmed,
        };
        let Some((key, raw)) = assignment.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if !valid_env_key(key) {
            continue;
        }
        if matches!(
            key,
            "RUNPOD_API_KEY"
                | "HF_TOKEN"
                | "CIVITAI_TOKEN"
                | "API_KEY"
                | "PASSWORD"
                | "SECRET"
                | "AWS_SECRET_ACCESS_KEY"
        ) && !strip_config_value(raw).is_empty()
        {
            return Err(Error::Invalid);
        }
        if key == "MODELS_MANIFEST" || key.ends_with("_MODELS_MANIFEST") {
            let value = strip_config_value(raw);
            if value.is_empty() {
                continue;
            }
            let relative = safe_relative(&value).ok_or(Error::Invalid)?;
            found.push(relative);
        }
    }
    Ok(found)
}

fn valid_env_key(key: &str) -> bool {
    let bytes = key.as_bytes();
    if bytes.is_empty() || !(bytes[0].is_ascii_alphabetic() || bytes[0] == b'_') {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
}

fn strip_config_value(raw: &str) -> String {
    let raw = raw.trim();
    if raw.is_empty() {
        return String::new();
    }
    let Some(first) = raw.chars().next() else {
        return String::new();
    };
    if matches!(first, '"' | '\'') {
        let rest = &raw[first.len_utf8()..];
        return match rest.find(first) {
            Some(end) => rest[..end].to_owned(),
            None => rest.to_owned(),
        };
    }
    let mut cut = raw.len();
    for (index, character) in raw.char_indices() {
        if character.is_whitespace() {
            let rest = &raw[index + character.len_utf8()..];
            if rest.starts_with('#') {
                cut = index;
                break;
            }
        }
    }
    raw[..cut].trim().to_owned()
}

fn walk_workflows(plan: &mut Plan, source: &Path, destination: &Path) -> Result<(), Error> {
    let entries = fs::read_dir(source).map_err(|_| Error::Io)?;
    let mut entries = entries
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| Error::Io)?;
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let file_type = entry.file_type().map_err(|_| Error::Io)?;
        if file_type.is_symlink() {
            return Err(Error::Invalid);
        }
        let name = entry.file_name();
        let name_text = name.to_string_lossy();
        if name_text.starts_with('.') || ignored_directory(&name_text) {
            continue;
        }
        let target = destination.join(&name);
        if file_type.is_dir() {
            walk_workflows(plan, &entry.path(), &target)?;
        } else if file_type.is_file()
            && !denied_name(&name_text)
            && entry
                .path()
                .extension()
                .and_then(OsStr::to_str)
                .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
        {
            plan.add_file(&entry.path(), target)?;
        }
    }
    Ok(())
}

fn ensure_no_symlinks(directory: &Path) -> Result<(), Error> {
    let entries = fs::read_dir(directory).map_err(|_| Error::Io)?;
    for entry in entries {
        let entry = entry.map_err(|_| Error::Io)?;
        let file_type = entry.file_type().map_err(|_| Error::Io)?;
        if file_type.is_symlink() {
            return Err(Error::Invalid);
        }
        if file_type.is_dir() {
            ensure_no_symlinks(&entry.path())?;
        }
    }
    Ok(())
}

fn ignored_directory(name: &str) -> bool {
    matches!(
        name,
        ".git" | ".tunnel" | ".cache" | "target" | "__pycache__" | "node_modules"
    )
}

fn denied_name(name: &str) -> bool {
    if name == "config.env" {
        return false;
    }
    name == ".env"
        || name.starts_with(".env.")
        || name.ends_with(".env")
        || name == ".active-conf"
        || name == ".netrc"
        || name == "credentials"
        || name == "id_rsa"
        || name.starts_with("id_rsa.")
        || name == "id_ed25519"
        || name.starts_with("id_ed25519.")
        || name.ends_with(".pem")
        || name.ends_with(".key")
        || name.ends_with(".p12")
        || name.ends_with(".pfx")
}

fn denied_reference(relative: &Path) -> bool {
    relative.components().any(|component| {
        let Component::Normal(name) = component else {
            return true;
        };
        let Some(name) = name.to_str() else {
            return true;
        };
        name.starts_with('.')
            || ignored_directory(name)
            || denied_name(name)
            || matches!(name, "batches" | "inputs" | "outputs")
    })
}

fn is_template_name(name: &OsStr) -> bool {
    let Some(name) = name.to_str() else {
        return false;
    };
    !name.starts_with('.')
        && name.starts_with("opencode-provider")
        && name.ends_with(".json.j2")
        && !denied_name(name)
}

#[derive(Debug, Default)]
struct Plan {
    files: BTreeMap<PathBuf, PathBuf>,
}

impl Plan {
    fn add_file(&mut self, source: &Path, relative: PathBuf) -> Result<(), Error> {
        if !relative
            .components()
            .all(|component| matches!(component, Component::Normal(_)))
        {
            return Err(Error::Invalid);
        }
        let metadata = fs::symlink_metadata(source).map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                Error::Invalid
            } else {
                Error::Io
            }
        })?;
        if metadata.file_type().is_symlink() || !metadata.file_type().is_file() {
            return Err(Error::Invalid);
        }
        let limit = if relative == Path::new(MANIFEST) {
            MAX_MANIFEST_BYTES
        } else if relative.ends_with("config.env") {
            MAX_CONFIG_BYTES
        } else {
            MAX_ASSET_BYTES
        };
        if metadata.len() > limit {
            return Err(Error::Invalid);
        }
        self.files
            .entry(relative)
            .or_insert_with(|| source.to_path_buf());
        Ok(())
    }
}

fn read_limited(path: &Path, limit: u64) -> Result<Vec<u8>, Error> {
    let metadata = fs::symlink_metadata(path).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            Error::Invalid
        } else {
            Error::Io
        }
    })?;
    if metadata.file_type().is_symlink() || !metadata.file_type().is_file() {
        return Err(Error::Invalid);
    }
    let file = File::open(path).map_err(|_| Error::Io)?;
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Error::Io)?;
    if bytes.len() as u64 > limit {
        return Err(Error::Invalid);
    }
    Ok(bytes)
}

fn copy_files(plan: &Plan, staging: &Path) -> Result<(), Error> {
    for (relative, source) in &plan.files {
        let destination = staging.join(relative);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent).map_err(|_| Error::Io)?;
        }
        let metadata = fs::symlink_metadata(source).map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                Error::Invalid
            } else {
                Error::Io
            }
        })?;
        if metadata.file_type().is_symlink() || !metadata.file_type().is_file() {
            return Err(Error::Invalid);
        }
        if metadata.len() > MAX_ASSET_BYTES {
            return Err(Error::Invalid);
        }
        let mut input = File::open(source).map_err(|_| Error::Io)?;
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&destination)
            .map_err(|_| Error::Io)?;
        io::copy(&mut input, &mut output).map_err(|_| Error::Io)?;
        output.flush().map_err(|_| Error::Io)?;
    }
    Ok(())
}

fn stage_and_commit(plan: &Plan, destination: &Path) -> Result<PathBuf, Error> {
    let parent = destination.parent().ok_or(Error::Invalid)?;
    let created = ensure_parent(parent)?;
    let Ok(staging) = Builder::new().prefix(STAGING_PREFIX).tempdir_in(parent) else {
        cleanup_created(&created);
        return Err(Error::Io);
    };
    if let Err(error) = copy_files(plan, staging.path()) {
        drop(staging);
        cleanup_created(&created);
        return Err(error);
    }
    if let Err(error) = commit(staging, destination) {
        cleanup_created(&created);
        return Err(error);
    }
    Ok(fs::canonicalize(destination).unwrap_or_else(|_| destination.to_path_buf()))
}

fn ensure_parent(parent: &Path) -> Result<Vec<PathBuf>, Error> {
    let mut missing = Vec::new();
    let mut current = parent.to_path_buf();
    loop {
        match fs::symlink_metadata(&current) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink() {
                    return Err(Error::Invalid);
                }
                if !metadata.is_dir() {
                    return Err(Error::Io);
                }
                break;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                missing.push(current.clone());
                let Some(next) = current.parent() else {
                    return Err(Error::Io);
                };
                if next == current {
                    return Err(Error::Io);
                }
                current = next.to_path_buf();
            }
            Err(_) => return Err(Error::Io),
        }
    }
    let mut created = Vec::new();
    for directory in missing.iter().rev() {
        match fs::create_dir(directory) {
            Ok(()) => created.push(directory.clone()),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                let metadata = fs::symlink_metadata(directory).map_err(|_| Error::Io)?;
                if metadata.file_type().is_symlink() || !metadata.is_dir() {
                    cleanup_created(&created);
                    return Err(Error::Invalid);
                }
            }
            Err(_) => {
                cleanup_created(&created);
                return Err(Error::Io);
            }
        }
    }
    Ok(created)
}

fn cleanup_created(created: &[PathBuf]) {
    for directory in created.iter().rev() {
        let _ = fs::remove_dir(directory);
    }
}

fn commit(staging: tempfile::TempDir, destination: &Path) -> Result<(), Error> {
    match fs::symlink_metadata(destination) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            fs::rename(staging.path(), destination).map_err(|_| Error::Io)?;
            let _ = staging.keep();
            Ok(())
        }
        Ok(metadata) if metadata.file_type().is_symlink() => Err(Error::Invalid),
        Ok(metadata) if metadata.is_dir() => {
            if !dir_is_empty(destination)? {
                return Err(Error::NotEmpty);
            }
            if fs::rename(staging.path(), destination).is_ok() {
                let _ = staging.keep();
                return Ok(());
            }
            // Windows cannot replace even an empty directory with rename.
            let metadata = fs::symlink_metadata(destination).map_err(|_| Error::Io)?;
            if metadata.file_type().is_symlink() {
                return Err(Error::Invalid);
            }
            if !metadata.is_dir() || !dir_is_empty(destination)? {
                return Err(Error::NotEmpty);
            }
            fs::remove_dir(destination).map_err(|_| Error::Io)?;
            if fs::rename(staging.path(), destination).is_ok() {
                let _ = staging.keep();
                Ok(())
            } else {
                let _ = fs::create_dir(destination);
                Err(Error::Io)
            }
        }
        Ok(_) => Err(Error::NotEmpty),
        Err(_) => Err(Error::Io),
    }
}

fn dir_is_empty(directory: &Path) -> Result<bool, Error> {
    let mut entries = fs::read_dir(directory).map_err(|_| Error::Io)?;
    match entries.next() {
        None => Ok(true),
        Some(Ok(_)) => Ok(false),
        Some(Err(_)) => Err(Error::Io),
    }
}

fn absolute_clean(path: &Path) -> Result<PathBuf, Error> {
    if path.as_os_str().is_empty() {
        return Err(Error::Invalid);
    }
    let absolute = std::path::absolute(path).map_err(|_| Error::Io)?;
    let mut clean = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                clean.pop();
            }
            other => clean.push(other.as_os_str()),
        }
    }
    if clean.as_os_str().is_empty() {
        return Err(Error::Invalid);
    }
    Ok(clean)
}

fn resolve_missing(path: &Path) -> Result<PathBuf, Error> {
    let mut current = path.to_path_buf();
    let mut tail = Vec::new();
    loop {
        match fs::symlink_metadata(&current) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink() {
                    return Err(Error::Invalid);
                }
                if !metadata.is_dir() {
                    return Err(Error::Io);
                }
                let mut resolved = fs::canonicalize(&current).map_err(|_| Error::Io)?;
                for component in tail.iter().rev() {
                    resolved.push(component);
                }
                return Ok(resolved);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let Some(name) = current.file_name() else {
                    return Err(Error::Invalid);
                };
                tail.push(name.to_os_string());
                if !current.pop() {
                    return Err(Error::Invalid);
                }
            }
            Err(_) => return Err(Error::Io),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use runpod_plugin_api::catalog;

    fn write(path: &Path, content: impl AsRef<[u8]>) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, content).unwrap();
    }

    fn manifest(kind: Kind) -> String {
        format!(
            "protocol = 1\nid = \"{}\"\nname = \"{}\"\nexecutable = \"bin/{}\"\ncapabilities = \
                [\"profiles.list\"]\n",
            kind.id(),
            kind.name(),
            kind.id()
        )
    }

    fn llm_fixture(root: &Path) {
        write(&root.join(MANIFEST), manifest(Kind::Llm));
        write(
            &root.join("config.env"),
            "VLLM_PORT=8000\nPOD_NAME=root-pod\nVOLUME_NAME=root-volume\nDATA_CENTER_ID=EU-RO-1\n",
        );
        write(
            &root.join("conf/demo/config.env"),
            "VLLM_PORT=8000\nPOD_NAME=demo-pod\nVOLUME_NAME=demo-volume\nDATA_CENTER_ID=EU-RO-1\n\
                VLLM_MODELS_MANIFEST=\"weights list.txt\"\n",
        );
        write(&root.join("conf/demo/weights list.txt"), "model-a.gguf\n");
        write(
            &root.join("conf/demo/llamacpp-models.txt"),
            "model-b.gguf\n",
        );
        write(
            &root.join("opencode-provider.json.j2"),
            "provider template\n",
        );
        write(
            &root.join("opencode-provider-vllm.json.j2"),
            "vllm provider template\n",
        );
    }

    fn comfy_fixture(root: &Path) {
        write(&root.join(MANIFEST), manifest(Kind::Comfyui));
        write(
            &root.join("conf/4090/config.env"),
            "COMFYUI_PORT=8188\nMODELS_MANIFEST=\"models.txt\"\n",
        );
        write(
            &root.join("conf/4090/models.txt"),
            "models/flux.safetensors\n",
        );
        write(
            &root.join("conf/4090/workflows/h3.json"),
            "{\"workflow\": \"h3\"}\n",
        );
        write(
            &root.join("conf/4090/workflows/sub/中文 图像.json"),
            "{\"workflow\": \"unicode\"}\n",
        );
    }

    fn all_files(root: &Path) -> BTreeSet<String> {
        fn visit(root: &Path, directory: &Path, out: &mut BTreeSet<String>) {
            for entry in fs::read_dir(directory).unwrap() {
                let entry = entry.unwrap();
                let path = entry.path();
                let relative = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                if entry.file_type().unwrap().is_dir() {
                    visit(root, &path, out);
                } else {
                    out.insert(relative);
                }
            }
        }
        let mut out = BTreeSet::new();
        visit(root, root, &mut out);
        out
    }

    #[test]
    fn copies_llm_profiles_manifests_and_templates_only() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source repo");
        let destination = temp.path().join("new workspace");
        llm_fixture(&source);
        for private in [
            "up.sh",
            "destroy.sh",
            ".env",
            ".env.example",
            "secret.env",
            "private.pem",
            "id_rsa",
            ".git/config",
            ".tunnel/workflow.lock",
            ".active-conf",
            "target/debug/app",
            "__pycache__/cache.pyc",
            "conf/demo/README.md",
            "conf/demo/moe-cache.env",
            "conf/demo/batches/inputs/private.json",
            "conf/demo/batches/outputs/result.png",
            "conf/demo/private.key",
            ".cargo/config.toml",
            "Cargo.toml",
            "src/main.rs",
        ] {
            write(&source.join(private), "private data\n");
        }

        let installed = install(&source, &destination, Kind::Llm).unwrap();
        assert_eq!(installed, fs::canonicalize(&destination).unwrap());
        let expected: BTreeSet<String> = [
            MANIFEST,
            "config.env",
            "conf/demo/config.env",
            "conf/demo/weights list.txt",
            "conf/demo/llamacpp-models.txt",
            "opencode-provider.json.j2",
            "opencode-provider-vllm.json.j2",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        assert_eq!(all_files(&destination), expected);
        assert_eq!(
            fs::read(destination.join("conf/demo/weights list.txt")).unwrap(),
            b"model-a.gguf\n"
        );
        assert_eq!(
            fs::read_to_string(destination.join("opencode-provider.json.j2")).unwrap(),
            "provider template\n"
        );
        let profiles = catalog(&destination, Kind::Llm).unwrap();
        assert!(profiles.profiles.iter().any(|profile| profile.id == "demo"));
        assert!(
            profiles
                .profiles
                .iter()
                .any(|profile| profile.id == "@root")
        );
    }

    #[test]
    fn copies_comfy_profiles_workflows_and_unicode_spaces_without_batches() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source space é");
        let destination = temp.path().join("work space ä");
        comfy_fixture(&source);
        for private in [
            "up.sh",
            ".env",
            "conf/4090/private.pem",
            "conf/4090/secret.env",
            "conf/4090/README.md",
            "conf/4090/batches/examples/public.json",
            "conf/4090/batches/inputs/input.png",
            "conf/4090/batches/outputs/output.png",
            ".git/HEAD",
            ".tunnel/lock",
            "tools/script.py",
        ] {
            write(&source.join(private), "private data\n");
        }

        install(&source, &destination, Kind::Comfyui).unwrap();
        let expected: BTreeSet<String> = [
            MANIFEST,
            "conf/4090/config.env",
            "conf/4090/models.txt",
            "conf/4090/workflows/h3.json",
            "conf/4090/workflows/sub/中文 图像.json",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        assert_eq!(all_files(&destination), expected);
        assert_eq!(
            fs::read_to_string(destination.join("conf/4090/workflows/sub/中文 图像.json")).unwrap(),
            "{\"workflow\": \"unicode\"}\n"
        );
        assert!(!destination.join("conf/4090/batches").exists());
    }

    #[test]
    fn copies_profiles_from_example_conf_layout() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source");
        let destination = temp.path().join("workspace");
        comfy_fixture(&source);
        fs::create_dir_all(source.join("example")).unwrap();
        fs::rename(source.join("conf"), source.join("example/conf")).unwrap();

        install(&source, &destination, Kind::Comfyui).unwrap();
        let expected: BTreeSet<String> = [
            MANIFEST,
            "conf/4090/config.env",
            "conf/4090/models.txt",
            "conf/4090/workflows/h3.json",
            "conf/4090/workflows/sub/中文 图像.json",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        assert_eq!(all_files(&destination), expected);
        let profiles = catalog(&destination, Kind::Comfyui).unwrap();
        assert!(profiles.profiles.iter().any(|profile| profile.id == "4090"));
    }

    #[test]
    fn reuses_source_and_matching_destination_without_writing() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source");
        llm_fixture(&source);
        let before = all_files(&source);
        let same = install(&source, &source, Kind::Llm).unwrap();
        assert_eq!(same, fs::canonicalize(&source).unwrap());
        assert_eq!(all_files(&source), before);

        let destination = temp.path().join("existing");
        write(&destination.join(MANIFEST), manifest(Kind::Llm));
        write(
            &destination.join("conf/edited/config.env"),
            "VLLM_PORT=8000\nPOD_NAME=edited\n",
        );
        write(&destination.join("conf/edited/notes.txt"), "keep me\n");
        let edited_before = fs::read(destination.join("conf/edited/config.env")).unwrap();
        let installed = install(&source, &destination, Kind::Llm).unwrap();
        assert_eq!(installed, fs::canonicalize(&destination).unwrap());
        assert!(!destination.join("conf/demo").exists());
        assert_eq!(
            fs::read(destination.join("conf/edited/config.env")).unwrap(),
            edited_before
        );
        assert_eq!(
            fs::read_to_string(destination.join("conf/edited/notes.txt")).unwrap(),
            "keep me\n"
        );
    }

    #[test]
    fn accepts_custom_plugin_id_with_matching_family_only() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("custom");
        write(
            &source.join(MANIFEST),
            "protocol = 1\nid = \"studio.comfy\"\nname = \"Studio\"\nfamily = \"comfyui\"\n\
                capabilities = [\"profiles.list\"]\n",
        );
        write(
            &source.join("conf/studio/config.env"),
            "COMFYUI_PORT=8188\nMODELS_MANIFEST=\"models.txt\"\n",
        );
        write(&source.join("conf/studio/models.txt"), "model.bin\n");
        let destination = temp.path().join("custom-workspace");
        assert_eq!(
            install(&source, &destination, Kind::Comfyui).unwrap(),
            fs::canonicalize(&destination).unwrap()
        );
        assert!(destination.join("conf/studio/config.env").is_file());
        assert_eq!(
            install(&source, &temp.path().join("wrong"), Kind::Llm),
            Err(Error::Invalid)
        );

        let family_mismatch = temp.path().join("mismatch");
        write(
            &family_mismatch.join(MANIFEST),
            "protocol = 1\nid = \"studio.other\"\nfamily = \"llm\"\ncapabilities = \
                [\"profiles.list\"]\n",
        );
        write(
            &family_mismatch.join("conf/studio/config.env"),
            "COMFYUI_PORT=8188\n",
        );
        assert_eq!(
            install(
                &family_mismatch,
                &temp.path().join("wrong-family"),
                Kind::Comfyui
            ),
            Err(Error::Invalid)
        );
    }

    #[test]
    fn rejects_unrelated_nonempty_destination_and_invalid_workspace() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source");
        llm_fixture(&source);

        let unrelated = temp.path().join("unrelated");
        write(&unrelated.join("keep.txt"), "user data\n");
        assert_eq!(
            install(&source, &unrelated, Kind::Llm),
            Err(Error::NotEmpty)
        );
        assert_eq!(
            fs::read_to_string(unrelated.join("keep.txt")).unwrap(),
            "user data\n"
        );

        let empty_target = temp.path().join("empty");
        fs::create_dir(&empty_target).unwrap();
        let bad_manifest = temp.path().join("bad-manifest");
        write(
            &bad_manifest.join(MANIFEST),
            "protocol = 2\nid = \"runpod.llm\"\n",
        );
        assert_eq!(
            install(&source, &bad_manifest, Kind::Llm),
            Err(Error::Invalid)
        );
        assert_eq!(
            install(&source, &empty_target, Kind::Llm).unwrap(),
            fs::canonicalize(&empty_target).unwrap()
        );
    }

    #[test]
    fn rejects_nested_and_ancestor_targets() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source");
        llm_fixture(&source);

        let nested = source.join("nested-workspace");
        assert_eq!(install(&source, &nested, Kind::Llm), Err(Error::Invalid));
        assert!(!nested.exists());

        let ancestor = temp.path().join("ancestor");
        let child_source = ancestor.join("child-source");
        llm_fixture(&child_source);
        assert_eq!(
            install(&child_source, &ancestor, Kind::Llm),
            Err(Error::Invalid)
        );
        assert!(child_source.join(MANIFEST).is_file());
    }

    #[test]
    fn rejects_invalid_manifests_catalog_and_traversal() {
        let temp = tempfile::tempdir().unwrap();

        let missing = temp.path().join("missing");
        fs::create_dir_all(&missing).unwrap();
        assert_eq!(
            install(&missing, &temp.path().join("out1"), Kind::Llm),
            Err(Error::Invalid)
        );

        let malformed = temp.path().join("malformed");
        write(
            &malformed.join(MANIFEST),
            "protocol = 1\nid = \"runpod.llm\"\nbroken\n",
        );
        write(&malformed.join("conf/demo/config.env"), "VLLM_PORT=8000\n");
        assert_eq!(
            install(&malformed, &temp.path().join("out2"), Kind::Llm),
            Err(Error::Invalid)
        );

        let wrong_kind = temp.path().join("wrong-kind");
        llm_fixture(&wrong_kind);
        assert_eq!(
            install(&wrong_kind, &temp.path().join("out3"), Kind::Comfyui),
            Err(Error::Invalid)
        );

        let no_profiles = temp.path().join("no-profiles");
        write(&no_profiles.join(MANIFEST), manifest(Kind::Comfyui));
        assert_eq!(
            install(&no_profiles, &temp.path().join("out4"), Kind::Comfyui),
            Err(Error::Invalid)
        );

        for (index, reference) in ["../outside.txt", "/tmp/outside.txt", "a/../../outside.txt"]
            .into_iter()
            .enumerate()
        {
            let traversal = temp.path().join(format!("traversal-{index}"));
            write(&traversal.join(MANIFEST), manifest(Kind::Llm));
            write(
                &traversal.join("conf/demo/config.env"),
                format!("VLLM_PORT=8000\nMODELS_MANIFEST=\"{reference}\"\n"),
            );
            write(&temp.path().join("outside.txt"), "outside\n");
            assert_eq!(
                install(
                    &traversal,
                    &temp.path().join(format!("traversal-out-{index}")),
                    Kind::Llm
                ),
                Err(Error::Invalid)
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinks_without_following_or_modifying_targets() {
        use std::os::unix::fs::symlink;

        let temp = tempfile::tempdir().unwrap();
        let outside = temp.path().join("outside.txt");
        write(&outside, "outside secret\n");

        let source = temp.path().join("source");
        llm_fixture(&source);
        symlink(&outside, source.join("linked-secret")).unwrap();
        let destination = temp.path().join("out1");
        assert_eq!(
            install(&source, &destination, Kind::Llm),
            Err(Error::Invalid)
        );
        assert!(!destination.exists());

        let source = temp.path().join("source-conf-link");
        llm_fixture(&source);
        fs::remove_file(source.join("conf/demo/llamacpp-models.txt")).unwrap();
        symlink(&outside, source.join("conf/demo/llamacpp-models.txt")).unwrap();
        let destination = temp.path().join("out2");
        assert_eq!(
            install(&source, &destination, Kind::Llm),
            Err(Error::Invalid)
        );
        assert!(!destination.exists());

        let source = temp.path().join("source-good");
        llm_fixture(&source);
        let target = temp.path().join("target-empty");
        fs::create_dir(&target).unwrap();
        let link_destination = temp.path().join("out3");
        symlink(&target, &link_destination).unwrap();
        assert_eq!(
            install(&source, &link_destination, Kind::Llm),
            Err(Error::Invalid)
        );
        assert_eq!(all_files(&target), BTreeSet::new());

        let link_source = temp.path().join("source-link");
        symlink(&source, &link_source).unwrap();
        assert_eq!(
            install(&link_source, &temp.path().join("out4"), Kind::Llm),
            Err(Error::Invalid)
        );
    }

    #[test]
    fn copy_failure_rolls_back_staging_and_created_parents() {
        let temp = tempfile::tempdir().unwrap();
        let source_file = temp.path().join("source.txt");
        write(&source_file, "ok\n");
        let mut files = BTreeMap::new();
        files.insert(PathBuf::from("a-ok.txt"), source_file);
        files.insert(
            PathBuf::from("z/missing.txt"),
            temp.path().join("does-not-exist.txt"),
        );
        let plan = Plan { files };

        let existing = temp.path().join("existing-empty");
        fs::create_dir(&existing).unwrap();
        assert_eq!(stage_and_commit(&plan, &existing), Err(Error::Invalid));
        assert!(existing.is_dir());
        assert!(fs::read_dir(&existing).unwrap().next().is_none());

        let root = temp.path().join("fresh");
        fs::create_dir(&root).unwrap();
        let missing_parent = root.join("one/two/out");
        assert!(stage_and_commit(&plan, &missing_parent).is_err());
        assert!(!root.join("one").exists());
        assert_eq!(all_files(&root), BTreeSet::new());

        let entries: BTreeSet<String> = fs::read_dir(&root)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(entries.is_empty());
    }
}
