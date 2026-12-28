use super::*;
use std::{
    io::{Read, Write},
    net::TcpListener,
    time::{Duration, Instant},
};

fn profile(id: &str, pod: &str, volume: Option<&str>) -> Profile {
    Profile {
        id: id.into(),
        engine: "llm".into(),
        pod_name: Some(pod.into()),
        volume_name: volume.map(str::to_owned),
        gpu: None,
        location: None,
    }
}

fn pod(id: &str, name: &str, status: &str, volume: Option<&str>) -> serde_json::Value {
    let mounts = match volume {
        Some(volume) => serde_json::json!({
            "network": [{ "volumeId": volume, "path": "/workspace" }]
        }),
        None => serde_json::json!({}),
    };
    serde_json::json!({
        "id": id,
        "name": name,
        "status": status,
        "cost": 0.0,
        "mounts": mounts,
    })
}

fn volume(id: &str, name: &str) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "name": name,
        "type": "STANDARD",
        "size": 10,
        "dataCenter": "EU-CZ-1",
    })
}

fn snapshot(pods: serde_json::Value, volumes: serde_json::Value) -> Snapshot {
    Snapshot {
        pods: Ok(serde_json::from_value(pods).expect("synthetic pods")),
        volumes: Ok(serde_json::from_value(volumes).expect("synthetic volumes")),
        balance: Ok(0.0),
    }
}

#[tokio::test]
async fn inspect_reports_stopped_without_an_active_pod() {
    let profile = profile("test", "profile-pod", None);
    let empty = snapshot(serde_json::json!([]), serde_json::json!([]));
    let stopped = inspect(&empty, Kind::Llm, &profile, Path::new("/unused"))
        .await
        .unwrap();
    assert_eq!(stopped.pod, PodState::Stopped);
    assert_eq!(stopped.total, TotalState::NotReady);

    let exited = snapshot(
        serde_json::json!([pod("pod-1", "profile-pod", "EXITED", None)]),
        serde_json::json!([]),
    );
    let status = inspect(&exited, Kind::Llm, &profile, Path::new("/unused"))
        .await
        .unwrap();
    assert_eq!(status.pod, PodState::Stopped);
    assert_eq!(status.total, TotalState::NotReady);
}

#[tokio::test]
async fn inspect_reports_starting_before_reading_config_or_network() {
    let starting = snapshot(
        serde_json::json!([pod("pod-1", "profile-pod", "STARTING", None)]),
        serde_json::json!([]),
    );
    let status = inspect(
        &starting,
        Kind::Llm,
        &profile("test", "profile-pod", None),
        Path::new("/unused"),
    )
    .await
    .unwrap();
    assert_eq!(status.pod, PodState::Starting);
    assert_eq!(status.total, TotalState::NotReady);

    let mut warming = pod("pod-2", "profile-pod", "RUNNING", Some("vol-1"));
    warming["runtime"] = serde_json::json!({ "uptime": 0 });
    let starting = snapshot(
        serde_json::json!([warming]),
        serde_json::json!([volume("vol-1", "models")]),
    );
    let status = inspect(
        &starting,
        Kind::Llm,
        &profile("test", "profile-pod", Some("models")),
        Path::new("/unused"),
    )
    .await
    .unwrap();
    assert_eq!(status.volume, VolumeState::Ready);
    assert_eq!(status.pod, PodState::Starting);
    assert_eq!(status.total, TotalState::NotReady);
}

#[tokio::test]
async fn inspect_fails_closed_when_the_pod_does_not_use_the_profile_volume() {
    let snapshot = snapshot(
        serde_json::json!([pod("pod-1", "profile-pod", "RUNNING", Some("vol-other"))]),
        serde_json::json!([
            volume("vol-other", "other-models"),
            volume("vol-models", "models"),
        ]),
    );
    let result = inspect(
        &snapshot,
        Kind::Llm,
        &profile("test", "profile-pod", Some("models")),
        Path::new("/unused"),
    )
    .await;
    assert_eq!(result, Err(Failure::Status));
}

#[tokio::test]
async fn inspect_fails_closed_when_multiple_active_pods_match() {
    let snapshot = snapshot(
        serde_json::json!([
            pod("pod-1", "profile-pod", "RUNNING", None),
            pod("pod-2", "profile-pod", "STARTING", None),
        ]),
        serde_json::json!([]),
    );
    let result = inspect(
        &snapshot,
        Kind::Llm,
        &profile("test", "profile-pod", None),
        Path::new("/unused"),
    )
    .await;
    assert_eq!(result, Err(Failure::Status));
}

#[test]
fn endpoint_maps_engine_ports_to_health_paths() {
    assert_eq!(
        endpoint(Kind::Comfyui, "COMFYUI_PORT=9001\n"),
        (9001, "/system_stats")
    );
    assert_eq!(endpoint(Kind::Comfyui, ""), (8188, "/system_stats"));
    assert_eq!(
        endpoint(Kind::Llm, "LLAMACPP_PORT=8080\n"),
        (8080, "/health")
    );
    assert_eq!(
        endpoint(Kind::Llm, "OLLAMA_PORT=11435\n"),
        (11435, "/api/tags")
    );
    assert_eq!(endpoint(Kind::Llm, ""), (11434, "/api/tags"));
    assert_eq!(
        endpoint(Kind::Llm, "VLLM_PORT=8000\n"),
        (8000, "/v1/models")
    );
    assert_eq!(
        endpoint(Kind::Llm, "STRATA_PORT=8001\n"),
        (8001, "/v1/models")
    );
}

#[test]
fn port_rejects_mismatched_pod_port_or_remote_host_and_accepts_vllm_loopback() {
    let config = "VLLM_OPENCODE_BASEURL=\"http://127.0.0.1:8180\"";
    let info = "POD_ID=current\nLOCAL_PORT=8180";
    assert_eq!(port(config, info, "current"), Some(8180));
    assert_eq!(port(config, info, "other"), None);
    assert_eq!(
        port(config, "POD_ID=current\nLOCAL_PORT=8181", "current"),
        None
    );
    assert_eq!(
        port(&config.replace("127.0.0.1", "example.org"), info, "current"),
        None
    );
    assert_eq!(
        port(&config.replace("127.0.0.1", "192.0.2.1"), info, "current"),
        None
    );
    assert_eq!(
        port(&config.replace("127.0.0.1", "localhost"), info, "current"),
        Some(8180)
    );
    assert_eq!(
        port(&config.replace("127.0.0.1", "[::1]"), info, "current"),
        Some(8180)
    );
}

#[tokio::test]
async fn inspect_accepts_a_healthy_loopback_vllm_tunnel() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let local = listener.local_addr().expect("local address").port();
    listener
        .set_nonblocking(true)
        .expect("nonblocking listener");
    let server = std::thread::spawn(move || {
        // Generous: busy CI runners (Windows) may start the probe seconds later.
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                    let mut request = [0u8; 1024];
                    let _ = stream.read(&mut request);
                    let _ = stream.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    );
                    let _ = stream.flush();
                    return;
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    if Instant::now() >= deadline {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(_) => return,
            }
        }
    });

    let root = tempfile::tempdir().expect("temp project root");
    let profile_dir = root.path().join("conf").join("vllm");
    std::fs::create_dir_all(&profile_dir).expect("profile directory");
    std::fs::write(
        profile_dir.join("config.env"),
        format!("VLLM_OPENCODE_BASEURL=\"http://127.0.0.1:{local}\"\nVLLM_PORT=8000\n"),
    )
    .expect("config.env");
    let tunnel_dir = root.path().join(".tunnel");
    std::fs::create_dir_all(&tunnel_dir).expect("tunnel directory");
    std::fs::write(
        tunnel_dir.join("tunnel.info"),
        format!("POD_ID=pod-id\nLOCAL_PORT={local}\n"),
    )
    .expect("tunnel.info");

    let snapshot = snapshot(
        serde_json::json!([pod("pod-id", "profile-pod", "RUNNING", Some("vol-1"))]),
        serde_json::json!([volume("vol-1", "models")]),
    );
    let result = inspect(
        &snapshot,
        Kind::Llm,
        &profile("vllm", "profile-pod", Some("models")),
        root.path(),
    )
    .await;
    let _ = server.join();
    let status = result.expect("healthy loopback status");
    assert_eq!(status.volume, VolumeState::Ready);
    assert_eq!(status.pod, PodState::Ready);
    assert_eq!(status.tunnel, TunnelState::Ready);
    assert_eq!(status.total, TotalState::Ready);
}
