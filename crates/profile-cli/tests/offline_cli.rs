use serde_json::Value;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

const LLM_BIN: &str = env!("CARGO_BIN_EXE_runpod-llm");
const COMFY_BIN: &str = env!("CARGO_BIN_EXE_runpod-comfyui");
const SECRET_KEYS: &[&str] = &[
    "runpod_api_key",
    "hf_token",
    "secret_token",
    "opencode_api_key",
    "strata_api_token",
    "vllm_api_key",
    "db_password",
    "webhook_secret",
];

static NEXT_TEMP: AtomicUsize = AtomicUsize::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let sequence = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "runpod-profile-cli-{label}-{}-{sequence}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("create temporary test directory");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn write_file(path: &Path, contents: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent directory");
    }
    fs::write(path, contents).expect("write test file");
}

fn run_raw(bin: &str, args: &[OsString]) -> Output {
    Command::new(bin)
        .args(args)
        .output()
        .unwrap_or_else(|error| panic!("failed to run {bin}: {error}"))
}

fn run_json_command(bin: &str, root: &Path, args: &[&str]) -> Output {
    let mut full = vec![
        OsString::from("--root"),
        root.as_os_str().to_os_string(),
        OsString::from("--json"),
    ];
    full.extend(args.iter().map(OsString::from));
    run_raw(bin, &full)
}

fn run_human_command(bin: &str, root: &Path, args: &[&str]) -> Output {
    let mut full = vec![OsString::from("--root"), root.as_os_str().to_os_string()];
    full.extend(args.iter().map(OsString::from));
    run_raw(bin, &full)
}

fn output_text(output: &Output) -> String {
    format!(
        "status={:?}\nstdout:\n{}\nstderr:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn json_output(output: &Output) -> Value {
    assert!(
        output.status.success(),
        "command failed:\n{}",
        output_text(output)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.trim().is_empty(),
        "successful command wrote to stderr:\n{}",
        output_text(output)
    );
    let stdout = String::from_utf8(output.stdout.clone()).expect("stdout must be UTF-8");
    serde_json::from_str(&stdout)
        .unwrap_or_else(|error| panic!("stdout is not valid JSON ({error}):\n{stdout}"))
}

fn profile<'a>(catalog: &'a Value, id: &str) -> &'a Value {
    catalog["profiles"]
        .as_array()
        .expect("profiles must be an array")
        .iter()
        .find(|profile| profile["id"] == id)
        .unwrap_or_else(|| panic!("missing profile {id:?} in {catalog}"))
}

fn profile_ids(catalog: &Value) -> Vec<&str> {
    catalog["profiles"]
        .as_array()
        .expect("profiles must be an array")
        .iter()
        .map(|profile| profile["id"].as_str().expect("profile id must be a string"))
        .collect()
}

fn assert_no_secrets(text: &str, secrets: &[&str]) {
    for secret in secrets {
        assert!(
            !text.contains(secret),
            "output leaked secret value {secret:?}:\n{text}"
        );
    }
    let lower = text.to_ascii_lowercase();
    for key in SECRET_KEYS {
        assert!(
            !lower.contains(key),
            "output leaked secret field {key:?}:\n{text}"
        );
    }
}

fn assert_json_has_no_secret_keys(value: &Value) {
    match value {
        Value::Object(map) => {
            for (key, value) in map {
                let lower = key.to_ascii_lowercase();
                for secret_key in SECRET_KEYS {
                    assert!(
                        !lower.contains(secret_key),
                        "JSON output contains secret field {key:?}"
                    );
                }
                assert_json_has_no_secret_keys(value);
            }
        }
        Value::Array(items) => {
            for item in items {
                assert_json_has_no_secret_keys(item);
            }
        }
        _ => {}
    }
}

fn shell_quote(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\'', "'\\''"))
}

#[test]
fn llm_profiles_list_status_describe_and_doctor_offline() {
    let temp = TempDir::new("llm root with spaces");
    let root = temp.path();

    write_file(
        &root.join("config.env"),
        concat!(
            "POD_NAME=\"root-pod\"\n",
            "GPU_ID=\"NVIDIA RTX 4090\"\n",
            "VOLUME_NAME=\"root-volume\"\n",
            "DATA_CENTER_ID=\"EU-RO-1\"\n",
            "OLLAMA_PULL_MODELS=\"qwen3.8:27b\"\n",
            "RUNPOD_API_KEY=\"rpa_root_secret_value\"\n",
            "HF_TOKEN=\"hf_root_secret_value\"\n",
        ),
    );
    write_file(
        &root.join("conf/llama-local/config.env"),
        concat!(
            "POD_NAME=\"llama-pod\"\n",
            "GPU_ID=\"NVIDIA RTX PRO 4500\"\n",
            "VOLUME_NAME=\"llama-volume\"\n",
            "DATA_CENTER_ID=\"US-TX-3\"\n",
            "LLAMACPP_PORT=8080\n",
            "SECRET_TOKEN=\"token_secret_value\"\n",
        ),
    );
    write_file(
        &root.join("conf/qwen-vllm/config.env"),
        concat!(
            "POD_NAME=\"vllm-pod\"\n",
            "VLLM_PORT=8000\n",
            "VLLM_API_KEY=\"vllm_secret_value\"\n",
        ),
    );
    write_file(
        &root.join("conf/qwen-strata/config.env"),
        concat!(
            "POD_NAME=\"strata-pod\"\n",
            "STRATA_PORT=9000\n",
            "STRATA_API_TOKEN=\"strata_secret_value\"\n",
        ),
    );
    write_file(&root.join(".active-conf"), "conf/llama-local/config.env\n");

    let secrets = [
        "rpa_root_secret_value",
        "hf_root_secret_value",
        "token_secret_value",
        "vllm_secret_value",
        "strata_secret_value",
    ];

    let list_output = run_json_command(LLM_BIN, root, &["profiles", "list"]);
    let catalog = json_output(&list_output);
    assert_no_secrets(&output_text(&list_output), &secrets);
    assert_json_has_no_secret_keys(&catalog);
    assert_eq!(catalog["protocol"], 1);
    assert_eq!(catalog["plugin"], "runpod.llm");
    assert_eq!(catalog["active"], "llama-local");
    let ids = profile_ids(&catalog);
    assert_eq!(ids.len(), 4, "unexpected profiles: {ids:?}");
    assert!(ids.contains(&"@root"));
    assert!(ids.contains(&"llama-local"));
    assert!(ids.contains(&"qwen-vllm"));
    assert!(ids.contains(&"qwen-strata"));

    let root_profile = profile(&catalog, "@root");
    assert_eq!(root_profile["engine"], "Ollama");
    assert_eq!(root_profile["pod_name"], "root-pod");
    assert_eq!(root_profile["volume_name"], "root-volume");
    assert_eq!(root_profile["gpu"], "NVIDIA RTX 4090");
    assert_eq!(root_profile["location"], "EU-RO-1");

    let llama = profile(&catalog, "llama-local");
    assert_eq!(llama["engine"], "llama.cpp");
    assert_eq!(llama["pod_name"], "llama-pod");
    assert_eq!(llama["volume_name"], "llama-volume");
    assert_eq!(llama["gpu"], "NVIDIA RTX PRO 4500");
    assert_eq!(llama["location"], "US-TX-3");

    assert_eq!(profile(&catalog, "qwen-vllm")["engine"], "vLLM");
    assert_eq!(profile(&catalog, "qwen-strata")["engine"], "Strata");

    let status_output = run_json_command(LLM_BIN, root, &["status", "--profile", "@root"]);
    let status = json_output(&status_output);
    assert_no_secrets(&output_text(&status_output), &secrets);
    assert_json_has_no_secret_keys(&status);
    assert_eq!(status["protocol"], 1);
    assert_eq!(status["plugin"], "runpod.llm");
    assert_eq!(status["profile"], "@root");
    assert_eq!(status["mode"], "offline");
    assert_eq!(status["status"], "configured");
    assert_eq!(status["engine"], "Ollama");
    assert_eq!(status["pod_name"], "root-pod");
    assert_eq!(status["volume_name"], "root-volume");
    assert_eq!(status["gpu"], "NVIDIA RTX 4090");
    assert_eq!(status["location"], "EU-RO-1");

    let llama_status = json_output(&run_json_command(
        LLM_BIN,
        root,
        &["status", "--profile", "llama-local"],
    ));
    assert_eq!(llama_status["profile"], "llama-local");
    assert_eq!(llama_status["engine"], "llama.cpp");
    assert_eq!(llama_status["status"], "configured");

    let describe_output = run_json_command(LLM_BIN, root, &["describe"]);
    let describe = json_output(&describe_output);
    assert_no_secrets(&output_text(&describe_output), &secrets);
    assert_eq!(describe["protocol"], 1);
    assert_eq!(describe["plugin"], "runpod.llm");
    assert_eq!(describe["name"], "LLM Profile");
    let capabilities = describe["capabilities"]
        .as_array()
        .expect("capabilities must be an array");
    for expected in ["profiles.list", "status", "doctor"] {
        assert!(
            capabilities.iter().any(|capability| capability == expected),
            "missing capability {expected}"
        );
    }

    let doctor_output = run_json_command(LLM_BIN, root, &["doctor"]);
    let doctor = json_output(&doctor_output);
    assert_no_secrets(&output_text(&doctor_output), &secrets);
    assert_json_has_no_secret_keys(&doctor);
    assert_eq!(doctor["protocol"], 1);
    assert_eq!(doctor["plugin"], "runpod.llm");
    assert_eq!(doctor["ok"], true);
    assert_eq!(doctor["profiles"], 4);
    assert_eq!(doctor["active"], "llama-local");
    assert_eq!(doctor["issues"].as_array().map(Vec::len), Some(0));

    let human_output = run_human_command(LLM_BIN, root, &["profiles", "list"]);
    assert!(
        human_output.status.success(),
        "human profiles list failed:\n{}",
        output_text(&human_output)
    );
    let human_text = output_text(&human_output);
    assert!(human_text.contains("@root"));
    assert!(human_text.contains("llama-local"));
    assert_no_secrets(&human_text, &secrets);

    // Global flags must work after the subcommand as well as before it.
    let trailing_globals = run_raw(
        LLM_BIN,
        &[
            OsString::from("profiles"),
            OsString::from("list"),
            OsString::from("--root"),
            root.as_os_str().to_os_string(),
            OsString::from("--json"),
        ],
    );
    assert_eq!(json_output(&trailing_globals), catalog);
}

#[test]
fn comfyui_profiles_list_status_describe_and_doctor_offline() {
    let temp = TempDir::new("comfy root with spaces");
    let root = temp.path();

    // A ComfyUI root only discovers conf/<id>/config.env profiles.
    write_file(
        &root.join("config.env"),
        "POD_NAME=\"ignored-root\"\nOLLAMA_PULL_MODELS=\"qwen\"\n",
    );
    write_file(
        &root.join("conf/4090/config.env"),
        concat!(
            "POD_NAME=\"comfyui-prebuilt\"\n",
            "GPU_ID=\"NVIDIA GeForce RTX 4090\"\n",
            "VOLUME_NAME=\"comfyui-volume\"\n",
            "DATA_CENTER_ID=\"EU-RO-1\"\n",
            "COMFYUI_PORT=8188\n",
            "RUNPOD_API_KEY=\"rpa_comfy_secret_value\"\n",
            "WEBHOOK_SECRET=\"comfy_webhook_secret_value\"\n",
        ),
    );
    write_file(
        &root.join("conf/rtxpro6000/config.env"),
        concat!(
            "POD_NAME=\"comfyui-rtxpro\"\n",
            "GPU_ID=\"NVIDIA RTX PRO 6000 Blackwell\"\n",
            "VOLUME_NAME=\"comfyui-volume\"\n",
            "DATA_CENTER_ID=\"EU-RO-1\"\n",
            "COMFYUI_PORT=8188\n",
        ),
    );
    write_file(&root.join(".active-conf"), "conf/4090/config.env\n");

    let secrets = ["rpa_comfy_secret_value", "comfy_webhook_secret_value"];

    let list_output = run_json_command(COMFY_BIN, root, &["profiles", "list"]);
    let catalog = json_output(&list_output);
    assert_no_secrets(&output_text(&list_output), &secrets);
    assert_json_has_no_secret_keys(&catalog);
    assert_eq!(catalog["protocol"], 1);
    assert_eq!(catalog["plugin"], "runpod.comfyui");
    assert_eq!(catalog["active"], "4090");
    let ids = profile_ids(&catalog);
    assert_eq!(ids, vec!["4090", "rtxpro6000"]);
    assert!(!ids.contains(&"@root"));

    let active = profile(&catalog, "4090");
    assert_eq!(active["engine"], "ComfyUI");
    assert_eq!(active["pod_name"], "comfyui-prebuilt");
    assert_eq!(active["volume_name"], "comfyui-volume");
    assert_eq!(active["gpu"], "NVIDIA GeForce RTX 4090");
    assert_eq!(active["location"], "EU-RO-1");

    let status_output = run_json_command(COMFY_BIN, root, &["status", "--profile", "4090"]);
    let status = json_output(&status_output);
    assert_no_secrets(&output_text(&status_output), &secrets);
    assert_json_has_no_secret_keys(&status);
    assert_eq!(status["protocol"], 1);
    assert_eq!(status["plugin"], "runpod.comfyui");
    assert_eq!(status["profile"], "4090");
    assert_eq!(status["mode"], "offline");
    assert_eq!(status["status"], "configured");
    assert_eq!(status["engine"], "ComfyUI");
    assert_eq!(status["pod_name"], "comfyui-prebuilt");
    assert_eq!(status["volume_name"], "comfyui-volume");
    assert_eq!(status["gpu"], "NVIDIA GeForce RTX 4090");
    assert_eq!(status["location"], "EU-RO-1");

    let describe_output = run_json_command(COMFY_BIN, root, &["describe"]);
    let describe = json_output(&describe_output);
    assert_no_secrets(&output_text(&describe_output), &secrets);
    assert_eq!(describe["protocol"], 1);
    assert_eq!(describe["plugin"], "runpod.comfyui");
    assert_eq!(describe["name"], "ComfyUI Profile");
    let capabilities = describe["capabilities"]
        .as_array()
        .expect("capabilities must be an array");
    for expected in ["profiles.list", "status", "doctor"] {
        assert!(
            capabilities.iter().any(|capability| capability == expected),
            "missing capability {expected}"
        );
    }

    let doctor_output = run_json_command(COMFY_BIN, root, &["doctor"]);
    let doctor = json_output(&doctor_output);
    assert_no_secrets(&output_text(&doctor_output), &secrets);
    assert_eq!(doctor["protocol"], 1);
    assert_eq!(doctor["plugin"], "runpod.comfyui");
    assert_eq!(doctor["ok"], true);
    assert_eq!(doctor["profiles"], 2);
    assert_eq!(doctor["active"], "4090");
    assert_eq!(doctor["issues"].as_array().map(Vec::len), Some(0));

    let human_status = run_human_command(COMFY_BIN, root, &["status", "--profile", "4090"]);
    assert!(
        human_status.status.success(),
        "human status failed:\n{}",
        output_text(&human_status)
    );
    let human_text = output_text(&human_status);
    assert!(human_text.contains("comfyui-prebuilt"));
    assert!(human_text.contains("ComfyUI"));
    assert_no_secrets(&human_text, &secrets);
}

#[test]
fn crlf_config_and_active_file_do_not_leak_carriage_returns() {
    let llm_temp = TempDir::new("crlf-llm");
    let llm_root = llm_temp.path();
    write_file(
        &llm_root.join("config.env"),
        concat!(
            "# root config\r\n",
            "POD_NAME=\"root crlf pod\"\r\n",
            "VOLUME_NAME='root crlf volume'\r\n",
            "GPU_ID=\"NVIDIA RTX 4090\"\r\n",
            "DATA_CENTER_ID=\"EU-RO-1\"\r\n",
            "OLLAMA_PULL_MODELS=\"qwen3.8:27b\" # trailing comment\r\n",
        ),
    );
    write_file(
        &llm_root.join("conf/crlf-profile/config.env"),
        concat!(
            "\u{feff}# comment with CRLF\r\n",
            "POD_NAME=\"crlf pod\" # comment\r\n",
            "VOLUME_NAME=\"crlf volume\"\r\n",
            "GPU_ID=\"NVIDIA RTX PRO 4500\"\r\n",
            "DATA_CENTER_ID=\"US-KS-2\"\r\n",
            "LLAMACPP_PORT=8080\r\n",
        ),
    );
    write_file(
        &llm_root.join(".active-conf"),
        "conf/crlf-profile/config.env\r\n",
    );

    let llm_output = run_json_command(LLM_BIN, llm_root, &["profiles", "list"]);
    let llm_catalog = json_output(&llm_output);
    assert_eq!(llm_catalog["active"], "crlf-profile");
    assert_eq!(profile_ids(&llm_catalog), vec!["crlf-profile", "@root"]);

    let crlf = profile(&llm_catalog, "crlf-profile");
    assert_eq!(crlf["engine"], "llama.cpp");
    assert_eq!(crlf["pod_name"], "crlf pod");
    assert_eq!(crlf["volume_name"], "crlf volume");
    assert_eq!(crlf["gpu"], "NVIDIA RTX PRO 4500");
    assert_eq!(crlf["location"], "US-KS-2");

    let root_profile = profile(&llm_catalog, "@root");
    assert_eq!(root_profile["engine"], "Ollama");
    assert_eq!(root_profile["pod_name"], "root crlf pod");
    assert_eq!(root_profile["volume_name"], "root crlf volume");

    for output in [
        llm_output.clone(),
        run_json_command(LLM_BIN, llm_root, &["status", "--profile", "crlf-profile"]),
        run_json_command(LLM_BIN, llm_root, &["status", "--profile", "@root"]),
        run_json_command(LLM_BIN, llm_root, &["doctor"]),
    ] {
        let stdout = String::from_utf8(output.stdout).expect("stdout must be UTF-8");
        assert!(
            !stdout.contains('\r'),
            "JSON output contains a carriage return:\n{stdout}"
        );
        let parsed: Value = serde_json::from_str(&stdout).expect("valid JSON");
        match parsed.get("profiles").and_then(Value::as_array) {
            Some(profiles) => {
                for profile in profiles {
                    for key in ["id", "engine", "pod_name", "volume_name", "gpu", "location"] {
                        if let Some(value) = profile.get(key).and_then(Value::as_str) {
                            assert!(!value.contains('\r'), "{key} contains CR: {value:?}");
                        }
                    }
                }
            }
            None => {
                for key in [
                    "profile",
                    "engine",
                    "pod_name",
                    "volume_name",
                    "gpu",
                    "location",
                ] {
                    if let Some(value) = parsed.get(key).and_then(Value::as_str) {
                        assert!(!value.contains('\r'), "{key} contains CR: {value:?}");
                    }
                }
            }
        }
    }

    let comfy_temp = TempDir::new("crlf-comfy");
    let comfy_root = comfy_temp.path();
    write_file(
        &comfy_root.join("conf/4090/config.env"),
        concat!(
            "POD_NAME=\"comfy crlf pod\"\r\n",
            "VOLUME_NAME=\"comfy crlf volume\"\r\n",
            "GPU_ID=\"NVIDIA GeForce RTX 4090\"\r\n",
            "DATA_CENTER_ID=\"EU-RO-1\"\r\n",
            "COMFYUI_PORT=8188\r\n",
        ),
    );
    write_file(&comfy_root.join(".active-conf"), "4090\r\n");

    let comfy_catalog = json_output(&run_json_command(
        COMFY_BIN,
        comfy_root,
        &["profiles", "list"],
    ));
    assert_eq!(comfy_catalog["active"], "4090");
    let comfy = profile(&comfy_catalog, "4090");
    assert_eq!(comfy["engine"], "ComfyUI");
    assert_eq!(comfy["pod_name"], "comfy crlf pod");
    assert_eq!(comfy["volume_name"], "comfy crlf volume");
    assert_eq!(comfy["gpu"], "NVIDIA GeForce RTX 4090");
    assert_eq!(comfy["location"], "EU-RO-1");
    assert!(!comfy_catalog.to_string().contains('\r'));
}

#[test]
fn paths_with_spaces_and_unicode_are_supported() {
    let temp = TempDir::new("path-root");
    let root = temp
        .path()
        .join("Projekt Ordner mit Ümlauten und Leerzeichen");
    fs::create_dir_all(&root).expect("create nested root with spaces and unicode");

    write_file(
        &root.join("config.env"),
        concat!(
            "POD_NAME=\"root space pod\"\n",
            "VOLUME_NAME=\"root space volume\"\n",
            "GPU_ID=\"NVIDIA RTX 4090\"\n",
            "DATA_CENTER_ID=\"EU-RO-1\"\n",
            "OLLAMA_PULL_MODELS=\"qwen\"\n",
        ),
    );
    write_file(
        &root.join("conf/llama-local/config.env"),
        concat!(
            "POD_NAME=\"space pod\"\n",
            "VOLUME_NAME=\"space volume\"\n",
            "GPU_ID=\"NVIDIA RTX PRO 4500\"\n",
            "DATA_CENTER_ID=\"EU-RO-1\"\n",
            "LLAMACPP_PORT=8080\n",
        ),
    );
    write_file(&root.join(".active-conf"), "llama-local\r\n");

    let catalog_output = run_json_command(LLM_BIN, &root, &["profiles", "list"]);
    let catalog = json_output(&catalog_output);
    assert_eq!(catalog["plugin"], "runpod.llm");
    assert_eq!(catalog["active"], "llama-local");
    assert_eq!(profile_ids(&catalog), vec!["llama-local", "@root"]);
    assert_eq!(profile(&catalog, "@root")["pod_name"], "root space pod");
    assert_eq!(profile(&catalog, "llama-local")["pod_name"], "space pod");

    let status = json_output(&run_json_command(
        LLM_BIN,
        &root,
        &["status", "--profile", "llama-local"],
    ));
    assert_eq!(status["profile"], "llama-local");
    assert_eq!(status["pod_name"], "space pod");
    assert_eq!(status["engine"], "llama.cpp");

    let doctor = json_output(&run_json_command(LLM_BIN, &root, &["doctor"]));
    assert_eq!(doctor["ok"], true);
    assert_eq!(doctor["profiles"], 2);
    assert_eq!(doctor["active"], "llama-local");

    let comfy_root = temp.path().join("Comfy UI Pfad mit Leerzeichen");
    write_file(
        &comfy_root.join("conf/4090/config.env"),
        concat!(
            "POD_NAME=\"comfy space pod\"\n",
            "VOLUME_NAME=\"comfy space volume\"\n",
            "GPU_ID=\"NVIDIA GeForce RTX 4090\"\n",
            "DATA_CENTER_ID=\"EU-RO-1\"\n",
            "COMFYUI_PORT=8188\n",
        ),
    );
    write_file(&comfy_root.join(".active-conf"), "4090\n");
    let comfy_catalog = json_output(&run_json_command(
        COMFY_BIN,
        &comfy_root,
        &["profiles", "list"],
    ));
    assert_eq!(comfy_catalog["plugin"], "runpod.comfyui");
    assert_eq!(comfy_catalog["active"], "4090");
    assert_eq!(
        profile(&comfy_catalog, "4090")["pod_name"],
        "comfy space pod"
    );
}

#[test]
fn shell_syntax_in_profile_configs_is_not_executed() {
    let temp = TempDir::new("no-shell");
    let root = temp.path();
    let marker_one = root.join("marker-one");
    let marker_two = root.join("marker-two");
    let marker_three = root.join("marker-three");
    let marker_four = root.join("marker-four");

    write_file(
        &root.join("config.env"),
        &format!(
            concat!(
                "POD_NAME=\"safe root pod\"\n",
                "VOLUME_NAME=\"$(touch {m1})\"\n",
                "GPU_ID=\"$(printf pwned > {m2})\"\n",
                "DATA_CENTER_ID=\"EU-RO-1\" # $(touch {m3})\n",
                "OLLAMA_PULL_MODELS=\"qwen\"\n",
                "touch {m3}\n",
            ),
            m1 = shell_quote(&marker_one),
            m2 = shell_quote(&marker_two),
            m3 = shell_quote(&marker_three),
        ),
    );
    write_file(
        &root.join("conf/shell-test/config.env"),
        &format!(
            concat!(
                "POD_NAME=\"safe conf pod\"\n",
                "VOLUME_NAME=`touch {m4}`\n",
                "GPU_ID=\"NVIDIA RTX 4090\"\n",
                "DATA_CENTER_ID=\"EU-RO-1\"\n",
                "LLAMACPP_PORT=8080\n",
                "printf executed > {m4}\n",
            ),
            m4 = shell_quote(&marker_four),
        ),
    );
    write_file(&root.join(".active-conf"), "conf/shell-test/config.env\n");

    for args in [
        vec!["describe"],
        vec!["doctor"],
        vec!["profiles", "list"],
        vec!["status", "--profile", "shell-test"],
        vec!["status", "--profile", "@root"],
    ] {
        let output = run_json_command(LLM_BIN, root, &args);
        assert!(
            output.status.success(),
            "command {args:?} failed:\n{}",
            output_text(&output)
        );
    }
    let human = run_human_command(LLM_BIN, root, &["profiles", "list"]);
    assert!(
        human.status.success(),
        "human command failed:\n{}",
        output_text(&human)
    );

    for marker in [&marker_one, &marker_two, &marker_three, &marker_four] {
        assert!(
            !marker.exists(),
            "shell syntax in config.env was executed and created {}",
            marker.display()
        );
    }
}

#[test]
fn secret_fields_are_not_exposed_in_json_or_human_output() {
    let temp = TempDir::new("secrets");
    let root = temp.path();
    let secret_values = [
        "rpa_very_private_root_value",
        "hf_very_private_root_value",
        "sk_very_private_profile_value",
        "vllm_very_private_token",
        "strata_very_private_token",
        "db_very_private_password",
        "webhook_very_private_secret",
    ];

    write_file(
        &root.join("config.env"),
        concat!(
            "POD_NAME=\"root-secret-pod\"\n",
            "VOLUME_NAME=\"root-secret-volume\"\n",
            "GPU_ID=\"NVIDIA RTX 4090\"\n",
            "DATA_CENTER_ID=\"EU-RO-1\"\n",
            "OLLAMA_PULL_MODELS=\"qwen\"\n",
            "RUNPOD_API_KEY=\"rpa_very_private_root_value\"\n",
            "HF_TOKEN=\"hf_very_private_root_value\"\n",
        ),
    );
    write_file(
        &root.join("conf/private/config.env"),
        concat!(
            "POD_NAME=\"private-pod\"\n",
            "VOLUME_NAME=\"private-volume\"\n",
            "GPU_ID=\"NVIDIA RTX PRO 6000\"\n",
            "DATA_CENTER_ID=\"EU-RO-1\"\n",
            "VLLM_PORT=8000\n",
            "OPENCODE_API_KEY=\"sk_very_private_profile_value\"\n",
            "VLLM_API_KEY=\"vllm_very_private_token\"\n",
            "STRATA_API_TOKEN=\"strata_very_private_token\"\n",
            "DB_PASSWORD=\"db_very_private_password\"\n",
            "WEBHOOK_SECRET=\"webhook_very_private_secret\"\n",
            "RUNPOD_API_KEY=\"rpa_very_private_root_value\"\n",
        ),
    );
    write_file(&root.join(".active-conf"), "private\n");

    let invocations: Vec<Vec<&str>> = vec![
        vec!["describe"],
        vec!["doctor"],
        vec!["profiles", "list"],
        vec!["status", "--profile", "private"],
        vec!["status", "--profile", "@root"],
    ];

    let catalog_output = run_json_command(LLM_BIN, root, &["profiles", "list"]);
    let catalog = json_output(&catalog_output);
    assert_json_has_no_secret_keys(&catalog);
    assert_eq!(catalog["active"], "private");
    assert_eq!(profile(&catalog, "private")["engine"], "vLLM");
    assert_eq!(profile(&catalog, "private")["pod_name"], "private-pod");
    assert_eq!(profile(&catalog, "@root")["engine"], "Ollama");
    assert_eq!(profile(&catalog, "@root")["pod_name"], "root-secret-pod");

    for args in &invocations {
        let json = run_json_command(LLM_BIN, root, args);
        let text = output_text(&json);
        assert_no_secrets(&text, &secret_values);
        assert_json_has_no_secret_keys(&json_output(&json));

        let human = run_human_command(LLM_BIN, root, args);
        assert!(
            human.status.success(),
            "human invocation {args:?} failed:\n{}",
            output_text(&human)
        );
        assert_no_secrets(&output_text(&human), &secret_values);
    }
}

#[test]
fn missing_profile_fails_for_both_clis() {
    let temp = TempDir::new("missing-profile");
    let llm_root = temp.path().join("llm");
    write_file(
        &llm_root.join("conf/existing/config.env"),
        "POD_NAME=\"pod\"\nOLLAMA_PULL_MODELS=\"qwen\"\n",
    );
    let comfy_root = temp.path().join("comfy");
    write_file(
        &comfy_root.join("conf/4090/config.env"),
        "POD_NAME=\"comfy-pod\"\nCOMFYUI_PORT=8188\n",
    );

    for (bin, root) in [(LLM_BIN, &llm_root), (COMFY_BIN, &comfy_root)] {
        let output = run_json_command(bin, root, &["status", "--profile", "missing-profile"]);
        assert!(
            !output.status.success(),
            "missing profile unexpectedly succeeded for {bin}:\n{}",
            output_text(&output)
        );
        let combined = format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let lower = combined.to_ascii_lowercase();
        assert!(
            lower.contains("missing-profile") && lower.contains("not found"),
            "unexpected missing-profile error for {bin}:\n{combined}"
        );
    }
}
