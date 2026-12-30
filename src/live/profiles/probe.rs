//! Native read-only profile diagnostics. Never execute project configuration.
use super::actions::{Failure, PodState, ProfileStatus, TotalState, TunnelState, VolumeState};
use crate::domain::PodStatus;
use runpod_cockpit::runpod::{Snapshot, proxy_endpoint};
use runpod_plugin_api::{Kind, Profile};
use std::{path::Path, time::Duration};

fn field<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().find_map(|line| {
        let (name, value) = line.trim().split_once('=')?;
        (name.trim().trim_start_matches("export ") == key)
            .then(|| value.trim().trim_matches(['"', '\'']))
    })
}

fn local_port(config: &str) -> Option<u16> {
    let base = ["STRATA", "LLAMACPP", "VLLM"]
        .into_iter()
        .find_map(|engine| {
            field(config, &format!("{engine}_OPENCODE_BASEURL")).filter(|v| !v.is_empty())
        })?;
    let (host, number) = base.trim_end_matches('/').rsplit_once(':')?;
    let local = number.parse::<u16>().ok()?;
    (matches!(
        host,
        "http://127.0.0.1" | "http://localhost" | "http://[::1]"
    ) && local != 0)
        .then_some(local)
}

fn port(config: &str, info: &str, pod: &str) -> Option<u16> {
    let local = local_port(config)?;
    if let Some(remote) = field(info, "REMOTE_PORT")
        && remote.parse::<u16>().ok()? != endpoint(Kind::Llm, config).0
    {
        return None;
    }
    (field(info, "POD_ID")? == pod && local == field(info, "LOCAL_PORT")?.parse::<u16>().ok()?)
        .then_some(local)
}

fn config(root: &Path, profile: &str) -> Option<String> {
    let dir = if profile == "@root" {
        root.to_owned()
    } else {
        root.join("conf").join(profile)
    };
    std::fs::read_to_string(dir.join("config.env")).ok()
}

fn endpoint(kind: Kind, config: &str) -> (u16, &'static str) {
    if kind == Kind::Comfyui {
        return (
            field(config, "COMFYUI_PORT")
                .and_then(|v| v.parse().ok())
                .unwrap_or(8188),
            "/system_stats",
        );
    }
    for (key, path) in [
        ("STRATA_PORT", "/v1/models"),
        ("LLAMACPP_PORT", "/health"),
        ("VLLM_PORT", "/v1/models"),
    ] {
        if let Some(port) = field(config, key).and_then(|v| v.parse().ok()) {
            return (port, path);
        }
    }
    (
        field(config, "OLLAMA_PORT")
            .and_then(|v| v.parse().ok())
            .unwrap_or(11434),
        "/api/tags",
    )
}

pub(crate) async fn inspect(
    snapshot: &Snapshot,
    kind: Kind,
    profile: &Profile,
    root: &Path,
) -> Result<ProfileStatus, Failure> {
    let name = profile.pod_name.as_deref().ok_or(Failure::Status)?;
    let mut matches = snapshot
        .pods
        .as_ref()
        .map_err(|e| Failure::Api(*e))?
        .iter()
        .filter(|p| p.name == name && PodStatus::of(p).is_active());
    let Some(pod) = matches.next() else {
        return Ok(ProfileStatus {
            pod: PodState::Stopped,
            total: TotalState::NotReady,
            ..Default::default()
        });
    };
    if matches.next().is_some() {
        return Err(Failure::Status);
    }
    let volume = if let Some(name) = &profile.volume_name {
        let volumes = snapshot.volumes.as_ref().map_err(|e| Failure::Api(*e))?;
        if !volumes
            .iter()
            .any(|v| v.name == *name && pod.uses_volume(&v.id))
        {
            return Err(Failure::Status);
        }
        VolumeState::Ready
    } else {
        VolumeState::Unknown
    };
    if PodStatus::of(pod) != PodStatus::Running
        || pod.runtime.as_ref().is_some_and(|r| r.uptime == Some(0))
    {
        return Ok(ProfileStatus {
            volume,
            pod: PodState::Starting,
            total: TotalState::NotReady,
            ..Default::default()
        });
    }
    let config = config(root, &profile.id).ok_or(Failure::Status)?;
    let (remote, path) = endpoint(kind, &config);
    let tunnel = if kind == Kind::Llm && local_port(&config).is_some() {
        if tunnel_ok(root, &config, &pod.id).await == Some(true) {
            TunnelState::Ready
        } else {
            TunnelState::Missing
        }
    } else {
        TunnelState::NotRequired
    };
    // Only probe the public service when a working local tunnel cannot confirm it.
    let api = if tunnel == TunnelState::Ready {
        true
    } else {
        let url = proxy_endpoint(&pod.id, remote).ok_or(Failure::Status)?;
        reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(4))
            .build()
            .map_err(|_| Failure::Status)?
            .get(format!("{url}{path}"))
            .send()
            .await
            .is_ok_and(|r| r.status().is_success())
    };
    Ok(ProfileStatus {
        volume,
        pod: if api {
            PodState::Ready
        } else if pod
            .runtime
            .as_ref()
            .and_then(|r| r.uptime)
            .is_some_and(|u| u < 90)
        {
            PodState::Starting
        } else {
            PodState::RunningUnresponsive
        },
        tunnel,
        total: if api && tunnel != TunnelState::Missing {
            TotalState::Ready
        } else {
            TotalState::NotReady
        },
    })
}

pub(crate) async fn check(root: &Path, profile: &str, pod: &str) -> Option<bool> {
    let config = config(root, profile)?;
    tunnel_ok(root, &config, pod).await
}

async fn tunnel_ok(root: &Path, config: &str, pod: &str) -> Option<bool> {
    let info = std::fs::read_to_string(root.join(".tunnel/tunnel.info")).ok()?;
    let local = port(config, &info, pod)?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(2))
        .build()
        .ok()?;
    Some(
        client
            .get(format!("http://127.0.0.1:{local}/v1/models"))
            .send()
            .await
            .is_ok_and(|response| response.status().is_success()),
    )
}

#[cfg(test)]
mod tests;
