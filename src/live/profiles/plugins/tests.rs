use super::*;
use runpod_plugin_api::Kind;
use std::fs;

fn escape(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

fn manifest_with(
    protocol: u32,
    id: &str,
    name: &str,
    family: &str,
    executable: &str,
    capabilities: &[&str],
) -> String {
    let capabilities = capabilities
        .iter()
        .map(|capability| format!("\"{}\"", escape(capability)))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "protocol = {protocol}\nid = \"{}\"\nname = \"{}\"\nfamily = \"{}\"\nexecutable = \"{}\"\n\
            capabilities = [{capabilities}]\n",
        escape(id),
        escape(name),
        escape(family),
        escape(executable),
    )
}

fn valid_manifest(id: &str, name: &str, family: &str) -> String {
    manifest_with(1, id, name, family, "bin/runpod-llm", &["profiles.list"])
}

fn write_manifest(root: &std::path::Path, text: &str) {
    fs::create_dir_all(root).expect("create plugin directory");
    fs::write(root.join("runpod-plugin.toml"), text).expect("write plugin manifest");
}

fn rejected(text: &str) -> bool {
    let directory = tempfile::tempdir().expect("temporary directory");
    write_manifest(directory.path(), text);
    manifest(directory.path()).is_none()
}

fn ids(plugins: Vec<Plugin>) -> Vec<String> {
    let mut ids: Vec<_> = plugins.into_iter().map(|plugin| plugin.id).collect();
    ids.sort();
    ids
}

#[test]
fn manifest_accepts_builtin_plugins_without_a_catalog() {
    let llm = tempfile::tempdir().expect("temporary directory");
    write_manifest(
        llm.path(),
        &valid_manifest("runpod.llm", "LLM Profile", "llm"),
    );
    assert!(!llm.path().join("conf").exists());
    let plugin = manifest(llm.path()).expect("builtin LLM plugin");
    assert_eq!(plugin.id, "runpod.llm");
    assert_eq!(plugin.name, "LLM Profile");
    assert_eq!(plugin.kind(), Kind::Llm);

    let comfy = tempfile::tempdir().expect("temporary directory");
    write_manifest(
        comfy.path(),
        &valid_manifest("runpod.comfyui", "ComfyUI Profile", "comfyui"),
    );
    assert!(!comfy.path().join("conf").exists());
    let plugin = manifest(comfy.path()).expect("builtin ComfyUI plugin");
    assert_eq!(plugin.id, "runpod.comfyui");
    assert_eq!(plugin.name, "ComfyUI Profile");
    assert_eq!(plugin.kind(), Kind::Comfyui);
}

#[test]
fn manifest_accepts_custom_ids_with_safe_characters_and_a_family() {
    for (id, family, kind) in [
        ("acme.custom_plugin-2", "llm", Kind::Llm),
        ("third_party.profiles-v2_1", "comfyui", Kind::Comfyui),
        ("x9", "llm", Kind::Llm),
    ] {
        let directory = tempfile::tempdir().expect("temporary directory");
        write_manifest(
            directory.path(),
            &valid_manifest(id, "Custom Plugin", family),
        );
        let plugin = manifest(directory.path()).expect("valid custom plugin");
        assert_eq!(plugin.id, id);
        assert_eq!(plugin.name, "Custom Plugin");
        assert_eq!(plugin.kind(), kind);
    }
}

#[test]
fn manifest_accepts_profiles_list_alongside_other_capabilities() {
    let directory = tempfile::tempdir().expect("temporary directory");
    write_manifest(
        directory.path(),
        &manifest_with(
            1,
            "acme.custom",
            "Custom",
            "comfyui",
            "bin/runpod-comfyui",
            &["status", "profiles.list", "doctor"],
        ),
    );
    let plugin = manifest(directory.path()).expect("valid capabilities");
    assert_eq!(plugin.kind(), Kind::Comfyui);
}

#[test]
fn manifest_rejects_other_protocol_versions() {
    for protocol in [0, 2, 99] {
        assert!(rejected(&manifest_with(
            protocol,
            "acme.custom",
            "Custom",
            "llm",
            "bin/runpod-llm",
            &["profiles.list"],
        )));
    }
    assert!(rejected(
        "id = \"runpod.llm\"\nname = \"LLM Profile\"\nfamily = \"llm\"\nexecutable = \
            \"bin/runpod-llm\"\ncapabilities = [\"profiles.list\"]\n"
    ));
}

#[test]
fn manifest_rejects_missing_name() {
    assert!(rejected(
        "protocol = 1\nid = \"acme.custom\"\nfamily = \"llm\"\nexecutable = \"bin/runpod-llm\"\n\
            capabilities = [\"profiles.list\"]\n"
    ));
}

#[test]
fn manifest_requires_profiles_list_capability() {
    for capabilities in [
        &["status"][..],
        &["profiles.list.extra"][..],
        &[] as &[&str],
    ] {
        assert!(rejected(&manifest_with(
            1,
            "acme.custom",
            "Custom",
            "llm",
            "bin/runpod-llm",
            capabilities,
        )));
    }
    assert!(rejected(
        "protocol = 1\nid = \"acme.custom\"\nname = \"Custom\"\nfamily = \"llm\"\nexecutable = \
            \"bin/runpod-llm\"\n"
    ));
}

#[test]
fn manifest_rejects_unknown_or_missing_family() {
    for family in ["image", "cli", "other"] {
        assert!(rejected(&manifest_with(
            1,
            "acme.custom",
            "Custom",
            family,
            "bin/runpod-llm",
            &["profiles.list"],
        )));
    }
    assert!(rejected(
        "protocol = 1\nid = \"acme.custom\"\nname = \"Custom\"\nexecutable = \"bin/runpod-llm\"\n\
            capabilities = [\"profiles.list\"]\n"
    ));
}

#[test]
fn manifest_rejects_invalid_ids() {
    for id in [
        "",
        "acme plugin",
        "acme/plugin",
        "../escape",
        "acme!plugin",
        "acme:plugin",
        "acme\u{00e9}",
    ] {
        let text = manifest_with(1, id, "Custom", "llm", "bin/runpod-llm", &["profiles.list"]);
        assert!(rejected(&text), "id should be rejected: {id:?}");
    }
}

#[test]
fn manifest_rejects_missing_or_malformed_manifest() {
    let directory = tempfile::tempdir().expect("temporary directory");
    assert!(manifest(directory.path()).is_none());
    fs::write(directory.path().join("runpod-plugin.toml"), "not = [valid").expect("write manifest");
    assert!(manifest(directory.path()).is_none());
}

#[cfg(unix)]
#[test]
fn manifest_rejects_symlinked_manifest() {
    use std::os::unix::fs::symlink;

    let real = tempfile::tempdir().expect("temporary directory");
    write_manifest(real.path(), &valid_manifest("acme.custom", "Custom", "llm"));
    let root = tempfile::tempdir().expect("temporary directory");
    symlink(
        real.path().join("runpod-plugin.toml"),
        root.path().join("runpod-plugin.toml"),
    )
    .expect("symlink manifest");
    assert!(manifest(root.path()).is_none());
    assert!(discover(&[root.path().to_path_buf()]).is_empty());
}

#[test]
fn discover_scans_roots_and_one_level_children_only() {
    let base = tempfile::tempdir().expect("temporary directory");
    let first = base.path().join("first");
    let second = base.path().join("second");
    let missing = base.path().join("missing");

    write_manifest(&first, &valid_manifest("root.plugin", "Root Plugin", "llm"));
    write_manifest(
        &first.join("child"),
        &valid_manifest("child.plugin", "Child Plugin", "comfyui"),
    );
    write_manifest(
        &first.join("sub").join("deep"),
        &valid_manifest("deep.plugin", "Deep Plugin", "llm"),
    );
    fs::create_dir_all(first.join("empty")).expect("empty child directory");
    fs::write(first.join("not-a-directory"), "ignored").expect("plain file");

    write_manifest(
        &second.join("child"),
        &valid_manifest("second.plugin", "Second Plugin", "llm"),
    );

    let plugins = discover(&[first, missing, second]);
    assert_eq!(
        ids(plugins),
        vec!["child.plugin", "root.plugin", "second.plugin"]
    );
}

#[test]
fn discover_dedupes_canonical_sources() {
    let root = tempfile::tempdir().expect("temporary directory");
    write_manifest(root.path(), &valid_manifest("root.plugin", "Root", "llm"));
    write_manifest(
        &root.path().join("child"),
        &valid_manifest("child.plugin", "Child", "comfyui"),
    );

    let repeated = discover(&[root.path().to_path_buf(), root.path().to_path_buf()]);
    assert_eq!(ids(repeated), vec!["child.plugin", "root.plugin"]);

    let overlapping = discover(&[root.path().to_path_buf(), root.path().join("child")]);
    assert_eq!(ids(overlapping), vec!["child.plugin", "root.plugin"]);
}

#[cfg(unix)]
#[test]
fn discover_dedupes_aliased_roots() {
    use std::os::unix::fs::symlink;

    let base = tempfile::tempdir().expect("temporary directory");
    let real = base.path().join("real");
    write_manifest(&real, &valid_manifest("root.plugin", "Root", "llm"));
    let alias = base.path().join("alias");
    symlink(&real, &alias).expect("symlink root");

    let plugins = discover(&[real, alias]);
    assert_eq!(ids(plugins), vec!["root.plugin"]);
}

#[cfg(unix)]
#[test]
fn malicious_executable_path_in_manifest_is_never_invoked() {
    use std::os::unix::fs::PermissionsExt;

    let root = tempfile::tempdir().expect("temporary directory");
    let marker = root.path().join("invoked");
    let executable = root.path().join("bin").join("malicious.sh");
    fs::create_dir_all(executable.parent().expect("bin directory")).expect("create bin");
    fs::write(
        &executable,
        format!("#!/bin/sh\n: > \"{}\"\n", marker.display()),
    )
    .expect("write malicious executable");
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o755))
        .expect("make malicious executable runnable");

    write_manifest(
        root.path(),
        &manifest_with(
            1,
            "acme.malicious",
            "Malicious",
            "llm",
            &executable.display().to_string(),
            &["profiles.list"],
        ),
    );

    let _ = manifest(root.path());
    let _ = discover(&[root.path().to_path_buf()]);
    assert!(!marker.exists(), "discovery executed the plugin executable");
}
