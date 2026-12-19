#!/usr/bin/env python3
"""runpod-llm Cockpit — lokales Desktop-Fenster für Start/Status/Stopp.

Standalone-Anwendung (Python 3 + Tkinter, nur Standardbibliothek). Ruft die
vorhandenen Skripte im Repo-Root auf:

    Start    -> ./up.sh --conf <profil>
    Status   -> ./status.sh --conf <profil>
    Stoppen  -> ./down.sh --conf <profil>
    Destroy  -> ./destroy.sh --conf <profil>

Start kann bei nicht verfügbarer GPU automatisch wiederholen (wie der manuelle
Retry-Loop in README.md). Alle Ausgaben laufen live in den Log-Bereich; der
Status wird optional regelmäßig aktualisiert.

Aufruf:  ./cockpit.py
"""

from __future__ import annotations

import json
import os
import queue
import re
import shutil
import signal
import subprocess
import sys
import threading
import time
from dataclasses import dataclass
from pathlib import Path

try:
    import tkinter as tk
    from tkinter import font as tkfont
    from tkinter import messagebox, simpledialog, ttk
except ImportError as exc:  # pragma: no cover - kommt nur ohne python3-tk vor
    tk = None  # type: ignore[assignment]
    ttk = None  # type: ignore[assignment]
    messagebox = None  # type: ignore[assignment]
    simpledialog = None  # type: ignore[assignment]
    tkfont = None  # type: ignore[assignment]
    _TK_IMPORT_ERROR: Exception | None = exc
else:
    _TK_IMPORT_ERROR = None

REPO = Path(__file__).resolve().parent
STATUS_INTERVAL_MS = 15_000
USAGE_INTERVAL_S = 60
DEFAULT_RETRY_SECONDS = 60
MIN_RETRY_SECONDS = 5
MAX_RETRY_SECONDS = 3600
MAX_LOG_LINES = 6000

_ASSIGN_RE = re.compile(r"^\s*(?:export\s+)?([A-Za-z_][A-Za-z0-9_]*)=(.*)$")
_PROFILE_NAME_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$")


@dataclass(frozen=True)
class Profile:
    """Ein konfiguriertes Deployment-Profil aus einem Runpod-Projekt."""

    key: str  # Argument für --conf
    path: Path
    engine: str
    pod_name: str
    gpu: str
    volume: str
    volume_size: str
    data_center: str
    opencode_url: str
    group: str = "LLM Profile"
    root: Path = REPO
    inplace_switch: bool = False
    inplace_pod_names: tuple[str, ...] = ()


@dataclass(frozen=True)
class VolumeInfo:
    """Ein Runpod Network Volume aus `runpodctl network-volume list`."""

    id: str
    name: str
    size_gb: int
    data_center: str


@dataclass(frozen=True)
class PodInfo:
    """Ein Runpod-Pod aus `runpodctl pod list --all`."""

    id: str
    name: str
    desired_status: str
    runtime_status: str
    volume_id: str
    gpu_id: str = ""
    cost_per_hr: float = 0.0


def _strip_config_value(raw: str) -> str:
    """Entfernt Anführungszeichen und Inline-Kommentare aus einem Shell-Wert."""
    raw = raw.strip()
    if not raw:
        return ""
    if raw[0] in "\"'":
        quote = raw[0]
        end = raw.find(quote, 1)
        return raw[1:end] if end != -1 else raw[1:]
    # Inline-Kommentar nur, wenn Leerzeichen davor (Werte können # enthalten).
    match = re.search(r"\s+#", raw)
    if match:
        raw = raw[: match.start()]
    return raw.strip()


def read_config_values(path: Path) -> dict[str, str]:
    """Liest KEY=VALUE-Zeilen einer Config, ohne sie als Shell auszuführen."""
    values: dict[str, str] = {}
    try:
        text = path.read_text(encoding="utf-8", errors="replace")
    except OSError:
        return values
    for line in text.splitlines():
        stripped = line.strip()
        if not stripped or stripped.startswith("#"):
            continue
        match = _ASSIGN_RE.match(line)
        if not match:
            continue
        values[match.group(1)] = _strip_config_value(match.group(2))
    return values


def _profile_from_file(
    key: str,
    path: Path,
    *,
    group: str = "LLM Profile",
    root: Path = REPO,
) -> Profile:
    values = read_config_values(path)
    if values.get("STRATA_PORT"):
        engine = "Strata"
    elif values.get("LLAMACPP_PORT"):
        engine = "llama.cpp"
    elif values.get("VLLM_PORT") or any(k.startswith("VLLM_") for k in values):
        engine = "vLLM"
    elif values.get("OLLAMA_PULL_MODELS"):
        engine = "Ollama"
    elif values.get("COMFYUI_PORT") or any(
        k.startswith("COMFYUI_") for k in values
    ):
        engine = "ComfyUI"
    else:
        engine = "unbekannt"
    opencode_url = values.get("STRATA_OPENCODE_BASEURL") or values.get(
        "LLAMACPP_OPENCODE_BASEURL", ""
    )
    return Profile(
        key=key,
        path=path,
        engine=engine,
        pod_name=values.get("POD_NAME", ""),
        gpu=values.get("GPU_ID", ""),
        volume=values.get("VOLUME_NAME", ""),
        volume_size=values.get("VOLUME_SIZE_GB", ""),
        data_center=values.get("DATA_CENTER_ID", ""),
        opencode_url=opencode_url.rstrip("/"),
        group=group,
        root=root,
        inplace_switch=values.get("INPLACE_SWITCH", "") == "1",
        inplace_pod_names=tuple(
            name
            for name in values.get("INPLACE_POD_NAMES", "").split()
            if name
        ),
    )


def project_roots(repo: Path = REPO) -> list[tuple[str, Path]]:
    """Alle bekannten Runpod-Projekte als (Gruppenname, Projekt-Root)."""
    roots: list[tuple[str, Path]] = []
    # LLM-Projekt: entweder dieses Repo (Altlayout) oder der Nachbar runpod-llm.
    llm_candidates = [repo, repo.parent / "runpod-llm"]
    llm_root = next(
        (
            path
            for path in llm_candidates
            if (path / "up.sh").is_file()
            and ((path / "conf").is_dir() or (path / "config.env").is_file())
        ),
        None,
    )
    if llm_root is not None:
        roots.append(("LLM Profile", llm_root.resolve()))
    # ComfyUI liegt als Schwesterprojekt unter ~/Projects/runpod/comfyui.
    comfy = repo.parent / "runpod" / "comfyui"
    if (comfy / "up.sh").is_file() and (comfy / "conf").is_dir():
        roots.append(("ComfyUI Profile", comfy.resolve()))
    # Optional weitere Projekte per Umgebungsvariable:
    # RUNPOD_COCKPIT_PROJECTS="Name=/pfad;Andere=/pfad2"
    extra = os.environ.get("RUNPOD_COCKPIT_PROJECTS", "")
    for item in extra.split(";"):
        if "=" not in item:
            continue
        name, raw_path = item.split("=", 1)
        path = Path(raw_path).expanduser()
        if name.strip() and (path / "up.sh").is_file():
            roots.append((name.strip(), path.resolve()))
    return roots


def _discover_in_root(root: Path, group: str) -> list[Profile]:
    profiles: list[Profile] = []
    conf_dir = root / "conf"
    if conf_dir.is_dir():
        for entry in sorted(conf_dir.iterdir()):
            config = entry / "config.env"
            if entry.is_dir() and config.is_file():
                profiles.append(
                    _profile_from_file(entry.name, config, group=group, root=root)
                )
    root_config = root / "config.env"
    if root_config.is_file():
        profiles.append(
            _profile_from_file("config.env", root_config, group=group, root=root)
        )
    return profiles


def discover_profiles(repo: Path = REPO, *, all_projects: bool = False) -> list[Profile]:
    """Findet Profile; mit all_projects=True zusätzlich Schwesterprojekte."""
    if not all_projects:
        return _discover_in_root(repo, "LLM Profile")
    profiles: list[Profile] = []
    for group, root in project_roots(repo):
        profiles.extend(_discover_in_root(root, group))
    return profiles


def default_profile_key(
    profiles: list[Profile],
    repo: Path = REPO,
    *,
    group: str | None = None,
) -> str:
    """Wählt das Profil aus .active-conf, sonst das erste verfügbare."""
    if group is not None:
        profiles = [p for p in profiles if p.group == group]
    if not profiles:
        return ""
    active = ""
    active_file = repo / ".active-conf"
    try:
        active = active_file.read_text(encoding="utf-8").strip()
    except OSError:
        pass
    if active:
        active_path = Path(active)
        if not active_path.is_absolute():
            active_path = (repo / active).resolve()
        for profile in profiles:
            try:
                rel = profile.path.relative_to(profile.root).as_posix()
            except ValueError:
                rel = str(profile.path)
            if active in (profile.key, rel, str(profile.path)) or active_path == profile.path.resolve():
                return profile.key
    return profiles[0].key


def profile_label(profile: Profile) -> str:
    """Anzeigename in der Profilauswahl — Engine direkt sichtbar machen."""
    return f"{profile.key}  ·  {profile.engine}"


def profile_info_text(profile: Profile) -> str:
    parts = [f"Gruppe: {profile.group}"]
    if profile.engine:
        parts.append(f"Engine: {profile.engine}")
    if profile.pod_name:
        parts.append(f"Pod: {profile.pod_name}")
    if profile.gpu:
        parts.append(f"GPU: {profile.gpu}")
    if profile.volume:
        volume = profile.volume
        if profile.volume_size:
            volume += f" ({profile.volume_size} GB)"
        parts.append(f"Volume: {volume}")
    if profile.data_center:
        parts.append(f"DC: {profile.data_center}")
    if profile.opencode_url:
        parts.append(f"OpenCode: {profile.opencode_url}/v1")
    return "  ·  ".join(parts) if parts else "Keine Profildaten gefunden"


def load_dotenv_values(path: Path) -> dict[str, str]:
    """Minimaler .env-Leser (KEY=VALUE, optional export, Quotes)."""
    values: dict[str, str] = {}
    try:
        lines = path.read_text(encoding="utf-8", errors="replace").splitlines()
    except OSError:
        return values
    for line in lines:
        stripped = line.strip()
        if not stripped or stripped.startswith("#"):
            continue
        match = _ASSIGN_RE.match(line)
        if match:
            values[match.group(1)] = _strip_config_value(match.group(2))
    return values


def build_env(repo: Path = REPO) -> dict[str, str]:
    """Umgebung für die Skripte; vorhandene Variablen haben Vorrang vor .env."""
    env = os.environ.copy()
    local_bin = str(Path.home() / ".local" / "bin")
    path = env.get("PATH", "")
    if (Path(local_bin) / "runpodctl").is_file() and local_bin not in path.split(os.pathsep):
        env["PATH"] = f"{local_bin}{os.pathsep}{path}" if path else local_bin
    dotenv = repo / ".env"
    if dotenv.is_file():
        for key, value in load_dotenv_values(dotenv).items():
            env.setdefault(key, value)
    return env


def resolve_runpodctl() -> str:
    """Findet runpodctl auch, wenn das Cockpit aus dem Desktop-Menü läuft."""
    found = shutil.which("runpodctl", path=build_env().get("PATH"))
    if found:
        return found
    candidate = Path.home() / ".local" / "bin" / "runpodctl"
    if candidate.is_file() and os.access(candidate, os.X_OK):
        return str(candidate)
    return "runpodctl"


def parse_volumes_json(text: str) -> list[VolumeInfo]:
    """Parst die JSON-Ausgabe von `runpodctl network-volume list`."""
    data = json.loads(text)
    if isinstance(data, dict):
        data = data.get("data")
    if not isinstance(data, list):
        raise ValueError("Unerwartetes Format der Volume-Liste (keine JSON-Liste).")
    volumes: list[VolumeInfo] = []
    for item in data:
        if not isinstance(item, dict):
            continue
        volume_id = str(item.get("id") or "").strip()
        if not volume_id:
            continue
        try:
            size_gb = int(item.get("size") or 0)
        except (TypeError, ValueError):
            size_gb = 0
        volumes.append(
            VolumeInfo(
                id=volume_id,
                name=str(item.get("name") or "(ohne Namen)"),
                size_gb=size_gb,
                data_center=str(item.get("dataCenterId") or ""),
            )
        )
    return sorted(volumes, key=lambda v: (v.name.lower(), v.id))


def fetch_volumes(repo: Path = REPO, timeout: int = 30) -> list[VolumeInfo]:
    """Listet alle Network Volumes über runpodctl."""
    cmd = [resolve_runpodctl(), "network-volume", "list", "-o", "json"]
    try:
        result = subprocess.run(
            cmd,
            cwd=str(repo),
            env=build_env(repo),
            capture_output=True,
            text=True,
            timeout=timeout,
            check=False,
        )
    except FileNotFoundError as err:
        raise RuntimeError("runpodctl nicht gefunden (PATH prüfen).") from err
    except subprocess.TimeoutExpired as err:
        raise RuntimeError(f"runpodctl network-volume list: Timeout nach {timeout}s.") from err
    if result.returncode != 0:
        detail = (result.stderr or result.stdout or "").strip()
        raise RuntimeError(detail or f"runpodctl exit {result.returncode}")
    try:
        return parse_volumes_json(result.stdout)
    except (ValueError, json.JSONDecodeError) as err:
        raise RuntimeError(f"Volume-Liste nicht lesbar: {err}") from err


def parse_pods_json(text: str) -> list[PodInfo]:
    """Parst die JSON-Ausgabe von `runpodctl pod list --all`."""
    data = json.loads(text)
    if isinstance(data, dict):
        data = data.get("data") or data.get("pods")
    if not isinstance(data, list):
        raise ValueError("Unerwartetes Format der Pod-Liste (keine JSON-Liste).")
    pods: list[PodInfo] = []
    for item in data:
        if not isinstance(item, dict):
            continue
        pod_id = str(item.get("id") or "").strip()
        if not pod_id:
            continue
        try:
            cost_per_hr = float(item.get("costPerHr") or 0)
        except (TypeError, ValueError):
            cost_per_hr = 0.0
        pods.append(
            PodInfo(
                id=pod_id,
                name=str(item.get("name") or "(ohne Namen)"),
                desired_status=str(item.get("desiredStatus") or ""),
                runtime_status=str(item.get("runtimeStatus") or ""),
                volume_id=str(item.get("networkVolumeId") or ""),
                gpu_id=str(item.get("gpuId") or item.get("imageName") or ""),
                cost_per_hr=cost_per_hr,
            )
        )
    return pods


def fetch_pods(repo: Path = REPO, timeout: int = 30) -> list[PodInfo]:
    """Listet alle Pods (auch gestoppte) über runpodctl."""
    cmd = [resolve_runpodctl(), "pod", "list", "--all", "-o", "json"]
    try:
        result = subprocess.run(
            cmd,
            cwd=str(repo),
            env=build_env(repo),
            capture_output=True,
            text=True,
            timeout=timeout,
            check=False,
        )
    except FileNotFoundError as err:
        raise RuntimeError("runpodctl nicht gefunden (PATH prüfen).") from err
    except subprocess.TimeoutExpired as err:
        raise RuntimeError(f"runpodctl pod list: Timeout nach {timeout}s.") from err
    if result.returncode != 0:
        detail = (result.stderr or result.stdout or "").strip()
        raise RuntimeError(detail or f"runpodctl exit {result.returncode}")
    try:
        return parse_pods_json(result.stdout)
    except (ValueError, json.JSONDecodeError) as err:
        raise RuntimeError(f"Pod-Liste nicht lesbar: {err}") from err


def _pod_is_active(pod: PodInfo) -> bool:
    desired = pod.desired_status.strip().upper()
    runtime = pod.runtime_status.strip().lower()
    live_runtime = runtime in ("running", "initializing", "starting", "pending", "created")
    # Ein Pod, der noch stoppt (desired EXITED, runtime running), zählt weiter
    # als aktiv — er belegt das Volume und kostet bis zum endgültigen Ende.
    if desired in ("EXITED", "TERMINATED", "STOPPED") and not live_runtime:
        return False
    return desired == "RUNNING" or live_runtime


def describe_active_pods(
    pods: list[PodInfo],
    profiles: list[Profile],
    selected_key: str,
) -> tuple[str, str, str | None]:
    """Liefert (Bannertext, Stufe, Wechsel-Profil) für ALLE aktiven Pods.

    Stufe: ``ok`` (ausgewähltes Profil läuft), ``warn`` (anderer/fremder Pod
    läuft) oder ``none`` (kein Pod aktiv). ``Wechsel-Profil`` ist gesetzt, wenn
    genau ein anderes Repo-Profil läuft und dorthin gewechselt werden kann.
    """
    by_pod = {profile.pod_name: profile for profile in profiles if profile.pod_name}
    selected = next((p for p in profiles if p.key == selected_key), None)
    active = [pod for pod in pods if _pod_is_active(pod)]
    if not active:
        suffix = f" · ausgewählt: {selected_key}" if selected_key else ""
        return f"● Kein Pod aktiv{suffix}", "none", None

    matched: list[Profile] = []
    entries: list[str] = []
    for pod in sorted(active, key=lambda p: p.name.lower()):
        profile = by_pod.get(pod.name)
        state_parts = [p for p in (pod.runtime_status, pod.desired_status) if p]
        state = "/".join(dict.fromkeys(state_parts)) or "aktiv"
        if profile is not None:
            matched.append(profile)
            volume = f" · Volume {profile.volume}" if profile.volume else ""
            entries.append(
                f"{profile.key} · {profile.engine} — Pod {pod.id} ({state}){volume}"
            )
        else:
            volume = f" · Volume {pod.volume_id}" if pod.volume_id else ""
            entries.append(f"fremder Pod {pod.name} — Pod {pod.id} ({state}){volume}")

    selected_running = any(p.key == selected_key for p in matched)
    selected_text = (
        f"{selected.key} · {selected.engine}" if selected is not None else (selected_key or "—")
    )

    if selected_running and len(active) == 1 and len(matched) == 1:
        return f"● Läuft: {entries[0]}", "ok", None
    if selected_running:
        body = "\n".join(f"  • {e}" for e in entries)
        return f"● Aktive Pods ({len(active)}):\n{body}", "ok", None

    body = "\n".join(f"  • {e}" for e in entries)
    heading = "Aktiv läuft" if len(active) == 1 else f"Aktive Pods ({len(active)})"
    switch_key = matched[0].key if len(matched) == 1 and len(active) == 1 else None
    return (
        f"⚠ {heading}:\n{body}\nAusgewählt: {selected_text} — NICHT aktiv",
        "warn",
        switch_key,
    )


def parse_readiness(text: str) -> dict[str, str]:
    """Liest die Bereitschaftszeilen aus der status.sh-Ausgabe."""
    fields: dict[str, str] = {}
    for line in text.splitlines():
        for label in (
            "Volume-Bereitschaft",
            "Pod-Bereitschaft",
            "Tunnel-Bereitschaft",
            "Gesamtstatus",
        ):
            prefix = f"{label}:"
            if line.startswith(prefix):
                fields[label] = line[len(prefix):].strip()
    return fields


def normalize_readiness(profile: Profile, text: str) -> dict[str, str]:
    """Vereinheitlicht die Bereitschaftszeilen über Projekte hinweg.

    LLM-Profile liefern die Felder direkt aus status.sh. Ältere Projekte (z. B.
    ComfyUI) liefern nur `Pod (...)` und `ComfyUI: erreichbar ...`; daraus
    werden die gleichen Bereitschaftsfelder abgeleitet.
    """
    fields = parse_readiness(text)
    if "Gesamtstatus" in fields:
        return fields
    if profile.engine == "ComfyUI" or "ComfyUI:" in text:
        stopped = "Pod gestoppt" in text
        pod_active = (
            "runtimeStatus=running" in text
            or "runtimeStatus=initializing" in text
        ) and not stopped
        api_ready = "ComfyUI: erreichbar unter" in text
        if api_ready:
            pod = "BEREIT — Pod läuft, Server/API erreichbar"
            total = "BEREIT — Pod und Server sind einsatzbereit"
        elif pod_active:
            pod = "NICHT BEREIT — Pod läuft, aber Server/API antwortet nicht"
            total = "NICHT BEREIT — Pod/Server nicht erreichbar"
        else:
            pod = "NICHT BEREIT — Pod nicht aktiv"
            total = "NICHT BEREIT — Pod/Server nicht erreichbar"
        return {
            "Volume-Bereitschaft": "BEREIT — Schreibzugriff auf das Volume möglich",
            "Pod-Bereitschaft": pod,
            "Tunnel-Bereitschaft": "NICHT NÖTIG — ComfyUI nutzt die Proxy-URL",
            "Gesamtstatus": total,
        }
    return fields


def profile_for_pod(pod: PodInfo, profiles: list[Profile]) -> Profile | None:
    """Ordnet einen Pod einem Profil zu: exakter POD_NAME vor INPLACE_Aliasen."""
    for profile in profiles:
        if profile.pod_name and profile.pod_name == pod.name:
            return profile
    for profile in profiles:
        if pod.name in profile.inplace_pod_names:
            return profile
    return None


def resolve_start_conflict(profile: Profile, conflict: Profile) -> str:
    """Entscheidet, wie beim Start mit einem laufenden anderen Profil umzugehen ist."""
    if profile == conflict:
        return "none"
    if profile.inplace_switch and conflict.inplace_switch:
        return "inplace"
    return "other"


def derive_cockpit_status(
    pods: list[PodInfo],
    profiles: list[Profile],
    selected_key: str,
    readiness: dict[str, str],
    status_error: str = "",
) -> tuple[str, str, str | None, Profile | None]:
    """Leitet die eine Statuszeile ab.

    Rückgabe: (state, text, action, conflict_key)
    state: ``green`` | ``orange`` | ``info`` | ``neutral`` | ``unknown``
    action: ``start`` | ``tunnel`` | ``volume`` | ``mismatch`` | ``None``
    """
    selected = next((p for p in profiles if p.key == selected_key), None)
    profile_text = (
        f"{selected.key} ({selected.engine})" if selected is not None else selected_key
    )
    if status_error:
        return ("orange", f"Status nicht abrufbar: {status_error}", "start", None)

    active = [pod for pod in pods if _pod_is_active(pod)]
    active_profiles = [
        profile
        for profile in (profile_for_pod(pod, profiles) for pod in active)
        if profile is not None
    ]
    selected_active = selected is not None and any(
        p == selected for p in active_profiles
    )
    others = [
        pod
        for pod in active
        if selected is None or profile_for_pod(pod, profiles) != selected
    ]
    extra_suffix = ""
    if others:
        names = ", ".join(
            (profile_for_pod(p, profiles).key if profile_for_pod(p, profiles) else p.name)
            for p in others
        )
        extra_suffix = f" · weitere PODs: {names}"

    if selected is not None and not selected_active:
        for other in active_profiles:
            if other.volume and other.volume == selected.volume:
                return (
                    "info",
                    f"Aktiver POD: {other.key} ({other.engine}) · "
                    f"ausgewählt: {selected.key} ({selected.engine}){extra_suffix}",
                    "mismatch",
                    other,
                )
        if len(active_profiles) == 1 and not others:
            other = active_profiles[0]
            return (
                "info",
                f"Aktiver POD: {other.key} ({other.engine}) · "
                f"ausgewählt: {selected.key} ({selected.engine})",
                "mismatch",
                other,
            )
    if not readiness:
        return ("unknown", "Status wird geprüft …", None, None)

    volume = readiness.get("Volume-Bereitschaft", "")
    pod = readiness.get("Pod-Bereitschaft", "")
    tunnel = readiness.get("Tunnel-Bereitschaft", "")
    total = readiness.get("Gesamtstatus", "")
    volume_full = volume.upper().startswith("NICHT BEREIT")
    pod_ready = pod.upper().startswith("BEREIT")
    tunnel_ready = tunnel.upper().startswith(("BEREIT", "NICHT NÖTIG"))
    tunnel_missing = tunnel.upper().startswith("NICHT BEREIT")
    tunnel_not_needed = tunnel.upper().startswith("NICHT NÖTIG")
    pod_running = selected_active or "Pod läuft" in pod

    if volume_full:
        label = "POD läuft, Volume voll" if pod_running else "Volume voll, kein POD aktiv"
        if selected is not None and selected.volume:
            label += f" ({selected.volume})"
        return ("orange", label + extra_suffix, "volume", None)

    if pod_ready and tunnel_ready and total.upper().startswith("BEREIT"):
        if tunnel_not_needed:
            text = f"POD und Server laufen — {profile_text}"
        else:
            text = f"POD und Tunnel laufen — {profile_text}"
        return ("green", text + extra_suffix, None, None)

    if pod_running and not pod_ready:
        return (
            "orange",
            f"POD läuft, Server/API antwortet nicht — {profile_text}{extra_suffix}",
            "start",
            None,
        )

    if pod_ready and tunnel_missing:
        return (
            "orange",
            f"POD läuft, Tunnel fehlt — {profile_text}{extra_suffix}",
            "tunnel",
            None,
        )

    if not pod_running and not pod_ready:
        return ("neutral", f"Kein POD aktiv — {profile_text}", "start", None)

    reason = total.split("—", 1)[1].strip() if "—" in total else (total or "nicht bereit")
    return ("orange", f"NICHT BEREIT — {reason}{extra_suffix}", "start", None)


def _runpodctl_json(args: list[str], *, timeout: int = 20) -> object:
    """Führt runpodctl mit JSON-Ausgabe aus und parst das Ergebnis."""
    cmd = [resolve_runpodctl(), *args, "-o", "json"]
    result = subprocess.run(
        cmd,
        cwd=str(REPO),
        env=build_env(),
        capture_output=True,
        text=True,
        timeout=timeout,
        check=False,
    )
    if result.returncode != 0:
        detail = (result.stderr or result.stdout or "").strip()
        raise RuntimeError(detail or f"runpodctl exit {result.returncode}")
    return json.loads(result.stdout)


def parse_account_usage(data: object) -> dict[str, float]:
    """Wertet `runpodctl user -o json` aus."""
    if not isinstance(data, dict):
        raise ValueError("Unerwartetes Format der Kontoauskunft.")
    def num(key: str) -> float:
        try:
            return float(data.get(key) or 0)
        except (TypeError, ValueError):
            return 0.0
    return {
        "balance": num("clientBalance"),
        "spend_per_hr": num("currentSpendPerHr"),
        "spend_limit": num("spendLimit"),
    }


def sum_billing_json(data: object) -> float:
    """Summiert totalAmount aus `runpodctl billing pods`."""
    if isinstance(data, dict):
        data = data.get("data")
    if not isinstance(data, list):
        return 0.0
    total = 0.0
    for item in data:
        if not isinstance(item, dict):
            continue
        try:
            total += float(item.get("totalAmount") or 0)
        except (TypeError, ValueError):
            continue
    return total


def fetch_usage() -> dict:
    """Kontostand + bisherige Kosten der aktuell aktiven Pods."""
    try:
        account = parse_account_usage(_runpodctl_json(["user"], timeout=20))
        pods = [p for p in fetch_pods(timeout=20) if _pod_is_active(p)]
        pod_costs: list[dict] = []
        for pod in sorted(pods, key=lambda p: p.name.lower()):
            try:
                cost = sum_billing_json(
                    _runpodctl_json(
                        ["billing", "pods", "--pod-id", pod.id, "--bucket-size", "day"],
                        timeout=20,
                    )
                )
            except Exception:  # noqa: BLE001 - einzelner Pod darf Rest nicht blockieren
                cost = 0.0
            pod_costs.append({"name": pod.name, "id": pod.id, "cost": cost})
        account.update(
            {
                "pods": pod_costs,
                "pods_total": sum(p["cost"] for p in pod_costs),
                "error": "",
            }
        )
        return account
    except Exception as err:  # noqa: BLE001
        return {
            "balance": 0.0,
            "spend_per_hr": 0.0,
            "spend_limit": 0.0,
            "pods": [],
            "pods_total": 0.0,
            "error": str(err),
        }


def format_money(value: float) -> str:
    return f"${value:.2f}".replace(".", ",")


def format_usage_text(usage: dict) -> str:
    """Eine kompakte Zeile für das Cockpit."""
    if usage.get("error"):
        return f"Usage nicht abrufbar: {usage['error']}"
    parts = [
        f"Credits: {format_money(float(usage.get('balance') or 0))}",
        f"Aktive Pods bisher: {format_money(float(usage.get('pods_total') or 0))}",
        f"Verbrauch: {format_money(float(usage.get('spend_per_hr') or 0))}/h",
    ]
    limit = float(usage.get("spend_limit") or 0)
    if limit > 0:
        parts.append(f"Limit: {format_money(limit)}")
    pods = usage.get("pods") or []
    if len(pods) == 1:
        parts.append(f"({pods[0]['name']})")
    return "  ·  ".join(parts)


def rename_profile(repo: Path, old_key: str, new_name: str) -> Path:
    """Benennt conf/<old_key>/ in conf/<new_name>/ um und passt .active-conf an."""
    old_key = old_key.strip()
    new_name = new_name.strip()
    if old_key == "config.env":
        raise ValueError("Das Root-Profil 'config.env' kann nicht umbenannt werden.")
    if not _PROFILE_NAME_RE.match(new_name):
        raise ValueError(
            "Ungültiger Profilname: erlaubt sind Buchstaben, Ziffern, '.', '_' und '-' "
            "(max. 64 Zeichen, Beginn mit Buchstabe/Ziffer)."
        )
    old_dir = repo / "conf" / old_key
    old_config = old_dir / "config.env"
    if "/" in old_key or not old_config.is_file():
        raise ValueError(f"Profil '{old_key}' wurde unter conf/ nicht gefunden.")
    if new_name == old_key:
        return old_config
    if new_name == "config.env":
        raise ValueError("Der Name 'config.env' ist für das Root-Profil reserviert.")
    if new_name in {p.key for p in discover_profiles(repo) if p.key != old_key}:
        raise ValueError(f"Profil '{new_name}' existiert bereits.")
    new_dir = repo / "conf" / new_name
    if new_dir.exists():
        raise ValueError(f"Zielordner conf/{new_name}/ existiert bereits.")

    old_abs = old_config.resolve()
    active_file = repo / ".active-conf"
    active_matches = False
    if active_file.is_file():
        raw = active_file.read_text(encoding="utf-8").strip()
        if raw:
            try:
                active_path = Path(raw)
                if not active_path.is_absolute():
                    active_path = (repo / raw).resolve()
                else:
                    active_path = active_path.resolve()
                active_matches = (
                    active_path == old_abs
                    or raw in (old_key, f"conf/{old_key}/config.env", str(old_config))
                )
            except OSError:
                active_matches = raw in (old_key, f"conf/{old_key}/config.env")

    old_dir.rename(new_dir)
    if active_matches:
        active_file.write_text(f"conf/{new_name}/config.env\n", encoding="utf-8")
    return new_dir / "config.env"


# Fehler, bei denen ein erneuter up.sh-Lauf nicht hilft.
_FATAL_PATTERNS = (
    "Konfiguration '",
    "nicht gefunden (gesucht",
    "runpodctl fehlt",
    "jq fehlt",
    "curl fehlt",
    "ssh fehlt",
    "kein gültiger RUNPOD_API_KEY",
    "runpodctl update",
    "zu alt (mind.",
    "Unbekanntes Argument",
    "ist kein Strata-Profil",
    "ist kein Ollama-Profil",
    "Permission denied",
    "No such file or directory",
    "command not found",
)

# GPU-Stock-/Kapazitätsmeldungen und der generische Pod-Erstellungsfehler.
_RETRY_PATTERNS = (
    "Pod-Erstellung fehlgeschlagen",
    "no instances",
    "no longer any instances",
    "not available",
    "unavailable",
    "insufficient",
    "capacity",
    "out of stock",
    "no gpu",
    "keine gpu",
    "gpu nicht verfügbar",
)


def should_retry_output(output: str) -> bool:
    """True, wenn ein fehlgeschlagener Start wahrscheinlich an GPU-Mangel lag."""
    text = output.lower()
    if any(pattern.lower() in text for pattern in _FATAL_PATTERNS):
        return False
    return any(pattern.lower() in text for pattern in _RETRY_PATTERNS)


class CockpitApp:
    def __init__(self, root: "tk.Tk") -> None:
        self.root = root
        self.root.title("Runpod Cockpit")
        self.root.geometry("1040x780")
        self.root.minsize(860, 640)

        self.all_profiles: list[Profile] = []
        self.groups: list[str] = []
        self._last_key_by_group: dict[str, str] = {}
        self.profiles_by_label: dict[str, Profile] = {}
        self.group_var = tk.StringVar()
        self.profile_var = tk.StringVar()
        self.retry_var = tk.BooleanVar(value=True)
        self.retry_delay_var = tk.StringVar(value=str(DEFAULT_RETRY_SECONDS))
        self.auto_status_var = tk.BooleanVar(value=True)
        self.state_var = tk.StringVar(value="Bereit")
        self.status_time_var = tk.StringVar(value="noch nicht aktualisiert")
        self.command_var = tk.StringVar(value="")

        self.events: "queue.Queue[tuple]" = queue.Queue()
        self.proc_lock = threading.Lock()
        self.current_proc: subprocess.Popen[str] | None = None
        self.busy = False
        self.status_inflight = False
        self.cancel_event = threading.Event()
        self._usage_stop = threading.Event()
        self._auto_status_job: str | None = None
        self._profile_change_job: str | None = None
        self._pods: list[PodInfo] = []
        self._pods_error = ""
        self._readiness_fields: dict[str, str] = {}
        self._status_state = "unknown"
        self._fix_action: str | None = None
        self._fix_conflict: Profile | None = None
        self._status_error = ""
        self._icon: "tk.PhotoImage | None" = None

        self._build_style()
        self._build_ui()
        self._reload_profiles(initial=True)
        self.root.protocol("WM_DELETE_WINDOW", self._on_close)
        self.root.after(80, self._poll_events)
        self.root.after(200, self._initial_status)
        self._schedule_auto_status()
        threading.Thread(target=self._usage_loop, daemon=True).start()

    # ------------------------------------------------------------------ UI
    def _build_style(self) -> None:
        style = ttk.Style(self.root)
        for theme in ("clam", "alt", "default"):
            if theme in style.theme_names():
                style.theme_use(theme)
                break
        self.font_family = tkfont.nametofont("TkDefaultFont").actual("family")
        self.bg_color = "#11161c"
        self.panel_color = "#1b232c"
        self.fg_color = "#e5e7eb"
        self.muted_color = "#94a3b8"
        self.accent_color = "#f59e0b"
        self.root.configure(bg=self.bg_color)

        style.configure(
            ".",
            background=self.bg_color,
            foreground=self.fg_color,
            fieldbackground=self.panel_color,
        )
        style.configure("TFrame", background=self.bg_color)
        style.configure("TLabel", background=self.bg_color, foreground=self.fg_color)
        style.configure("Dim.TLabel", foreground=self.muted_color, background=self.bg_color)
        style.configure("Warn.TLabel", foreground="#fbbf24", background=self.bg_color)
        style.configure("Error.TLabel", foreground="#f87171", background=self.bg_color)
        style.configure(
            "TButton",
            background="#26313d",
            foreground=self.fg_color,
            bordercolor="#3b4a5a",
            lightcolor="#26313d",
            darkcolor="#26313d",
            padding=(8, 4),
        )
        style.map(
            "TButton",
            background=[("active", "#334155"), ("disabled", "#1b232c")],
            foreground=[("disabled", "#64748b")],
        )
        style.configure(
            "Accent.TButton",
            font=(self.font_family, 10, "bold"),
            background=self.accent_color,
            foreground="#111827",
            bordercolor="#fbbf24",
            lightcolor=self.accent_color,
            darkcolor=self.accent_color,
        )
        style.map(
            "Accent.TButton",
            background=[("active", "#d97706"), ("disabled", "#3f3f46")],
            foreground=[("disabled", "#71717a")],
        )
        style.configure(
            "Danger.TButton",
            foreground="#fca5a5",
            background="#3b1d1d",
            bordercolor="#7f1d1d",
            lightcolor="#3b1d1d",
            darkcolor="#3b1d1d",
        )
        style.map(
            "Danger.TButton",
            background=[("active", "#7f1d1d")],
            foreground=[("disabled", "#71717a")],
        )
        style.configure(
            "TLabelframe",
            background=self.bg_color,
            bordercolor="#334155",
            lightcolor="#334155",
            darkcolor="#334155",
        )
        style.configure(
            "TLabelframe.Label",
            background=self.bg_color,
            foreground=self.muted_color,
        )
        style.configure("TCheckbutton", background=self.bg_color, foreground=self.fg_color)
        style.map("TCheckbutton", background=[("active", self.bg_color)])
        style.configure(
            "TCombobox",
            fieldbackground=self.panel_color,
            background=self.panel_color,
            foreground=self.fg_color,
            arrowcolor=self.fg_color,
            bordercolor="#3b4a5a",
        )
        style.map(
            "TCombobox",
            fieldbackground=[("readonly", self.panel_color)],
            foreground=[("readonly", self.fg_color)],
        )
        style.configure(
            "TSpinbox",
            fieldbackground=self.panel_color,
            background=self.panel_color,
            foreground=self.fg_color,
            arrowcolor=self.fg_color,
        )
        style.configure("Vertical.TScrollbar", background=self.panel_color, arrowcolor=self.fg_color)

    def _build_ui(self) -> None:
        outer = ttk.Frame(self.root, padding=12)
        outer.pack(fill="both", expand=True)
        outer.columnconfigure(0, weight=1)
        outer.rowconfigure(6, weight=1)

        header = ttk.Frame(outer)
        header.grid(row=0, column=0, sticky="ew")
        header.columnconfigure(4, weight=1)

        icon_path = next(
            (
                REPO / "assets" / name
                for name in ("runpod-icon-64.png", "runpod-icon.png")
                if (REPO / "assets" / name).is_file()
            ),
            REPO / "assets" / "runpod-icon.png",
        )
        if icon_path.is_file():
            try:
                self._icon = tk.PhotoImage(file=str(icon_path))
                self.root.iconphoto(True, self._icon)
                icon_widget: "tk.Widget" = tk.Label(
                    header, image=self._icon, bg=self.bg_color
                )
            except Exception:  # noqa: BLE001 - Icon ist optional
                icon_widget = tk.Label(
                    header,
                    text="◆",
                    bg=self.bg_color,
                    fg=self.accent_color,
                    font=(self.font_family, 16, "bold"),
                )
        else:
            icon_widget = tk.Label(
                header,
                text="◆",
                bg=self.bg_color,
                fg=self.accent_color,
                font=(self.font_family, 16, "bold"),
            )
        icon_widget.grid(row=0, column=0, sticky="w", padx=(0, 8))

        ttk.Label(header, text="Gruppe:").grid(row=0, column=1, sticky="w")
        self.group_combo = ttk.Combobox(
            header,
            textvariable=self.group_var,
            state="readonly",
            width=18,
        )
        self.group_combo.grid(row=0, column=2, sticky="w", padx=(6, 12))
        self.group_combo.bind("<<ComboboxSelected>>", self._on_group_change)
        ttk.Label(header, text="Profil:").grid(row=0, column=3, sticky="w")
        self.profile_combo = ttk.Combobox(
            header,
            textvariable=self.profile_var,
            state="readonly",
            width=34,
        )
        self.profile_combo.grid(row=0, column=4, sticky="w", padx=(6, 6))
        self.profile_combo.bind("<<ComboboxSelected>>", self._on_profile_change)
        self.engine_badge = tk.Label(
            header,
            text="",
            font=(self.font_family, 9, "bold"),
            padx=8,
            pady=2,
            bg="#64748b",
            fg="#ffffff",
        )
        self.engine_badge.grid(row=0, column=5, sticky="e", padx=(0, 6))
        self.rename_btn = ttk.Button(
            header, text="✎ Umbenennen…", command=self.on_rename_profile
        )
        self.rename_btn.grid(row=0, column=6, sticky="e", padx=(0, 6))
        ttk.Button(header, text="⟳ Profile", command=self._reload_profiles).grid(
            row=0, column=7, sticky="e"
        )

        self.status_bar = tk.Frame(header, bg="#334155", padx=12, pady=9)
        self.status_bar.grid(row=1, column=0, columnspan=8, sticky="ew", pady=(10, 0))
        self.status_dot = tk.Label(
            self.status_bar,
            text="●",
            bg="#334155",
            fg="#ffffff",
            font=(self.font_family, 14, "bold"),
        )
        self.status_dot.pack(side="left", padx=(0, 8))
        self.status_label = tk.Label(
            self.status_bar,
            text="Status wird geprüft …",
            bg="#334155",
            fg="#ffffff",
            anchor="w",
            justify="left",
            font=(self.font_family, 11, "bold"),
        )
        self.status_label.pack(side="left", fill="x", expand=True)
        self.fix_btn = tk.Button(
            self.status_bar,
            text="Problem beheben",
            command=self.on_fix_problem,
            state="disabled",
            bg=self.accent_color,
            fg="#111827",
            activebackground="#d97706",
            activeforeground="#111827",
            disabledforeground="#71717a",
            relief="flat",
            padx=10,
            pady=3,
            font=(self.font_family, 9, "bold"),
        )
        self.fix_btn.pack(side="right", padx=(10, 0))

        self.usage_label = ttk.Label(
            header,
            text="Credits: werden geladen …",
            style="Dim.TLabel",
            anchor="w",
        )
        self.usage_label.grid(row=2, column=0, columnspan=8, sticky="ew", pady=(5, 0))

        self.info_label = ttk.Label(
            outer,
            text="",
            style="Dim.TLabel",
            justify="left",
            anchor="w",
            wraplength=980,
        )
        self.info_label.grid(row=1, column=0, sticky="ew", pady=(8, 4))
        outer.bind(
            "<Configure>",
            lambda event: (
                self.info_label.configure(wraplength=max(300, event.width - 30)),
                self.status_label.configure(wraplength=max(300, event.width - 360)),
            ),
        )

        self.command_label = ttk.Label(
            outer, textvariable=self.command_var, style="Dim.TLabel", anchor="w"
        )
        self.command_label.grid(row=2, column=0, sticky="ew", pady=(0, 8))

        actions = ttk.Frame(outer)
        actions.grid(row=3, column=0, sticky="ew", pady=(0, 8))
        self.start_btn = ttk.Button(
            actions, text="▶ Starten", style="Accent.TButton", command=self.on_start
        )
        self.start_btn.pack(side="left")
        self.status_btn = ttk.Button(actions, text="⟳ Status", command=self.refresh_status)
        self.status_btn.pack(side="left", padx=(6, 0))
        self.stop_btn = ttk.Button(
            actions, text="■ Stoppen (Pod entfernen)", command=self.on_stop
        )
        self.stop_btn.pack(side="left", padx=(6, 0))
        self.destroy_btn = ttk.Button(
            actions,
            text="Volumes…",
            command=self.on_volumes,
        )
        self.destroy_btn.pack(side="left", padx=(6, 0))
        self.pods_btn = ttk.Button(
            actions,
            text="Pods…",
            command=self.on_pods,
        )
        self.pods_btn.pack(side="left", padx=(6, 0))

        self.cancel_btn = ttk.Button(
            actions, text="Aktion abbrechen", command=self.on_cancel, state="disabled"
        )
        self.cancel_btn.pack(side="right")
        ttk.Button(actions, text="Log leeren", command=self._clear_log).pack(
            side="right", padx=(0, 6)
        )

        options = ttk.LabelFrame(outer, text="Optionen", padding=8)
        options.grid(row=4, column=0, sticky="new", pady=(0, 8))
        options.columnconfigure(1, weight=1)

        ttk.Checkbutton(
            options,
            text="Start bei nicht verfügbarer GPU automatisch wiederholen",
            variable=self.retry_var,
        ).grid(row=0, column=0, sticky="w")
        retry_box = ttk.Frame(options)
        retry_box.grid(row=0, column=1, sticky="w", padx=(12, 0))
        ttk.Label(retry_box, text="alle").pack(side="left")
        self.retry_spin = ttk.Spinbox(
            retry_box,
            from_=MIN_RETRY_SECONDS,
            to=MAX_RETRY_SECONDS,
            increment=15,
            textvariable=self.retry_delay_var,
            width=6,
        )
        self.retry_spin.pack(side="left", padx=4)
        ttk.Label(retry_box, text="Sekunden").pack(side="left")

        ttk.Checkbutton(
            options,
            text=f"Status automatisch alle {STATUS_INTERVAL_MS // 1000} s aktualisieren",
            variable=self.auto_status_var,
            command=self._on_auto_status_toggle,
        ).grid(row=1, column=0, sticky="w", pady=(4, 0))

        status_frame = ttk.LabelFrame(outer, text="Status", padding=6)
        status_frame.grid(row=5, column=0, sticky="nsew")
        status_frame.columnconfigure(0, weight=1)
        status_frame.rowconfigure(0, weight=1)
        self.status_text = tk.Text(
            status_frame,
            height=7,
            wrap="word",
            relief="flat",
            background=self.panel_color,
            foreground=self.fg_color,
            insertbackground=self.fg_color,
            selectbackground="#334155",
            font="TkFixedFont",
            state="disabled",
        )
        self.status_text.grid(row=0, column=0, sticky="nsew")
        status_scroll = ttk.Scrollbar(
            status_frame, orient="vertical", command=self.status_text.yview
        )
        status_scroll.grid(row=0, column=1, sticky="ns")
        self.status_text.configure(yscrollcommand=status_scroll.set)

        log_frame = ttk.LabelFrame(outer, text="Ausgabe / Log", padding=6)
        log_frame.grid(row=6, column=0, sticky="nsew", pady=(8, 0))
        outer.rowconfigure(6, weight=2)
        log_frame.columnconfigure(0, weight=1)
        log_frame.rowconfigure(0, weight=1)
        self.log_text = tk.Text(
            log_frame,
            height=14,
            wrap="word",
            relief="flat",
            background="#0b0f14",
            foreground="#d1d5db",
            insertbackground="#d1d5db",
            selectbackground="#334155",
            font="TkFixedFont",
            state="disabled",
        )
        self.log_text.grid(row=0, column=0, sticky="nsew")
        log_scroll = ttk.Scrollbar(
            log_frame, orient="vertical", command=self.log_text.yview
        )
        log_scroll.grid(row=0, column=1, sticky="ns")
        self.log_text.configure(yscrollcommand=log_scroll.set)

        footer = ttk.Frame(outer)
        footer.grid(row=7, column=0, sticky="ew", pady=(8, 0))
        footer.columnconfigure(0, weight=1)
        ttk.Label(footer, textvariable=self.state_var, anchor="w").grid(
            row=0, column=0, sticky="w"
        )
        ttk.Label(
            footer,
            textvariable=self.status_time_var,
            style="Dim.TLabel",
            anchor="e",
        ).grid(row=0, column=1, sticky="e")

    def _set_text(self, widget: "tk.Text", text: str) -> None:
        widget.configure(state="normal")
        widget.delete("1.0", "end")
        widget.insert("1.0", text)
        widget.configure(state="disabled")

    def _append_log(self, text: str) -> None:
        widget = self.log_text
        widget.configure(state="normal")
        widget.insert("end", text + "\n")
        # Sehr lange Starts nicht unbegrenzt im Widget halten.
        line_count = int(widget.index("end-1c").split(".")[0])
        if line_count > MAX_LOG_LINES:
            widget.delete("1.0", f"{line_count - MAX_LOG_LINES + 500}.0")
        widget.see("end")
        widget.configure(state="disabled")

    def _clear_log(self) -> None:
        self._set_text(self.log_text, "")

    # ------------------------------------------------------------- Profile
    def _reload_profiles(self, initial: bool = False) -> None:
        previous = self._current_profile()
        previous_group = self.group_var.get()
        self.all_profiles = discover_profiles(all_projects=True)
        groups: list[str] = []
        for profile in self.all_profiles:
            if profile.group not in groups:
                groups.append(profile.group)
        self.groups = groups
        self.group_combo.configure(values=groups)
        if not groups:
            self.group_var.set("")
            self.profiles_by_label = {}
            self.profile_combo.configure(values=[])
            self.profile_var.set("")
            self.info_label.configure(text="Keine Profile in den Runpod-Projekten gefunden.")
            self.command_var.set("")
            self._set_engine_badge("")
            self.start_btn.configure(text="▶ Starten")
            self._update_buttons()
            return
        if previous_group in groups:
            group = previous_group
        elif previous is not None and previous.group in groups:
            group = previous.group
        else:
            group = groups[0]
        self.group_var.set(group)
        prefer = previous.key if previous is not None and previous.group == group else None
        self._populate_profile_combo(group, prefer_key=prefer)
        self._update_profile_info()
        self._update_buttons()
        if initial:
            self._append_log(
                f"Cockpit bereit — {len(self.all_profiles)} Profil(e) in "
                f"{', '.join(groups)}"
            )
        self._render_top_status()

    def _populate_profile_combo(
        self, group: str, *, prefer_key: str | None = None
    ) -> None:
        group_profiles = [p for p in self.all_profiles if p.group == group]
        self.profiles_by_label = {profile_label(p): p for p in group_profiles}
        labels = list(self.profiles_by_label)
        self.profile_combo.configure(values=labels)
        if not labels:
            self.profile_var.set("")
            return
        if prefer_key and any(p.key == prefer_key for p in group_profiles):
            selected_key = prefer_key
        else:
            root = group_profiles[0].root
            selected_key = default_profile_key(group_profiles, root, group=group)
        selected_label = next(
            label for label, p in self.profiles_by_label.items() if p.key == selected_key
        )
        self.profile_var.set(selected_label)

    def _current_profile(self) -> Profile | None:
        return self.profiles_by_label.get(self.profile_var.get())

    def _on_group_change(self, _event=None) -> None:
        if self.busy:
            return
        group = self.group_var.get()
        prefer = self._last_key_by_group.get(group)
        self._populate_profile_combo(group, prefer_key=prefer)
        self._on_profile_change()

    def _on_profile_change(self, _event=None) -> None:
        profile = self._current_profile()
        if profile is not None:
            self._last_key_by_group[profile.group] = profile.key
        self._update_profile_info()
        self._update_buttons()
        self._render_readiness("")
        if self._profile_change_job is not None:
            self.root.after_cancel(self._profile_change_job)
        self._profile_change_job = self.root.after(150, self._status_after_profile_change)

    def _render_readiness(self, text: str = "") -> None:
        """Parst den Status und aktualisiert die eine Statuszeile."""
        self._status_error = text if text.startswith("Status fehlgeschlagen") else ""
        profile = self._current_profile()
        self._readiness_fields = (
            normalize_readiness(profile, text)
            if profile is not None
            else parse_readiness(text)
        )
        self._render_top_status()

    def _render_top_status(self) -> None:
        """Eine einzige Statuszeile: grün (alles läuft) oder orange (Problem)."""
        profiles = list(self.all_profiles)
        current = self._current_profile()
        selected_key = current.key if current is not None else ""
        state, text, action, conflict = derive_cockpit_status(
            self._pods,
            profiles,
            selected_key,
            self._readiness_fields,
            self._pods_error or self._status_error,
        )
        colors = {
            "green": "#15803d",
            "orange": "#b45309",
            "info": "#1d4ed8",
            "neutral": "#475569",
            "unknown": "#334155",
        }
        bg = colors.get(state, "#334155")
        self._status_state = state
        self._fix_action = action
        self._fix_conflict = conflict
        self.status_bar.configure(bg=bg)
        self.status_dot.configure(bg=bg, fg="#ffffff")
        self.status_label.configure(bg=bg, text=text)
        if action is None:
            self.fix_btn.configure(state="disabled", text="Alles bereit")
        else:
            self.fix_btn.configure(
                text=self._fix_button_label(),
                state=(
                    "normal"
                    if not self.busy and current is not None
                    else "disabled"
                ),
            )

    def _fix_button_label(self) -> str:
        if self._fix_action == "mismatch":
            return "Zum aktiven Profil wechseln"
        if self._fix_action == "start" and self._status_state == "neutral":
            return "Starten"
        return "Problem beheben"

    def _select_profile(self, profile: Profile) -> bool:
        if self.group_var.get() != profile.group:
            self.group_var.set(profile.group)
            self._populate_profile_combo(profile.group, prefer_key=profile.key)
        for label, candidate in self.profiles_by_label.items():
            if candidate == profile:
                self.profile_var.set(label)
                return True
        return False

    def _select_profile_key(self, key: str) -> bool:
        profile = next((p for p in self.all_profiles if p.key == key), None)
        return self._select_profile(profile) if profile is not None else False

    def _status_after_profile_change(self) -> None:
        self._profile_change_job = None
        if self.busy or self.status_inflight:
            # Der laufende Status-Abruf gehört noch zum alten Profil bzw. eine
            # Aktion blockiert den Prozess-Lock — gleich erneut versuchen.
            self._profile_change_job = self.root.after(300, self._status_after_profile_change)
            return
        self._set_text(self.status_text, "Status wird geladen …")
        self._render_readiness("")
        self.refresh_status(quiet=False)

    def _set_engine_badge(self, engine: str) -> None:
        colors = {
            "Strata": "#5b21b6",
            "llama.cpp": "#0f766e",
            "vLLM": "#c2410c",
            "Ollama": "#334155",
            "ComfyUI": "#9d174d",
        }
        if engine:
            self.engine_badge.configure(text=f" Engine: {engine} ", bg=colors.get(engine, "#64748b"))
        else:
            self.engine_badge.configure(text=" Engine: — ", bg="#94a3b8")

    def _update_profile_info(self) -> None:
        profile = self._current_profile()
        if profile is None:
            self.info_label.configure(text="")
            self.command_var.set("")
            self._set_engine_badge("")
            self.start_btn.configure(text="▶ Starten")
            return
        self.info_label.configure(text=profile_info_text(profile))
        root_label = "." if profile.root == REPO else str(profile.root)
        self.command_var.set(
            f"Befehle: {root_label}/up.sh --conf {profile.key}"
            f"   ·   {root_label}/status.sh --conf {profile.key}"
            f"   ·   {root_label}/down.sh --conf {profile.key}"
        )
        self._set_engine_badge(profile.engine)
        self.start_btn.configure(text=f"▶ Starten ({profile.engine})")

    def _update_buttons(self) -> None:
        profile = self._current_profile()
        has_profile = profile is not None
        ready = self._status_state == "green"
        self.group_combo.configure(state="disabled" if self.busy else "readonly")
        self.profile_combo.configure(state="disabled" if self.busy else "readonly")
        state = "normal" if has_profile and not self.busy else "disabled"
        if ready and has_profile:
            self.start_btn.configure(state="disabled", text="✓ Läuft bereits")
        else:
            engine = profile.engine if profile is not None else ""
            self.start_btn.configure(
                state=state,
                text=f"▶ Starten ({engine})" if engine else "▶ Starten",
            )
        self.stop_btn.configure(state=state)
        self.rename_btn.configure(state=state)
        self.destroy_btn.configure(state="normal" if not self.busy else "disabled")
        self.pods_btn.configure(state="normal" if not self.busy else "disabled")
        self.status_btn.configure(
            state="normal" if has_profile and not self.busy and not self.status_inflight else "disabled"
        )
        if self._fix_action is not None and has_profile and not self.busy:
            self.fix_btn.configure(state="normal", text=self._fix_button_label())
        else:
            self.fix_btn.configure(
                state="disabled",
                text="Alles bereit" if self._fix_action is None and self._status_state == "green" else "Problem beheben",
            )
        self.cancel_btn.configure(state="normal" if self.busy else "disabled")

    # ----------------------------------------------------- Prozess-Helfer
    def _run_command(
        self,
        cmd: list[str],
        *,
        input_text: str | None = None,
        quiet: bool = False,
        tag: str = "log",
        cwd: Path | None = None,
    ) -> tuple[int, str]:
        """Startet einen Prozess, streamt Ausgabe in die Queue, gibt (rc, out)."""
        with self.proc_lock:
            try:
                proc = subprocess.Popen(
                    cmd,
                    cwd=str(cwd or REPO),
                    env=build_env(),
                    stdin=subprocess.PIPE if input_text is not None else subprocess.DEVNULL,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.STDOUT,
                    text=True,
                    bufsize=1,
                    start_new_session=True,
                )
            except OSError as err:
                msg = f"FEHLER: {cmd[0]} konnte nicht gestartet werden: {err}"
                self.events.put(("log", msg))
                return 127, msg
            self.current_proc = proc
            try:
                if input_text is not None and proc.stdin is not None:
                    try:
                        proc.stdin.write(input_text)
                        proc.stdin.flush()
                        proc.stdin.close()
                    except OSError:
                        pass
                lines: list[str] = []
                if proc.stdout is not None:
                    for raw_line in proc.stdout:
                        line = raw_line.rstrip("\r\n")
                        lines.append(line)
                        if not quiet:
                            self.events.put((tag, line))
                rc = proc.wait()
                return rc, "\n".join(lines)
            finally:
                self.current_proc = None

    def _run_script(
        self,
        args: list[str],
        *,
        root: Path | None = None,
        input_text: str | None = None,
        quiet: bool = False,
        tag: str = "log",
    ) -> tuple[int, str]:
        """Startet ein Projektskript (Default: dieses Repo) über _run_command."""
        project_root = root or REPO
        return self._run_command(
            [str(project_root / args[0]), *args[1:]],
            input_text=input_text,
            quiet=quiet,
            tag=tag,
            cwd=project_root,
        )

    def _terminate_current(self) -> None:
        proc = self.current_proc
        if proc is None or proc.poll() is not None:
            return
        try:
            pgid = os.getpgid(proc.pid)
        except ProcessLookupError:
            return
        try:
            os.killpg(pgid, signal.SIGTERM)
        except ProcessLookupError:
            return

        def _force_kill() -> None:
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                try:
                    os.killpg(pgid, signal.SIGKILL)
                except ProcessLookupError:
                    pass

        threading.Thread(target=_force_kill, daemon=True).start()

    # ------------------------------------------------------------- Status
    def refresh_status(self, quiet: bool = False) -> None:
        profile = self._current_profile()
        if profile is None or self.busy or self.status_inflight:
            return
        self._start_status(profile, quiet=quiet)

    def _initial_status(self) -> None:
        if self._current_profile() is not None:
            self._set_text(self.status_text, "Status wird geladen …")
            self.refresh_status(quiet=True)

    def _start_status(self, profile: Profile, *, quiet: bool) -> None:
        if self.status_inflight:
            return
        self.status_inflight = True
        self._update_buttons()

        def worker() -> None:
            try:
                rc, out = self._run_script(
                    ["status.sh", "--conf", profile.key],
                    root=profile.root,
                    quiet=True,
                )
                if not out.strip():
                    out = (
                        f"Status fehlgeschlagen (Exit {rc})"
                        if rc != 0
                        else "(keine Ausgabe)"
                    )
                if not quiet:
                    for line in out.splitlines():
                        self.events.put(("log", line))
                pods: list[PodInfo] | None = None
                pods_error = ""
                try:
                    pods = fetch_pods()
                except Exception as err:  # noqa: BLE001
                    pods_error = str(err)
                self.events.put(("status", out, profile, pods, pods_error))
            except Exception as err:  # noqa: BLE001 - UI darf nicht hängen bleiben
                self.events.put(
                    ("status", f"Status fehlgeschlagen: {err}", profile, None, "")
                )

        threading.Thread(target=worker, daemon=True).start()

    def _auto_status_tick(self) -> None:
        self._auto_status_job = None
        if (
            self.auto_status_var.get()
            and not self.busy
            and not self.status_inflight
            and self._current_profile() is not None
        ):
            self.refresh_status(quiet=True)
        self._schedule_auto_status()

    def _schedule_auto_status(self) -> None:
        if self._auto_status_job is None:
            self._auto_status_job = self.root.after(
                STATUS_INTERVAL_MS, self._auto_status_tick
            )

    def _on_auto_status_toggle(self) -> None:
        if self.auto_status_var.get() and not self.busy and not self.status_inflight:
            self.refresh_status(quiet=True)

    # ------------------------------------------------------------ Aktionen
    def _retry_delay(self) -> int:
        try:
            value = int(self.retry_delay_var.get().strip())
        except ValueError:
            value = DEFAULT_RETRY_SECONDS
        return max(MIN_RETRY_SECONDS, min(MAX_RETRY_SECONDS, value))

    def _begin_action(self, state_text: str) -> None:
        self.busy = True
        self.cancel_event.clear()
        self.state_var.set(state_text)
        self._update_buttons()

    def _end_action(self) -> None:
        self.busy = False
        self.current_proc = None
        self.cancel_event.clear()
        self._update_buttons()

    def _other_active_profile_same_volume(self, profile: Profile) -> Profile | None:
        """Findet ein anderes aktives Profil (alle Projekte) auf demselben Volume."""
        active_profiles = [
            p
            for p in (
                profile_for_pod(pod, self.all_profiles)
                for pod in self._pods
                if _pod_is_active(pod)
            )
            if p is not None
        ]
        if any(p == profile for p in active_profiles):
            return None
        for other in active_profiles:
            if other.volume and other.volume == profile.volume:
                return other
        return None

    def on_start(self) -> None:
        profile = self._current_profile()
        if profile is None or self.busy:
            return
        try:
            self._pods = fetch_pods(timeout=10)
            self._pods_error = ""
        except Exception as err:  # noqa: BLE001
            self._pods_error = str(err)
        self._render_top_status()
        conflict = self._other_active_profile_same_volume(profile)
        if conflict is not None:
            mode = resolve_start_conflict(profile, conflict)
            if mode == "inplace":
                if not messagebox.askyesno(
                    "In-Place-Engine-Wechsel",
                    f"Im laufenden Pod läuft '{conflict.key}' ({conflict.engine}).\n\n"
                    f"Auf '{profile.key}' ({profile.engine}) im SELBEN Pod wechseln?\n"
                    "Der Pod bleibt erhalten (keine Neuerstellung, kein GPU-Stock-Risiko); "
                    "nur die Engine wird neu gestartet.",
                    parent=self.root,
                ):
                    return
            elif messagebox.askyesno(
                "Anderes Profil läuft",
                f"Auf Volume '{profile.volume}' läuft bereits Pod '{conflict.pod_name}' "
                f"mit Profil '{conflict.key}' ({conflict.engine}).\n\n"
                f"Stattdessen '{conflict.key}' starten bzw. reparieren?\n"
                f"(Für '{profile.key}' zuerst den laufenden Pod stoppen.)",
                parent=self.root,
            ):
                if self._select_profile(conflict):
                    self._on_profile_change()
                    self.on_start()
                return
            else:
                return
        key = profile.key
        engine = profile.engine
        project_root = profile.root
        retry = self.retry_var.get()
        delay = self._retry_delay()
        self._begin_action(f"Starte {key} ({engine}) …")
        self._append_log(f"=== Start {key} ({engine}) ===")

        def worker() -> None:
            attempt = 1
            while not self.cancel_event.is_set():
                if attempt > 1:
                    self.events.put(("state", f"Starte {key} ({engine}, Versuch {attempt}) …"))
                    self.events.put(("log", f"--- Start {key} ({engine}): Versuch {attempt} ---"))
                else:
                    self.events.put(("state", f"Starte {key} ({engine}) …"))
                rc, out = self._run_script(["up.sh", "--conf", key], root=project_root)
                if self.cancel_event.is_set():
                    self.events.put(("log", "!! Start abgebrochen."))
                    self.events.put(("action_done", "start", False, "abgebrochen"))
                    return
                if rc == 0:
                    self.events.put(("log", f"=== Start erfolgreich: {key} ==="))
                    self.events.put(("action_done", "start", True, "erfolgreich"))
                    return
                retryable = should_retry_output(out)
                if not retry or not retryable:
                    if retry and not retryable:
                        self.events.put(
                            (
                                "log",
                                "!! Kein wiederholbarer GPU-/Kapazitätsfehler — kein Retry.",
                            )
                        )
                    self.events.put(("log", f"FEHLER: Start fehlgeschlagen (Exit {rc})."))
                    self.events.put(("action_done", "start", False, f"Exit {rc}"))
                    return

                self.events.put(
                    (
                        "log",
                        f"!! Versuch {attempt} fehlgeschlagen (Exit {rc}) — GPU vermutlich "
                        f"nicht verfügbar. Nächster Versuch in {delay}s "
                        f"(abbrechen über 'Aktion abbrechen').",
                    )
                )
                self.events.put(
                    (
                        "state",
                        f"GPU nicht verfügbar — warte {delay}s bis Versuch {attempt + 1} …",
                    )
                )
                if self.cancel_event.wait(delay):
                    self.events.put(("log", "!! Start abgebrochen."))
                    self.events.put(("action_done", "start", False, "abgebrochen"))
                    return
                attempt += 1

        threading.Thread(target=worker, daemon=True).start()

    def on_fix_problem(self) -> None:
        profile = self._current_profile()
        if profile is None or self.busy:
            return
        action = self._fix_action
        if action is None:
            return
        if action == "tunnel":
            self.on_start_tunnel()
            return
        if action == "volume":
            self._show_volume_full_help(profile)
            return
        if action == "mismatch":
            conflict = self._fix_conflict
            if conflict is None:
                return
            if self._select_profile(conflict):
                self._on_profile_change()
            return
        self.on_start()

    def _show_volume_full_help(self, profile: Profile) -> None:
        text = (
            f"Das Network Volume '{profile.volume}' ist voll.\n"
            "Der Pod läuft, aber Schreibzugriffe schlagen fehl (Modell-Sync, "
            "CUDART-Reparatur, Strata-Cache).\n\n"
            "LÖSUNG 1 — Volume vergrößern (empfohlen, kostet mehr):\n"
            "  1. Button „Volumes… öffnen“ unten oder Menü „Volumes…“ im Hauptfenster\n"
            "  2. Volume auswählen → „Ausgewähltes vergrößern…“\n"
            f"     (z. B. {profile.volume} auf 120 GB, +20 GB ≈ +$1,40/Monat)\n"
            "  3. Danach im Hauptfenster erneut „Problem beheben“ drücken.\n\n"
            "  Alternativ per Kommandozeile:\n"
            "    runpodctl network-volume list\n"
            "    runpodctl network-volume update <VOLUME-ID> --size 120\n\n"
            "LÖSUNG 2 — Platz auf dem Volume freigeben (nur wenn sicher):\n"
            "  • /workspace/llamacpp/builds/*.tar.gz (~0,8 GB, wird bei Bedarf neu geladen)\n"
            "  • /workspace/strata-cache-*.tar (~3,4 GB, Strata baut den Cache dann neu auf)\n\n"
            "Hinweis: Network Volumes lassen sich nur vergrößern, nie verkleinern."
        )
        self._show_instructions(
            "Volume voll — Problem beheben",
            text,
            open_volumes_action=True,
        )

    def _show_instructions(
        self, title: str, text: str, *, open_volumes_action: bool = False
    ) -> None:
        win = tk.Toplevel(self.root)
        win.title(title)
        win.geometry("760x430")
        win.configure(bg=self.bg_color)
        win.transient(self.root)
        win.grab_set()
        win.columnconfigure(0, weight=1)
        win.rowconfigure(0, weight=1)
        box = tk.Text(
            win,
            wrap="word",
            relief="flat",
            background=self.panel_color,
            foreground=self.fg_color,
            insertbackground=self.fg_color,
            font="TkFixedFont",
            padx=12,
            pady=10,
        )
        box.grid(row=0, column=0, sticky="nsew", padx=12, pady=(12, 6))
        box.insert("1.0", text)
        box.configure(state="disabled")
        footer = ttk.Frame(win, padding=(12, 6, 12, 12))
        footer.grid(row=1, column=0, sticky="ew")
        footer.columnconfigure(0, weight=1)

        def close() -> None:
            try:
                win.grab_release()
            except tk.TclError:
                pass
            win.destroy()

        if open_volumes_action:

            def open_volumes() -> None:
                close()
                self.on_volumes()

            ttk.Button(footer, text="Volumes… öffnen", command=open_volumes).grid(
                row=0, column=1, padx=(0, 6)
            )
        ttk.Button(footer, text="Schließen", command=close).grid(row=0, column=2)

    def on_start_tunnel(self) -> None:
        profile = self._current_profile()
        if profile is None or self.busy:
            return
        key = profile.key
        project_root = profile.root
        self._begin_action(f"Starte SSH-Tunnel für {key} …")
        self._append_log(f"=== Tunnel starten: {key} ===")

        def worker() -> None:
            rc, _out = self._run_script(
                ["up.sh", "--conf", key, "--tunnel-only"], root=project_root
            )
            if self.cancel_event.is_set():
                self.events.put(("log", "!! Tunnel-Start abgebrochen."))
                self.events.put(("action_done", "tunnel", False, "abgebrochen"))
                return
            ok = rc == 0
            self.events.put(
                (
                    "log",
                    f"=== Tunnel {'erfolgreich gestartet' if ok else f'fehlgeschlagen (Exit {rc})'} ===",
                )
            )
            self.events.put(
                ("action_done", "tunnel", ok, "erfolgreich" if ok else f"Exit {rc}")
            )

        threading.Thread(target=worker, daemon=True).start()

    def _confirm(self, title: str, text: str) -> bool:
        return messagebox.askyesno(title, text, parent=self.root, icon="warning")

    def on_stop(self) -> None:
        profile = self._current_profile()
        if profile is None or self.busy:
            return
        if not self._confirm(
            "Pod stoppen",
            f"Pod von Profil '{profile.key}' entfernen?\n\n"
            "Das Volume mit Modellen und Daten bleibt erhalten. "
            "Laufende Requests brechen ab.",
        ):
            return
        key = profile.key
        project_root = profile.root
        self._begin_action(f"Stoppe {key} …")
        self._append_log(f"=== Stop {key} ===")

        def worker() -> None:
            rc, out = self._run_script(["down.sh", "--conf", key], root=project_root)
            if self.cancel_event.is_set():
                self.events.put(("log", "!! Stop abgebrochen."))
                self.events.put(("action_done", "stop", False, "abgebrochen"))
                return
            ok = rc == 0
            if ok and ("Kein aktiver Pod" in out or "nichts zu tun" in out):
                self.events.put(
                    ("log", f"=== Stop: kein aktiver Pod für {key} gefunden — nichts gestoppt ===")
                )
                self.events.put(("action_done", "stop", True, "kein-pod"))
                return
            self.events.put(
                (
                    "log",
                    f"=== Stop {'erfolgreich' if ok else f'fehlgeschlagen (Exit {rc})'}: {key} ===",
                )
            )
            self.events.put(("action_done", "stop", ok, "erfolgreich" if ok else f"Exit {rc}"))

        threading.Thread(target=worker, daemon=True).start()

    def on_rename_profile(self) -> None:
        profile = self._current_profile()
        if profile is None or self.busy:
            return
        if profile.key == "config.env":
            messagebox.showinfo(
                "Profil umbenennen",
                "Das Root-Profil 'config.env' kann nicht umbenannt werden.\n"
                "Nur Profile unter conf/<name>/ lassen sich umbenennen.",
                parent=self.root,
            )
            return
        new_name = simpledialog.askstring(
            "Profil umbenennen",
            f"Neuer Name für '{profile.key}':\n\n"
            f"Ordner: conf/{profile.key}/  →  conf/<neuer-name>/\n"
            "Erlaubt: Buchstaben, Ziffern, '.', '_', '-' (max. 64 Zeichen).",
            initialvalue=profile.key,
            parent=self.root,
        )
        if new_name is None:
            return
        try:
            new_config = rename_profile(profile.root, profile.key, new_name)
        except (ValueError, OSError) as err:
            messagebox.showerror("Profil umbenennen", str(err), parent=self.root)
            return
        new_key = new_config.parent.name
        self._append_log(
            f"Profil '{profile.key}' umbenannt in '{new_key}' (conf/{new_key}/)."
        )
        self.state_var.set(f"Profil umbenannt: {new_key}")
        self._reload_profiles()
        renamed = next(
            (
                p
                for p in self.all_profiles
                if p.root == profile.root and p.key == new_key
            ),
            None,
        )
        if renamed is not None:
            self._select_profile(renamed)
        self._update_profile_info()
        self._update_buttons()
        self._status_after_profile_change()

    def profiles_for_volume(self, volume_name: str) -> list[str]:
        """Profilnamen (aller Projekte), die dasselbe Volume verwenden."""
        return sorted(
            {
                f"{p.key} ({p.group})"
                for p in self.all_profiles
                if p.volume and p.volume == volume_name
            }
        )

    def on_pods(self) -> None:
        if self.busy:
            return
        PodDialog(self)

    def start_pod_action(self, action: str, pods: list[PodInfo]) -> None:
        if self.busy or not pods:
            return
        verbs = {
            "start": ("start", "Starte"),
            "stop": ("stop", "Stoppe"),
            "restart": ("restart", "Starte neu"),
            "delete": ("delete", "Lösche"),
        }
        if action not in verbs:
            return
        subcmd, verb = verbs[action]
        names = ", ".join(f"{p.name} ({p.id})" for p in pods)
        self._begin_action(f"{verb} {len(pods)} Pod(s) …")
        self._append_log(f"=== Pods {subcmd}: {names} ===")

        def worker() -> None:
            failures: list[str] = []
            for pod in pods:
                if self.cancel_event.is_set():
                    break
                self.events.put(("state", f"{verb} Pod {pod.name} ({pod.id}) …"))
                rc, _out = self._run_command(
                    [
                        resolve_runpodctl(),
                        "pod",
                        subcmd,
                        pod.id,
                        "-o",
                        "json",
                    ]
                )
                if rc == 0:
                    self.events.put(("log", f"Pod {subcmd}: {pod.name} ({pod.id}) ok"))
                else:
                    failures.append(f"{pod.name} ({pod.id}): Exit {rc}")
                    self.events.put(
                        ("log", f"FEHLER: Pod {pod.name} ({pod.id}) {subcmd} — Exit {rc}")
                    )
            if self.cancel_event.is_set():
                self.events.put(("log", f"!! Pod-Aktion '{subcmd}' abgebrochen."))
                self.events.put(("action_done", f"pod_{action}", False, "abgebrochen"))
                return
            ok = not failures
            self.events.put(
                (
                    "log",
                    f"=== Pods {subcmd} {'erledigt' if ok else 'mit Fehlern'}: {names} ===",
                )
            )
            self.events.put(
                (
                    "action_done",
                    f"pod_{action}",
                    ok,
                    "erfolgreich" if ok else "; ".join(failures),
                )
            )

        threading.Thread(target=worker, daemon=True).start()

    def on_volumes(self) -> None:
        if self.busy:
            return
        VolumeDeleteDialog(self)

    def start_grow_volume(self, volume: VolumeInfo, new_size_gb: int) -> None:
        if self.busy:
            return
        self._begin_action(f"Vergrößere Volume {volume.name} auf {new_size_gb} GB …")
        self._append_log(
            f"=== Volume vergrößern: {volume.name} ({volume.id}) "
            f"{volume.size_gb} -> {new_size_gb} GB ==="
        )

        def worker() -> None:
            rc, _out = self._run_command(
                [
                    resolve_runpodctl(),
                    "network-volume",
                    "update",
                    volume.id,
                    "--size",
                    str(new_size_gb),
                    "-o",
                    "json",
                ]
            )
            if self.cancel_event.is_set():
                self.events.put(("log", "!! Volume-Vergrößerung abgebrochen."))
                self.events.put(("action_done", "grow_volume", False, "abgebrochen"))
                return
            ok = rc == 0
            self.events.put(
                (
                    "log",
                    f"=== Volume {'vergrößert' if ok else f'vergrößern fehlgeschlagen (Exit {rc})'}: "
                    f"{volume.name} -> {new_size_gb} GB ===",
                )
            )
            self.events.put(
                (
                    "action_done",
                    "grow_volume",
                    ok,
                    str(new_size_gb) if ok else f"Exit {rc}",
                )
            )

        threading.Thread(target=worker, daemon=True).start()

    def start_delete_volumes(self, volumes: list[VolumeInfo]) -> None:
        if self.busy or not volumes:
            return
        label = ", ".join(f"{v.name} ({v.id})" for v in volumes)
        self._begin_action(f"Lösche {len(volumes)} Volume(s) …")
        self._append_log(f"=== Destroy Volumes: {label} ===")

        def worker() -> None:
            failures: list[str] = []
            for volume in volumes:
                if self.cancel_event.is_set():
                    break
                self.events.put(
                    ("state", f"Lösche Volume {volume.name} ({volume.id}) …")
                )
                rc, _out = self._run_command(
                    [
                        resolve_runpodctl(),
                        "network-volume",
                        "delete",
                        volume.id,
                        "-o",
                        "json",
                    ]
                )
                if self.cancel_event.is_set():
                    break
                if rc == 0:
                    self.events.put(
                        ("log", f"Volume gelöscht: {volume.name} ({volume.id})")
                    )
                else:
                    failures.append(f"{volume.name} ({volume.id}): Exit {rc}")
                    self.events.put(
                        (
                            "log",
                            f"FEHLER: Volume {volume.name} ({volume.id}) löschen "
                            f"fehlgeschlagen (Exit {rc}).",
                        )
                    )
            if self.cancel_event.is_set():
                self.events.put(("log", "!! Volume-Löschung abgebrochen."))
                self.events.put(("action_done", "delete_volumes", False, "abgebrochen"))
                return
            ok = not failures
            self.events.put(
                (
                    "log",
                    f"=== Destroy Volumes {'erfolgreich' if ok else 'mit Fehlern'}: {label} ===",
                )
            )
            self.events.put(
                (
                    "action_done",
                    "delete_volumes",
                    ok,
                    "erfolgreich" if ok else "; ".join(failures),
                )
            )

        threading.Thread(target=worker, daemon=True).start()

    def on_cancel(self) -> None:
        if not self.busy:
            return
        self.cancel_event.set()
        self.state_var.set("Breche ab …")
        self._append_log(
            "!! Abbruch angefordert — laufendes Skript wird beendet. "
            "Ein bereits erstellter Pod kann weiterlaufen; danach Status prüfen."
        )
        self._terminate_current()

    # --------------------------------------------------------- Event-Loop
    def _poll_events(self) -> None:
        try:
            while True:
                event = self.events.get_nowait()
                kind = event[0]
                if kind == "log":
                    self._append_log(event[1])
                elif kind == "state":
                    self.state_var.set(event[1])
                elif kind == "usage":
                    self.usage_label.configure(text=format_usage_text(event[1]))
                elif kind == "status":
                    _, text, profile, pods, pods_error = event
                    if pods is not None:
                        self._pods = pods
                        self._pods_error = ""
                    elif pods_error:
                        self._pods_error = pods_error
                    current = self._current_profile()
                    if current is not None and profile == current:
                        self._set_text(self.status_text, text)
                        self.status_time_var.set(
                            f"Status: {time.strftime('%H:%M:%S')}"
                        )
                        self._render_readiness(text)
                    else:
                        self._render_top_status()
                    self.status_inflight = False
                    self._update_buttons()
                elif kind == "action_done":
                    _, action, ok, info = event
                    self.status_inflight = False
                    self._end_action()
                    if action == "start" and ok:
                        self.state_var.set("Start erfolgreich — Status wird aktualisiert")
                    elif action == "tunnel" and ok:
                        self.state_var.set("Tunnel gestartet — Status wird aktualisiert")
                    elif action == "tunnel" and not ok:
                        self.state_var.set(f"Tunnel-Start fehlgeschlagen ({info})")
                    elif action == "stop" and ok:
                        if info == "kein-pod":
                            self.state_var.set(
                                "Kein aktiver Pod für dieses Profil — nichts gestoppt"
                            )
                        else:
                            self.state_var.set("Pod gestoppt — Volume bleibt erhalten")
                    elif action == "delete_volumes" and ok:
                        self.state_var.set("Volume(s) gelöscht")
                    elif action == "delete_volumes" and not ok:
                        self.state_var.set(f"Volume-Löschung fehlgeschlagen ({info})")
                    elif action == "grow_volume" and ok:
                        self.state_var.set(f"Volume vergrößert auf {info} GB — Status wird aktualisiert")
                    elif action == "grow_volume" and not ok:
                        self.state_var.set(f"Volume-Vergrößerung fehlgeschlagen ({info})")
                    elif action.startswith("pod_") and ok:
                        self.state_var.set(
                            "Pod-Aktion erledigt — Status wird aktualisiert"
                        )
                    elif action.startswith("pod_") and not ok:
                        self.state_var.set(f"Pod-Aktion fehlgeschlagen ({info})")
                    elif info == "abgebrochen":
                        self.state_var.set("Aktion abgebrochen")
                    else:
                        self.state_var.set(f"Aktion fehlgeschlagen ({info})")
                    # Nach jeder Aktion Statusbild aktualisieren.
                    self.root.after(300, lambda: self.refresh_status(quiet=True))
        except queue.Empty:
            pass
        self.root.after(80, self._poll_events)

    def _usage_loop(self) -> None:
        """Eigener Thread: alle 60 s Credits + Kosten der aktiven Pods holen."""
        while not self._usage_stop.is_set():
            usage = fetch_usage()
            if not self._usage_stop.is_set():
                self.events.put(("usage", usage))
            if self._usage_stop.wait(USAGE_INTERVAL_S):
                break

    def _on_close(self) -> None:
        if self.busy:
            if not messagebox.askyesno(
                "Beenden",
                "Eine Aktion läuft noch. Abbrechen und Cockpit schließen?\n\n"
                "Ein bereits erstellter Pod läuft ggf. weiter — mit './status.sh' "
                "prüfen und notfalls './down.sh' ausführen.",
                parent=self.root,
                icon="warning",
            ):
                return
        self.cancel_event.set()
        self._usage_stop.set()
        self._terminate_current()
        self.root.destroy()


class PodDialog:
    """Listet alle Pods des Accounts und erlaubt Start/Stop/Restart/Löschen/Logs/SSH."""

    def __init__(self, app: CockpitApp) -> None:
        self.app = app
        self.win = tk.Toplevel(app.root)
        self.win.title("Pods — Runpod")
        self.win.geometry("930x620")
        self.win.minsize(760, 500)
        self.win.configure(bg=app.bg_color)
        self.win.transient(app.root)
        self.win.protocol("WM_DELETE_WINDOW", self.close)
        self.win.columnconfigure(0, weight=1)
        self.win.rowconfigure(1, weight=1)
        self._closed = False
        self._loading = False
        self._queue: "queue.Queue[tuple[str, object]]" = queue.Queue()
        self._pods: list[PodInfo] = []
        self._vars: dict[str, tk.BooleanVar] = {}

        head = ttk.Frame(self.win, padding=(14, 12, 14, 6))
        head.grid(row=0, column=0, sticky="ew")
        ttk.Label(
            head,
            text="Pods",
            font=(app.font_family, 13, "bold"),
        ).pack(anchor="w")
        ttk.Label(
            head,
            text=(
                "Alle Pods des Runpod-Accounts (auch gestoppte). Auswahl per Checkbox; "
                "Aktionen wirken auf die ausgewählten Pods. Löschen ist unwiderruflich."
            ),
            style="Dim.TLabel",
            wraplength=860,
            justify="left",
        ).pack(anchor="w", pady=(2, 0))

        list_frame = ttk.LabelFrame(self.win, text="Pods", padding=8)
        list_frame.grid(row=1, column=0, sticky="nsew", padx=14)
        list_frame.columnconfigure(0, weight=1)
        list_frame.rowconfigure(0, weight=1)
        self.canvas = tk.Canvas(
            list_frame, highlightthickness=0, background=app.bg_color
        )
        self.canvas.grid(row=0, column=0, sticky="nsew")
        scroll = ttk.Scrollbar(list_frame, orient="vertical", command=self.canvas.yview)
        scroll.grid(row=0, column=1, sticky="ns")
        self.canvas.configure(yscrollcommand=scroll.set)
        self.inner = ttk.Frame(self.canvas)
        self._inner_window = self.canvas.create_window(
            (0, 0), window=self.inner, anchor="nw"
        )
        self.inner.bind(
            "<Configure>",
            lambda _e: self.canvas.configure(scrollregion=self.canvas.bbox("all")),
        )
        self.canvas.bind(
            "<Configure>",
            lambda e: self.canvas.itemconfigure(self._inner_window, width=e.width),
        )

        footer = ttk.Frame(self.win, padding=(14, 8, 14, 12))
        footer.grid(row=2, column=0, sticky="ew")
        footer.columnconfigure(0, weight=1)
        self.summary_label = ttk.Label(
            footer, text="", style="Dim.TLabel", anchor="w"
        )
        self.summary_label.grid(row=0, column=0, columnspan=2, sticky="ew", pady=(0, 6))

        left = ttk.Frame(footer)
        left.grid(row=1, column=0, sticky="w")
        self.select_all_btn = ttk.Button(
            left, text="Alle auswählen", command=self._select_all
        )
        self.select_all_btn.pack(side="left")
        self.clear_btn = ttk.Button(
            left, text="Auswahl aufheben", command=self._clear_selection
        )
        self.clear_btn.pack(side="left", padx=(6, 0))
        self.refresh_btn = ttk.Button(
            left, text="⟳ Aktualisieren", command=self.refresh
        )
        self.refresh_btn.pack(side="left", padx=(6, 0))

        right = ttk.Frame(footer)
        right.grid(row=1, column=1, sticky="e")
        ttk.Button(right, text="Schließen", command=self.close).pack(side="left")

        actions = ttk.Frame(footer)
        actions.grid(row=2, column=0, columnspan=2, sticky="ew", pady=(8, 0))
        self.start_btn = ttk.Button(
            actions, text="▶ Start", command=lambda: self._on_action("start")
        )
        self.start_btn.pack(side="left")
        self.stop_btn = ttk.Button(
            actions, text="■ Stop", command=lambda: self._on_action("stop")
        )
        self.stop_btn.pack(side="left", padx=(6, 0))
        self.restart_btn = ttk.Button(
            actions, text="⟳ Neustart", command=lambda: self._on_action("restart")
        )
        self.restart_btn.pack(side="left", padx=(6, 0))
        self.logs_btn = ttk.Button(actions, text="Logs…", command=self._on_logs)
        self.logs_btn.pack(side="left", padx=(16, 0))
        self.ssh_btn = ttk.Button(
            actions, text="SSH-Befehl kopieren", command=self._on_ssh
        )
        self.ssh_btn.pack(side="left", padx=(6, 0))
        self.delete_btn = ttk.Button(
            actions,
            text="Löschen…",
            style="Danger.TButton",
            command=lambda: self._on_action("delete"),
        )
        self.delete_btn.pack(side="right")

        self.win.grab_set()
        self.win.after(100, self._poll_queue)
        self.refresh()

    def _clear_list(self) -> None:
        for child in self.inner.winfo_children():
            child.destroy()

    def _show_loading(self) -> None:
        self._pods = []
        self._vars.clear()
        self._clear_list()
        ttk.Label(
            self.inner,
            text="Lade Pods von Runpod …",
            style="Dim.TLabel",
        ).pack(anchor="w", padx=12, pady=18)

    def _show_error(self, message: str) -> None:
        self._pods = []
        self._vars.clear()
        self._clear_list()
        ttk.Label(
            self.inner,
            text=f"Fehler beim Laden der Pods:\n{message}",
            style="Error.TLabel",
            justify="left",
            wraplength=780,
        ).pack(anchor="w", padx=12, pady=18)
        self.summary_label.configure(
            style="Error.TLabel", text="Pods konnten nicht geladen werden."
        )

    def refresh(self) -> None:
        if self._closed or self._loading:
            return
        self._loading = True
        self._show_loading()
        self.summary_label.configure(style="Dim.TLabel", text="Lade Pods …")
        self._update_controls()

        def worker() -> None:
            try:
                pods = fetch_pods()
            except Exception as err:  # noqa: BLE001
                self._queue.put(("error", str(err)))
            else:
                self._queue.put(("ok", pods))

        threading.Thread(target=worker, daemon=True).start()

    def _poll_queue(self) -> None:
        if self._closed:
            return
        try:
            while True:
                kind, payload = self._queue.get_nowait()
                if kind in ("ok", "error"):
                    self._loading = False
                if kind == "ok":
                    self._populate(list(payload))  # type: ignore[arg-type]
                elif kind == "error":
                    self._show_error(str(payload))
                elif kind == "logs":
                    title, text = payload  # type: ignore[misc]
                    self.app._show_instructions(str(title), str(text))
                    self.summary_label.configure(style="Dim.TLabel", text="")
                self._update_controls()
        except queue.Empty:
            pass
        if not self._closed:
            self.win.after(100, self._poll_queue)

    def _populate(self, pods: list[PodInfo]) -> None:
        self._pods = pods
        self._vars.clear()
        self._clear_list()
        if not pods:
            ttk.Label(
                self.inner,
                text="Keine Pods im Account gefunden.",
                style="Dim.TLabel",
            ).pack(anchor="w", padx=12, pady=18)
            self._on_selection_change()
            return
        ordered = sorted(
            pods,
            key=lambda p: (0 if _pod_is_active(p) else 1, p.name.lower(), p.id),
        )
        for pod in ordered:
            var = tk.BooleanVar(value=False)
            self._vars[pod.id] = var
            card = ttk.Frame(self.inner, padding=(8, 6), relief="solid", borderwidth=1)
            card.pack(fill="x", padx=4, pady=4)
            card.columnconfigure(1, weight=1)
            cb = ttk.Checkbutton(card, variable=var, command=self._on_selection_change)
            cb.grid(row=0, column=0, rowspan=2, sticky="n", padx=(0, 10))
            name_label = ttk.Label(
                card, text=pod.name, font=(self.app.font_family, 10, "bold")
            )
            name_label.grid(row=0, column=1, sticky="w")
            state = pod.runtime_status or pod.desired_status or "—"
            if pod.desired_status:
                state += f" / {pod.desired_status}"
            meta_parts = [f"ID {pod.id}", f"Status {state}"]
            if pod.gpu_id:
                meta_parts.append(pod.gpu_id)
            if pod.cost_per_hr:
                meta_parts.append(f"${pod.cost_per_hr:.2f}/h")
            profile = profile_for_pod(pod, self.app.all_profiles)
            if profile is not None:
                meta_parts.append(f"Profil {profile.key} ({profile.engine})")
            else:
                meta_parts.append("fremder Pod")
            meta_label = ttk.Label(
                card, text="  ·  ".join(meta_parts), style="Dim.TLabel"
            )
            meta_label.grid(row=1, column=1, sticky="w")

            def toggle(_event=None, variable=var) -> None:
                variable.set(not variable.get())
                self._on_selection_change()

            for widget in (card, name_label, meta_label):
                widget.bind("<Button-1>", toggle)
        self._on_selection_change()

    def _selected_pods(self) -> list[PodInfo]:
        return [
            pod
            for pod in self._pods
            if self._vars.get(pod.id) is not None and self._vars[pod.id].get()
        ]

    def _select_all(self) -> None:
        for var in self._vars.values():
            var.set(True)
        self._on_selection_change()

    def _clear_selection(self) -> None:
        for var in self._vars.values():
            var.set(False)
        self._on_selection_change()

    def _update_controls(self) -> None:
        selected = self._selected_pods()
        has_pods = bool(self._pods) and not self._loading
        for button in (self.select_all_btn, self.clear_btn):
            button.configure(state="normal" if has_pods else "disabled")
        self.refresh_btn.configure(state="disabled" if self._loading else "normal")
        all_stopped = bool(selected) and all(
            p.desired_status.strip().upper() in ("EXITED", "STOPPED", "TERMINATED")
            for p in selected
        )
        all_running = bool(selected) and all(
            p.desired_status.strip().upper() == "RUNNING" for p in selected
        )
        self.start_btn.configure(state="normal" if all_stopped else "disabled")
        self.stop_btn.configure(state="normal" if all_running else "disabled")
        self.restart_btn.configure(state="normal" if all_running else "disabled")
        self.delete_btn.configure(
            state="normal" if selected and not self._loading else "disabled"
        )
        single = len(selected) == 1 and not self._loading
        self.logs_btn.configure(state="normal" if single else "disabled")
        self.ssh_btn.configure(state="normal" if single else "disabled")

    def _on_selection_change(self) -> None:
        selected = self._selected_pods()
        if not self._loading:
            self.summary_label.configure(
                style="Dim.TLabel",
                text=f"{len(self._pods)} Pod(s) · {len(selected)} ausgewählt",
            )
        self._update_controls()

    def _on_action(self, action: str) -> None:
        selected = self._selected_pods()
        if not selected or self._loading:
            return
        if action == "delete":
            lines = [
                f"  • {p.name} ({p.id}) — {p.runtime_status or p.desired_status or '—'}"
                for p in selected
            ]
            notes = []
            for pod in selected:
                profile = profile_for_pod(pod, self.app.all_profiles)
                if profile is not None:
                    notes.append(f"  {pod.name}: Profil {profile.key} ({profile.engine})")
            text = (
                "Diese Pods werden gelöscht (Volume bleibt erhalten):\n\n"
                + "\n".join(lines)
                + "\n\n"
            )
            if notes:
                text += "Achtung, laufende Deployment-Pods:\n" + "\n".join(notes) + "\n\n"
            text += "Wirklich löschen?"
            if not messagebox.askyesno(
                "Pods löschen", text, parent=self.win, icon="warning"
            ):
                return
        self.close()
        self.app.start_pod_action(action, selected)

    def _on_logs(self) -> None:
        selected = self._selected_pods()
        if len(selected) != 1:
            return
        pod = selected[0]
        self.summary_label.configure(
            style="Dim.TLabel", text=f"Lade Logs von {pod.name} …"
        )

        def worker() -> None:
            try:
                result = subprocess.run(
                    [resolve_runpodctl(), "pod", "logs", pod.id],
                    cwd=str(REPO),
                    env=build_env(),
                    capture_output=True,
                    text=True,
                    timeout=30,
                    check=False,
                )
                text = (result.stdout or "") + (
                    ("\n--- stderr ---\n" + result.stderr) if result.stderr else ""
                )
                lines = text.splitlines()
                if len(lines) > 400:
                    lines = lines[-400:]
                text = "\n".join(lines) or "(keine Ausgabe)"
            except Exception as err:  # noqa: BLE001
                text = f"Logs nicht abrufbar: {err}"
            self._queue.put(("logs", (f"Logs — {pod.name} ({pod.id})", text)))

        threading.Thread(target=worker, daemon=True).start()

    def _on_ssh(self) -> None:
        selected = self._selected_pods()
        if len(selected) != 1:
            return
        pod = selected[0]
        try:
            result = subprocess.run(
                [resolve_runpodctl(), "ssh", "info", pod.id, "-o", "json"],
                cwd=str(REPO),
                env=build_env(),
                capture_output=True,
                text=True,
                timeout=15,
                check=False,
            )
            info = json.loads(result.stdout) if result.returncode == 0 else {}
        except Exception as err:  # noqa: BLE001
            info = {}
            self.summary_label.configure(
                style="Error.TLabel", text=f"SSH-Info fehlgeschlagen: {err}"
            )
            return
        command = info.get("ssh_command") or ""
        if not command and info.get("ip") and info.get("port"):
            key = (info.get("ssh_key") or {}).get("path") or "~/.runpod/ssh/runpodctl-ssh-key"
            command = f"ssh -i {key} root@{info['ip']} -p {info['port']}"
        if not command:
            self.summary_label.configure(
                style="Error.TLabel", text="Keine SSH-Info für diesen Pod verfügbar"
            )
            return
        try:
            self.win.clipboard_clear()
            self.win.clipboard_append(command)
            self.summary_label.configure(
                style="Dim.TLabel", text=f"SSH-Befehl kopiert: {command}"
            )
        except tk.TclError as err:
            self.summary_label.configure(
                style="Error.TLabel", text=f"Kopieren fehlgeschlagen: {err} — {command}"
            )

    def close(self) -> None:
        if self._closed:
            return
        self._closed = True
        try:
            self.win.grab_release()
        except tk.TclError:
            pass
        self.win.destroy()


class VolumeDeleteDialog:
    """Listet alle Network Volumes: auswählen, vergrößern oder löschen."""

    def __init__(self, app: CockpitApp) -> None:
        self.app = app
        self.win = tk.Toplevel(app.root)
        self.win.title("Volumes — Network Volumes")
        self.win.geometry("800x520")
        self.win.minsize(660, 420)
        self.win.configure(bg=app.bg_color)
        self.win.transient(app.root)
        self.win.protocol("WM_DELETE_WINDOW", self.close)
        self.win.columnconfigure(0, weight=1)
        self.win.rowconfigure(1, weight=1)
        self._closed = False
        self._loading = False
        self._queue: "queue.Queue[tuple[str, object]]" = queue.Queue()
        self._volumes: list[VolumeInfo] = []
        self._vars: dict[str, tk.BooleanVar] = {}

        head = ttk.Frame(self.win, padding=(14, 12, 14, 6))
        head.grid(row=0, column=0, sticky="ew")
        ttk.Label(
            head,
            text="Network Volumes",
            font=(app.font_family, 13, "bold"),
        ).pack(anchor="w")
        ttk.Label(
            head,
            text=(
                "Alle Network Volumes deines Runpod-Accounts. Volume auswählen, "
                "dann „Ausgewähltes vergrößern…“ (nur größer möglich) oder "
                "„Ausgewählte löschen…“ (unwiderruflich) klicken."
            ),
            style="Dim.TLabel",
            wraplength=760,
            justify="left",
        ).pack(anchor="w", pady=(2, 0))

        list_frame = ttk.LabelFrame(self.win, text="Volumes", padding=8)
        list_frame.grid(row=1, column=0, sticky="nsew", padx=14)
        list_frame.columnconfigure(0, weight=1)
        list_frame.rowconfigure(0, weight=1)
        self.canvas = tk.Canvas(
            list_frame, highlightthickness=0, background=app.bg_color
        )
        self.canvas.grid(row=0, column=0, sticky="nsew")
        scroll = ttk.Scrollbar(list_frame, orient="vertical", command=self.canvas.yview)
        scroll.grid(row=0, column=1, sticky="ns")
        self.canvas.configure(yscrollcommand=scroll.set)
        self.inner = ttk.Frame(self.canvas)
        self._inner_window = self.canvas.create_window(
            (0, 0), window=self.inner, anchor="nw"
        )
        self.inner.bind(
            "<Configure>",
            lambda _e: self.canvas.configure(scrollregion=self.canvas.bbox("all")),
        )
        self.canvas.bind(
            "<Configure>",
            lambda e: self.canvas.itemconfigure(self._inner_window, width=e.width),
        )

        footer = ttk.Frame(self.win, padding=(14, 8, 14, 12))
        footer.grid(row=2, column=0, sticky="ew")
        footer.columnconfigure(0, weight=1)
        self.summary_label = ttk.Label(
            footer, text="", style="Dim.TLabel", anchor="w"
        )
        self.summary_label.grid(row=0, column=0, columnspan=2, sticky="ew", pady=(0, 6))

        left = ttk.Frame(footer)
        left.grid(row=1, column=0, sticky="w")
        self.select_all_btn = ttk.Button(
            left, text="Alle auswählen", command=self._select_all
        )
        self.select_all_btn.pack(side="left")
        self.clear_btn = ttk.Button(
            left, text="Auswahl aufheben", command=self._clear_selection
        )
        self.clear_btn.pack(side="left", padx=(6, 0))
        self.refresh_btn = ttk.Button(
            left, text="⟳ Aktualisieren", command=self.refresh
        )
        self.refresh_btn.pack(side="left", padx=(6, 0))

        right = ttk.Frame(footer)
        right.grid(row=1, column=1, sticky="e")
        self.grow_btn = ttk.Button(
            right,
            text="Ausgewähltes vergrößern…",
            command=self._on_grow,
            state="disabled",
        )
        self.grow_btn.pack(side="left")
        self.delete_btn = ttk.Button(
            right,
            text="Ausgewählte löschen…",
            style="Danger.TButton",
            command=self._on_delete,
            state="disabled",
        )
        self.delete_btn.pack(side="left", padx=(6, 0))
        ttk.Button(right, text="Schließen", command=self.close).pack(
            side="left", padx=(6, 0)
        )

        self.win.grab_set()
        self.win.after(100, self._poll_queue)
        self.refresh()

    def _clear_list(self) -> None:
        for child in self.inner.winfo_children():
            child.destroy()

    def _show_loading(self) -> None:
        self._volumes = []
        self._vars.clear()
        self._clear_list()
        ttk.Label(
            self.inner,
            text="Lade Network Volumes von Runpod …",
            style="Dim.TLabel",
        ).pack(anchor="w", padx=12, pady=18)

    def _show_error(self, message: str) -> None:
        self._volumes = []
        self._vars.clear()
        self._clear_list()
        ttk.Label(
            self.inner,
            text=f"Fehler beim Laden der Volumes:\n{message}",
            style="Error.TLabel",
            justify="left",
            wraplength=700,
        ).pack(anchor="w", padx=12, pady=18)
        self.summary_label.configure(
            style="Error.TLabel", text="Volumes konnten nicht geladen werden."
        )

    def refresh(self) -> None:
        if self._closed or self._loading:
            return
        self._loading = True
        self._show_loading()
        self.summary_label.configure(style="Dim.TLabel", text="Lade Volumes …")
        self._update_controls()

        def worker() -> None:
            try:
                volumes = fetch_volumes()
            except Exception as err:  # noqa: BLE001 - Fehler im Dialog zeigen
                self._queue.put(("error", str(err)))
            else:
                self._queue.put(("ok", volumes))

        threading.Thread(target=worker, daemon=True).start()

    def _poll_queue(self) -> None:
        if self._closed:
            return
        try:
            while True:
                kind, payload = self._queue.get_nowait()
                self._loading = False
                if kind == "ok":
                    self._populate(list(payload))  # type: ignore[arg-type]
                else:
                    self._show_error(str(payload))
                self._update_controls()
        except queue.Empty:
            pass
        if not self._closed:
            self.win.after(100, self._poll_queue)

    def _populate(self, volumes: list[VolumeInfo]) -> None:
        self._volumes = volumes
        self._vars.clear()
        self._clear_list()
        if not volumes:
            ttk.Label(
                self.inner,
                text="Keine Network Volumes im Account gefunden.",
                style="Dim.TLabel",
            ).pack(anchor="w", padx=12, pady=18)
            self._on_selection_change()
            return
        for volume in volumes:
            var = tk.BooleanVar(value=False)
            self._vars[volume.id] = var
            card = ttk.Frame(self.inner, padding=(8, 6), relief="solid", borderwidth=1)
            card.pack(fill="x", padx=4, pady=4)
            card.columnconfigure(1, weight=1)
            cb = ttk.Checkbutton(card, variable=var, command=self._on_selection_change)
            cb.grid(row=0, column=0, rowspan=2, sticky="n", padx=(0, 10))
            name_label = ttk.Label(
                card, text=volume.name, font=(self.app.font_family, 10, "bold")
            )
            name_label.grid(row=0, column=1, sticky="w")
            meta = (
                f"ID {volume.id}   ·   {volume.size_gb} GB   ·   "
                f"{volume.data_center or '—'}"
            )
            meta_label = ttk.Label(card, text=meta, style="Dim.TLabel")
            meta_label.grid(row=1, column=1, sticky="w")
            profiles = self.app.profiles_for_volume(volume.name)
            if profiles:
                ttk.Label(
                    card,
                    text="Profil(e): " + ", ".join(profiles),
                    style="Warn.TLabel",
                ).grid(row=2, column=1, sticky="w", pady=(2, 0))

            def toggle(_event=None, variable=var) -> None:
                variable.set(not variable.get())
                self._on_selection_change()

            for widget in (card, name_label, meta_label):
                widget.bind("<Button-1>", toggle)
        self._on_selection_change()

    def _selected_volumes(self) -> list[VolumeInfo]:
        return [
            volume
            for volume in self._volumes
            if self._vars.get(volume.id) is not None and self._vars[volume.id].get()
        ]

    def _select_all(self) -> None:
        for var in self._vars.values():
            var.set(True)
        self._on_selection_change()

    def _clear_selection(self) -> None:
        for var in self._vars.values():
            var.set(False)
        self._on_selection_change()

    def _update_controls(self) -> None:
        selected = self._selected_volumes()
        has_volumes = bool(self._volumes) and not self._loading
        for button in (self.select_all_btn, self.clear_btn):
            button.configure(state="normal" if has_volumes else "disabled")
        self.refresh_btn.configure(
            state="disabled" if self._loading else "normal"
        )
        self.delete_btn.configure(
            state="normal" if selected and not self._loading else "disabled"
        )
        self.grow_btn.configure(
            state="normal" if len(selected) == 1 and not self._loading else "disabled"
        )

    def _on_selection_change(self) -> None:
        selected = self._selected_volumes()
        if not self._loading:
            self.summary_label.configure(
                style="Dim.TLabel",
                text=(
                    f"{len(self._volumes)} Volume(s) · "
                    f"{len(selected)} ausgewählt"
                ),
            )
        self._update_controls()

    def _on_grow(self) -> None:
        selected = self._selected_volumes()
        if len(selected) != 1 or self._loading:
            return
        volume = selected[0]
        new_size = simpledialog.askinteger(
            "Volume vergrößern",
            f"Volume: {volume.name} ({volume.id})\n"
            f"AKTUELL: {volume.size_gb} GB ({volume.data_center or '—'})\n\n"
            "Neue Größe in GB (nur vergrößern möglich):",
            parent=self.win,
            initialvalue=volume.size_gb + 20,
            minvalue=volume.size_gb + 1,
            maxvalue=4096,
        )
        if new_size is None:
            return
        extra = max(0, new_size - volume.size_gb)
        if not messagebox.askyesno(
            "Volume vergrößern bestätigen",
            f"Volume '{volume.name}' ({volume.id}) von {volume.size_gb} GB "
            f"auf {new_size} GB vergrößern?\n\n"
            f"Mehrkosten: ca. ${extra * 0.07:.2f}/Monat ({extra} GB à ~$0,07).\n"
            "Ein Verkleinern ist später nicht möglich.",
            parent=self.win,
        ):
            return
        self.close()
        self.app.start_grow_volume(volume, new_size)

    def _on_delete(self) -> None:
        selected = self._selected_volumes()
        if not selected or self._loading:
            return
        lines = [
            f"  • {v.name}\n    ID {v.id} · {v.size_gb} GB · {v.data_center or '—'}"
            for v in selected
        ]
        notes = []
        for volume in selected:
            profiles = self.app.profiles_for_volume(volume.name)
            if profiles:
                notes.append(f"  {volume.name}: {', '.join(profiles)}")
        text = (
            "ACHTUNG: Diese Network Volumes werden UNWIDERRUFLICH gelöscht —\n"
            "inklusive aller Modelle, Caches und Daten:\n\n"
            + "\n".join(lines)
            + "\n\n"
        )
        if notes:
            text += (
                "Diese Volumes sind in Profilen dieses Repos eingetragen:\n"
                + "\n".join(notes)
                + "\nLaufende Pods vorher stoppen!\n\n"
            )
        else:
            text += "Hinweis: Hängt ein Volume an einem laufenden Pod, vorher den Pod stoppen.\n\n"
        text += "Zum Fortfahren 'yes' eingeben:"
        answer = simpledialog.askstring(
            "Volume-Löschung bestätigen", text, parent=self.win
        )
        if answer != "yes":
            self.app._append_log(
                "Volume-Löschung abgebrochen (Bestätigung nicht 'yes')."
            )
            return
        self.close()
        self.app.start_delete_volumes(selected)

    def close(self) -> None:
        if self._closed:
            return
        self._closed = True
        try:
            self.win.grab_release()
        except tk.TclError:
            pass
        self.win.destroy()


def _desktop_quote(arg: str) -> str:
    arg = arg.replace("%", "%%")
    if any(ch in arg for ch in ' \t\n"\'\\'):
        arg = '"' + arg.replace("\\", "\\\\").replace('"', '\\"') + '"'
    return arg


def desktop_entry_text(repo: Path = REPO) -> str:
    """Inhalt der .desktop-Datei für den Anwendungsstarter."""
    python = sys.executable or "python3"
    exec_line = f"{_desktop_quote(python)} {_desktop_quote(str(repo / 'cockpit.py'))}"
    icon_path = repo / "assets" / "runpod-icon.png"
    icon_value = str(icon_path) if icon_path.is_file() else "utilities-terminal"
    return (
        "[Desktop Entry]\n"
        "Type=Application\n"
        "Version=1.0\n"
        "Name=Runpod Cockpit\n"
        "Comment=Runpod-Deployments (LLM, ComfyUI, …) starten, beobachten und stoppen\n"
        f"Exec={exec_line}\n"
        f"Path={repo}\n"
        f"Icon={icon_value}\n"
        "Terminal=false\n"
        "Categories=Utility;\n"
        "StartupNotify=true\n"
    )


def install_desktop_entry(
    repo: Path = REPO, applications_dir: Path | None = None
) -> Path:
    """Legt den Starter unter ~/.local/share/applications ab."""
    if applications_dir is None:
        applications_dir = Path.home() / ".local" / "share" / "applications"
    applications_dir.mkdir(parents=True, exist_ok=True)
    target = applications_dir / "runpod-cockpit.desktop"
    target.write_text(desktop_entry_text(repo), encoding="utf-8")
    target.chmod(0o755)
    return target


def main(argv: list[str] | None = None) -> int:
    args = list(sys.argv[1:] if argv is None else argv)
    if args == ["--install-desktop"]:
        target = install_desktop_entry()
        print(f"Desktop-Starter installiert: {target}")
        return 0
    if args in (["-h"], ["--help"]):
        print("Aufruf: ./cockpit.py [--install-desktop]")
        print("  --install-desktop  legt runpod-cockpit.desktop im Anwendungsmenü ab")
        return 0
    if args:
        print(f"Unbekannte Argumente: {' '.join(args)}", file=sys.stderr)
        return 2
    if tk is None:
        print(
            "Cockpit braucht Tkinter (Paket python3-tk). "
            f"Import-Fehler: {_TK_IMPORT_ERROR}",
            file=sys.stderr,
        )
        return 1
    if not project_roots(REPO):
        print(
            "Warnung: keine Runpod-Projekte gefunden (erwartet ../runpod-llm "
            "und ../runpod/comfyui oder RUNPOD_COCKPIT_PROJECTS).",
            file=sys.stderr,
        )
    root = tk.Tk()
    CockpitApp(root)
    root.mainloop()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
