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
import math
import os
import queue
import re
import shutil
import signal
import subprocess
import sys
import threading
import time
import webbrowser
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
LOG_URL = re.compile(r'''\bhttps?://[^\s<>"'`\x00-\x1f]+''', re.IGNORECASE)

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
    opencode_url = (
        values.get("STRATA_OPENCODE_BASEURL")
        or values.get("LLAMACPP_OPENCODE_BASEURL")
        or values.get("VLLM_OPENCODE_BASEURL", "")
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


def profile_info_text(profile: Profile, *, compact: bool = False) -> str:
    parts = [] if compact else [f"Gruppe: {profile.group}"]
    if profile.engine and not compact:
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
    pod_starting = pod.upper().startswith("STARTET")
    tunnel_ready = tunnel.upper().startswith(("BEREIT", "NICHT NÖTIG"))
    tunnel_missing = tunnel.upper().startswith("NICHT BEREIT")
    tunnel_not_needed = tunnel.upper().startswith("NICHT NÖTIG")
    pod_running = selected_active or "Pod läuft" in pod or pod_starting

    if volume_full:
        label = "POD läuft, Volume voll" if pod_running else "Volume voll, kein POD aktiv"
        if selected is not None and selected.volume:
            label += f" ({selected.volume})"
        return ("orange", label + extra_suffix, "volume", None)

    if pod_starting:
        detail = pod.split("—", 1)[1].strip() if "—" in pod else pod
        return (
            "starting",
            f"Start läuft — {profile_text}: {detail}{extra_suffix}",
            None,
            None,
        )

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
    "ist kein llama.cpp-Profil",
    "ist kein vLLM-Profil",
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


def format_elapsed(seconds: float) -> str:
    """Formatiert eine Laufzeit als m:ss (für die Statuszeile)."""
    total = max(0, int(seconds))
    return f"{total // 60}:{total % 60:02d}"


def format_busy_state(label: str, elapsed: float, *, long_running: bool) -> str:
    """Statuszeile während einer laufenden Aktion, mit Laufzeit/Hinweis."""
    text = f"{label} — läuft seit {format_elapsed(elapsed)}"
    if long_running:
        text += " · läuft noch, Details im Log unten"
    return text


class CockpitApp:
    def __init__(self, root: "tk.Tk") -> None:
        self.root = root
        self.root.title("Runpod Cockpit")
        self.root.geometry("1180x820")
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
        self._busy_label = ""
        self._busy_started_at: float | None = None
        self._busy_timer: str | None = None
        self._wave_job: str | None = None
        self._wave_phase = 0.0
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
    # Background, surface, input, border, accent, secondary accent
    THEMES = {
        "Aurora": ("#080e19", "#111c2d", "#1b2b41", "#2a3b54", "#56f2d0", "#839fff"),
        "Darkmode": ("#050505", "#141414", "#242424", "#393939", "#b4f797", "#dedede"),
        "Papier": ("#202932", "#303d49", "#415263", "#526578", "#a3d9ff", "#d8eaff"),
    }

    def _build_style(self) -> None:
        self.style = ttk.Style(self.root)
        self.style.theme_use("clam")
        self.font_family = tkfont.nametofont("TkDefaultFont").actual("family")
        self.theme_file = Path(os.getenv("XDG_CONFIG_HOME") or Path.home() / ".config") / "runpod-cockpit/theme"
        try:
            name = self.theme_file.read_text().strip()
        except (OSError, UnicodeError):
            name = ""
        self.theme_var = tk.StringVar(value=name if name in self.THEMES else "Aurora")
        self._apply_theme()

    def _apply_theme(self, event=None) -> None:
        name = self.theme_var.get()
        bg, panel, field, edge, accent, secondary = self.THEMES[name]
        self.bg_color, self.panel_color, self.accent_color = bg, panel, accent
        self.fg_color, self.muted_color = fg, muted = "#f1f5ff", "#a2aec3"
        self.root.configure(bg=bg)
        style = self.style
        bold = (self.font_family, 10, "bold")
        style.configure(".", background=bg, foreground=fg, fieldbackground=field,
                        bordercolor=edge, lightcolor=edge, darkcolor=edge, focuscolor=secondary)
        style.configure("Card.TFrame", background=panel)
        style.configure("Line.TFrame", background=edge)
        style.configure("Dim.TLabel", foreground=muted)
        style.configure("Warn.TLabel", foreground="#ffbf69")
        style.configure("Error.TLabel", foreground="#ff8799")
        style.configure("Card.TLabel", background=panel, foreground=muted)
        style.configure("Title.Card.TLabel", font=bold, foreground=fg)
        compact = name == "Darkmode"
        paper = name == "Papier"
        mono = tkfont.nametofont("TkFixedFont").actual("family")
        style.configure("Metric.Card.TLabel", font=(mono, 11, "bold") if compact else (self.font_family, 16, "bold"), foreground=fg)
        style.configure("Console.TFrame", background="#f4f6f8" if paper else panel)
        style.configure("Console.TLabel", background="#f4f6f8" if paper else panel,
                        foreground="#23384b" if paper else fg, font=(mono, 10, "bold") if compact else bold)
        style.configure("Balance.Metric.Card.TLabel", foreground=accent)
        style.configure("Badge.TLabel", background=field, foreground=secondary, padding=(9, 5), font=bold)
        style.configure("TButton", padding=(10, 6), width=0, relief="flat")
        for key, base, ink, hover in (
            ("TButton", field, fg, edge), ("Accent.TButton", accent, bg, fg),
            ("Danger.TButton", "#39212f", "#ff99a8", "#582737"),
        ):
            style.configure(key, background=base, foreground=ink, borderwidth=0,
                            font=bold if key == "Accent.TButton" else "TkDefaultFont")
            style.map(key, background=[("disabled", field), ("pressed", secondary), ("active", hover)],
                      foreground=[("disabled", "#8190a9"), ("pressed", bg)])
        for key in ("TCombobox", "TSpinbox"):
            style.configure(key, padding=5, background=field, arrowcolor=accent,
                            lightcolor=field, darkcolor=field, selectbackground=field, selectforeground=fg)
            style.map(key, fieldbackground=[("readonly", field)], foreground=[("disabled", muted), ("readonly", fg)],
                      bordercolor=[("focus", accent), ("active", secondary)], background=[("active", edge)])
        for option, value in (("background", field), ("foreground", fg), ("selectBackground", accent), ("selectForeground", bg)):
            self.root.option_add(f"*TCombobox*Listbox.{option}", value)
        style.configure("Card.TCheckbutton", background=panel, foreground=muted, indicatorbackground=field)
        style.map("Card.TCheckbutton", background=[("active", panel)], foreground=[("active", fg)],
                  indicatorbackground=[("selected", accent), ("!selected", field)])
        style.configure("Vertical.TScrollbar", background=edge, troughcolor=panel, arrowcolor=muted,
                        bordercolor=panel, width=11, arrowsize=11)
        style.map("Vertical.TScrollbar", background=[("active", secondary), ("!active", edge)])
        if event is not None:
            self._layout_theme()
            self._render_top_status()
            try:
                self.theme_file.parent.mkdir(parents=True, exist_ok=True)
                self.theme_file.write_text(name)
            except OSError as exc:
                self._append_log(f"Design konnte nicht gespeichert werden: {exc}")

    def _layout_theme(self) -> None:
        name = self.theme_var.get()
        compact = name == "Darkmode"
        paper = name == "Papier"
        _, panel, _, edge, accent, _ = self.THEMES[name]
        self._draw_banner()
        self._draw_metrics()
        short_titles = ("Guthaben", "Podkosten", "Pro Stunde", "Limit")
        for i, (icon, label) in enumerate(zip(self.metric_icons, self.metrics)):
            card = label.master
            card.master.grid_configure(padx=(0 if compact or not i else 10, 0))
            card.configure(padding=(9, 8) if compact else (15, 11))
            self.metric_titles[i].configure(text=short_titles[i] if compact else self.METRIC_TITLES[i])
            if compact:
                icon.grid_remove()
                label.grid_configure(row=0, column=1, sticky="e", pady=0)
            else:
                icon.grid()
                label.grid_configure(row=1, column=0, sticky="w", pady=(3, 0))

        status_width = 3 if compact else 5 if paper else 4
        self.consoles.columnconfigure(0, weight=status_width)
        self.consoles.columnconfigure(1, weight=10 - status_width)
        for widget in (self.status_text, self.log_text):
            surface, ink, highlight, selection = panel, self.fg_color, accent, edge
            if paper:
                surface = "#e5ebf0" if widget is self.status_text else "#ffffff"
                ink, highlight, selection = "#142230", "#005b88", "#b4dbff"
            elif compact:
                surface, ink = "#050505", "#d7e1d4"
            inset = 10 if paper else 6 if compact else 1
            widget.configure(bg=surface, fg=ink, selectbackground=selection, selectforeground=ink,
                             padx=inset, pady=inset, spacing3=1 if compact else 5 if paper else 4)
            widget.tag_configure("highlight", foreground=highlight)
        self.log_text.tag_configure("url", foreground="#005ba1" if paper else "#83ceff", underline=True)
        self.log_text.tag_raise("sel")

    def _draw_banner(self, event=None) -> None:
        self._stop_wave()
        canvas = self.banner
        canvas.delete("all")
        bg, _, _, _, accent, secondary = self.THEMES[self.theme_var.get()]
        canvas.configure(bg=bg)
        w, h = canvas.winfo_width(), canvas.winfo_height()
        if self.theme_var.get() == "Darkmode":
            if canvas.winfo_ismapped():
                self._wave_lines = [canvas.create_line(0, 0, 1, 1, smooth=True, splinesteps=3)
                                    for _ in range(11)]
                self._wave_color = None
                self._wave_time = time.monotonic()
                self._animate_wave()
            return
        if self.theme_var.get() == "Papier":
            for x in range(4, w, 12):
                for y in range(-12, 13, 12):
                    canvas.create_oval(x, h//2+y, x+2, h//2+y+2, fill=accent, outline="")
            return
        # Two interwoven wave fronts, drawn only on resize or theme change.
        for i in range(17):
            t = i / 16
            color = "#" + "".join(
                f"{round(int(accent[k:k+2], 16) * (1-t) + int(secondary[k:k+2], 16) * t):02x}"
                for k in (1, 3, 5)
            )
            points = []
            for j in range(121):
                x = j / 120
                y = .58 + math.sin(math.pi*x)**2 * (.34*math.sin(10*x + 2*t) + .14*math.cos(5*x - 4*t))
                points.extend((x*w, y*h))
            canvas.create_line(points, fill=color)

    def _stop_wave(self, event=None) -> None:
        if self._wave_job is not None:
            self.root.after_cancel(self._wave_job)
            self._wave_job = None

    def _animate_wave(self) -> None:
        # Statussignal, keine gemessene GPU-Auslastung.
        if self.busy or self._status_state == "starting":
            color, speed, amplitude = (77, 213, 255), 4.8, .44
        elif self._status_state == "orange":
            color, speed, amplitude = (255, 167, 72), 1.6, .32
        elif self._status_state == "green" or any(_pod_is_active(p) for p in self._pods):
            color, speed, amplitude = (155, 255, 126), 2.4, .37
        else:
            color, speed, amplitude = (136, 158, 165), .75, .12

        now = time.monotonic()
        self._wave_phase += min(now - self._wave_time, .12) * speed
        self._wave_time = now
        phase = self._wave_phase
        canvas = self.banner
        w, h = canvas.winfo_width(), canvas.winfo_height()
        if color != self._wave_color:
            for i, line in enumerate(self._wave_lines):
                brightness = .18 + .82 * (1 - i / 10) ** 2
                ink = "#" + "".join(f"{round(c * brightness):02x}" for c in color)
                canvas.itemconfigure(line, fill=ink)
            canvas.tag_raise(self._wave_lines[0])
            self._wave_color = color

        # Auslaufende Enden und leicht versetzte Wellen bilden ein Lichtband.
        count = max(32, min(96, w // 6))
        points = [[] for _ in self._wave_lines]
        for j in range(count + 1):
            x = j / count
            envelope = h * amplitude * math.sin(math.pi * x)
            for i, path in enumerate(points):
                wave = .68 * math.sin(15*x - phase + i*.21) + .32 * math.sin(23*x - 1.7*phase - i*.16)
                path.extend((x*w, h/2 + envelope*wave))
        for line, path in zip(self._wave_lines, points):
            canvas.coords(line, *path)
        self._wave_job = self.root.after(65 if speed < 1 else 33, self._animate_wave)

    def _draw_metrics(self) -> None:
        _, panel, field, _, accent, secondary = self.THEMES[self.theme_var.get()]
        for i, icon in enumerate(self.metric_icons):
            icon.delete("all")
            icon.configure(bg=panel)
            ink = accent if i == 0 else secondary
            icon.create_oval(1, 1, 39, 39, fill=field, outline="")
            if i == 0:
                icon.create_rectangle(10, 13, 30, 27, outline=ink, width=2)
                icon.create_line(10, 18, 30, 18, fill=ink, width=2)
                icon.create_line(14, 23, 19, 23, fill=ink, width=2)
            elif i == 1:
                for y in (11, 22):
                    icon.create_rectangle(10, y, 30, y + 7, outline=ink, width=2)
                    icon.create_line(14, y + 3, 17, y + 3, fill=ink, width=2)
            elif i == 2:
                icon.create_line(8, 21, 14, 21, 18, 11, 22, 29, 26, 21, 32, 21, fill=ink, width=2)
            else:
                icon.create_arc(10, 12, 30, 32, start=-25, extent=230, style="arc", outline=ink, width=2)
                icon.create_line(20, 23, 25, 17, fill=ink, width=2)

    def _card(self, parent, **grid):
        border = ttk.Frame(parent, style="Line.TFrame", padding=1)
        border.grid(sticky="nsew", **grid)
        card = ttk.Frame(border, style="Card.TFrame", padding=(15, 11))
        card.pack(fill="both", expand=True)
        return card

    METRIC_TITLES = ("Guthaben", "Aktive Pods bisher", "Verbrauch / Stunde", "Ausgabenlimit")

    def _build_ui(self) -> None:
        outer = ttk.Frame(self.root, padding=(20, 8, 20, 12))
        outer.pack(fill="both", expand=True)
        outer.columnconfigure(0, weight=1)
        outer.rowconfigure(3, weight=1)
        header = ttk.Frame(outer)
        header.grid(row=0, column=0, sticky="ew", pady=(0, 8))
        try:
            self._icon = tk.PhotoImage(file=str(REPO / "assets/runpod-icon-64.png"))
            self.root.iconphoto(True, self._icon)
            ttk.Label(header, image=self._icon).pack(side="left", padx=(0, 10))
        except tk.TclError:
            pass
        ttk.Label(header, text="Runpod Cockpit", font=(self.font_family, 18, "bold")).pack(side="left")
        theme = ttk.Combobox(header, textvariable=self.theme_var, values=list(self.THEMES), state="readonly", width=11)
        theme.pack(side="right")
        theme.bind("<<ComboboxSelected>>", self._apply_theme)
        ttk.Label(header, text="Design", style="Dim.TLabel").pack(side="right", padx=(18, 7))
        self.destroy_btn = ttk.Button(header, text="Volumes", command=self.on_volumes)
        self.destroy_btn.pack(side="right")
        self.pods_btn = ttk.Button(header, text="Pods", command=self.on_pods)
        self.pods_btn.pack(side="right", padx=7)
        self.banner = tk.Canvas(header, height=62, width=1, highlightthickness=0)
        self.banner.pack(fill="x", expand=True, padx=22)
        self.banner.bind("<Configure>", self._draw_banner)
        self.banner.bind("<Map>", self._draw_banner)
        self.banner.bind("<Unmap>", self._stop_wave)

        metrics = ttk.Frame(outer)
        metrics.grid(row=1, column=0, sticky="ew", pady=(0, 12))
        self.metrics = []
        self.metric_icons = []
        self.metric_titles = []
        for i, title in enumerate(self.METRIC_TITLES):
            metrics.columnconfigure(i, weight=1, uniform="metrics")
            card = self._card(metrics, row=0, column=i, padx=(10 if i else 0, 0))
            icon = tk.Canvas(card, width=40, height=40, highlightthickness=0)
            card.columnconfigure(0, weight=1)
            icon.grid(row=0, column=1, rowspan=2)
            self.metric_icons.append(icon)
            caption = ttk.Label(card, text=title, style="Card.TLabel")
            caption.grid(row=0, column=0, sticky="w")
            self.metric_titles.append(caption)
            label = ttk.Label(card, text="—", style="Balance.Metric.Card.TLabel" if not i else "Metric.Card.TLabel")
            self.metrics.append(label)

        control = self._card(outer, row=2, column=0, pady=(0, 12))
        control.columnconfigure(1, weight=1)
        for i, (title, variable, callback) in enumerate((("Gruppe", self.group_var, self._on_group_change),
                                                         ("Profil", self.profile_var, self._on_profile_change))):
            ttk.Label(control, text=title, style="Card.TLabel").grid(row=0, column=i, sticky="w", pady=(0, 4))
            combo = ttk.Combobox(control, textvariable=variable, state="readonly", width=19 if not i else 10)
            combo.grid(row=1, column=i, sticky="ew", padx=(0, 10))
            combo.bind("<<ComboboxSelected>>", callback)
            if i:
                self.profile_combo = combo
            else:
                self.group_combo = combo
        self.engine_badge = ttk.Label(control, style="Badge.TLabel")
        self.engine_badge.grid(row=1, column=2, padx=(0, 10))
        self.rename_btn = ttk.Button(control, text="Umbenennen", command=self.on_rename_profile)
        self.rename_btn.grid(row=1, column=3, padx=(0, 7))
        ttk.Button(control, text="⟳ Profile", command=self._reload_profiles).grid(row=1, column=4)
        self.info_label = ttk.Label(control, style="Card.TLabel", justify="left")
        self.info_label.grid(row=2, column=0, columnspan=5, sticky="ew", pady=(9, 0))
        self.status_bar = tk.Frame(control, padx=12, pady=6, bg=self.panel_color)
        self.status_bar.grid(row=3, column=0, columnspan=5, sticky="ew", pady=11)
        self.status_dot = tk.Label(self.status_bar, text="●", font=(self.font_family, 14))
        self.status_dot.pack(side="left", padx=(0, 9))
        self.fix_btn = ttk.Button(self.status_bar, command=self.on_fix_problem, style="Accent.TButton")
        self.status_label = tk.Label(self.status_bar, anchor="w", justify="left", font=(self.font_family, 11, "bold"))
        self.status_label.pack(side="left", fill="x", expand=True)
        control.bind("<Configure>", lambda e: (
            self.info_label.configure(wraplength=max(300, e.width - 38)),
            self.status_label.configure(wraplength=max(300, e.width - 335)),
        ))
        actions = ttk.Frame(control, style="Card.TFrame")
        actions.grid(row=4, column=0, columnspan=5, sticky="ew")
        self.start_btn = ttk.Button(actions, style="Accent.TButton", command=self.on_start)
        self.status_btn = ttk.Button(actions, text="⟳ Status", command=self.refresh_status)
        self.stop_btn = ttk.Button(actions, text="■ Stoppen (Pod entfernen)", style="Danger.TButton", command=self.on_stop)
        for btn in (self.start_btn, self.status_btn, self.stop_btn):
            btn.pack(side="left", padx=(0, 8))
        self.cancel_btn = ttk.Button(actions, text="Aktion abbrechen", command=self.on_cancel, state="disabled")
        self.cancel_btn.pack(side="right")
        options = ttk.Frame(control, style="Card.TFrame")
        options.grid(row=5, column=0, columnspan=5, sticky="ew", pady=(10, 0))
        ttk.Checkbutton(options, text="Bei GPU-Engpass erneut starten alle", variable=self.retry_var,
                        style="Card.TCheckbutton").pack(side="left")
        self.retry_spin = ttk.Spinbox(options, from_=MIN_RETRY_SECONDS, to=MAX_RETRY_SECONDS,
                                      increment=15, textvariable=self.retry_delay_var, width=5)
        self.retry_spin.pack(side="left", padx=5)
        ttk.Label(options, text="Sekunden", style="Card.TLabel").pack(side="left")
        ttk.Checkbutton(options, text=f"Status alle {STATUS_INTERVAL_MS // 1000} s aktualisieren",
                        variable=self.auto_status_var, style="Card.TCheckbutton",
                        command=self._on_auto_status_toggle).pack(side="right")

        self.consoles = consoles = ttk.Frame(outer)
        consoles.grid(row=3, column=0, sticky="nsew")
        consoles.rowconfigure(0, weight=1)
        consoles.columnconfigure(0, weight=4, uniform="console")
        consoles.columnconfigure(1, weight=6, uniform="console")
        self.status_text = self._console(consoles, 0, "Systemstatus", "Befehle", self._show_commands)
        self.log_text = self._console(consoles, 1, "Ausgabe / Log", "Leeren", self._clear_log)
        self.log_text.tag_bind("url", "<Enter>", lambda e: e.widget.configure(cursor="hand2"))
        self.log_text.tag_bind("url", "<Leave>", lambda e: e.widget.configure(cursor="xterm"))
        self.log_text.tag_bind("url", "<ButtonRelease-1>", self._open_log_url)
        self._layout_theme()
        footer = ttk.Frame(outer)
        footer.grid(row=4, column=0, sticky="ew", pady=(9, 0))
        ttk.Label(footer, textvariable=self.status_time_var, style="Dim.TLabel").pack(side="right")
        ttk.Label(footer, textvariable=self.state_var).pack(side="left")
        self._render_top_status()

    def _console(self, parent, column, title, action, callback):
        card = self._card(parent, row=0, column=column, padx=(12 if column else 0, 0))
        card.configure(style="Console.TFrame")
        card.columnconfigure(0, weight=1)
        card.rowconfigure(1, weight=1)
        bar = ttk.Frame(card, style="Console.TFrame")
        bar.grid(row=0, column=0, columnspan=2, sticky="ew", pady=(0, 10))
        ttk.Label(bar, text=title, style="Console.TLabel").pack(side="left")
        ttk.Button(bar, text=action, command=callback, padding=(8, 3)).pack(side="right")
        widget = tk.Text(card, width=1, height=1, wrap="word", relief="flat", highlightthickness=0,
                         font="TkFixedFont", spacing3=4, state="disabled")
        widget.grid(row=1, column=0, sticky="nsew")
        scroll = ttk.Scrollbar(card, orient="vertical", command=widget.yview)
        scroll.grid(row=1, column=1, sticky="ns")
        def update_scroll(first, last):
            scroll.set(first, last)
            if float(first) <= 0 and float(last) >= 1:
                scroll.grid_remove()
            else:
                scroll.grid()

        widget.configure(yscrollcommand=update_scroll)
        return widget

    def _show_commands(self) -> None:
        messagebox.showinfo("Profilbefehle", self.command_var.get().replace("   ·   ", "\n\n") or "Kein Profil gewählt.", parent=self.root)

    def _render_usage(self, usage: dict) -> None:
        for label, key in zip(self.metrics, ("balance", "pods_total", "spend_per_hr", "spend_limit")):
            value = float(usage.get(key) or 0)
            missing = usage.get("error") or (key == "spend_limit" and value <= 0)
            label.configure(text="—" if missing else format_money(value))
        if usage.get("error") and usage["error"] != getattr(self, "_usage_error", None):
            self._append_log(format_usage_text(usage))
        self._usage_error = usage.get("error")

    def _set_text(self, widget: "tk.Text", text: str) -> None:
        widget.configure(state="normal")
        widget.delete("1.0", "end")
        widget.insert("1.0", text)
        widget.configure(state="disabled")

    def _open_log_url(self, event) -> None:
        widget = self.log_text
        index = widget.index(f"@{event.x},{event.y}")
        if widget.tag_ranges("sel") or "url" not in widget.tag_names(index):
            return
        start, end = widget.tag_prevrange("url", f"{index}+1c")
        url = widget.get(start, end)
        if not webbrowser.open_new_tab(url):
            self.state_var.set("Link konnte nicht im Browser geöffnet werden.")

    def _append_log(self, text: str) -> None:
        widget = self.log_text
        widget.configure(state="normal")
        tags = ("highlight",) if text.startswith(("$", "Cockpit bereit", ">>>")) else ()
        offset = 0
        for match in LOG_URL.finditer(text):
            url = match.group().rstrip(".,;:!?")
            for left, right in (("(", ")"), ("[", "]"), ("{", "}")):
                while url.endswith(right) and url.count(right) > url.count(left):
                    url = url[:-1]
            widget.insert("end", text[offset:match.start()], tags)
            widget.insert("end", url, ("url",))
            offset = match.start() + len(url)
        widget.insert("end", text[offset:] + "\n", tags)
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
            self._render_top_status()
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
        if current is None:
            state, text, action, conflict = "unknown", "Kein Profil ausgewählt", None, None
        bg, ink = {
            "green": ("#10332f", "#67edbc"),
            "orange": ("#37291f", "#ffc477"),
            "info": ("#192c49", "#97caff"),
            "starting": ("#103341", "#7de7ff"),
        }.get(state, (self.THEMES[self.theme_var.get()][2], self.fg_color))
        self._status_state = state
        self._fix_action = action
        self._fix_conflict = conflict
        self.status_bar.configure(bg=bg)
        self.status_dot.configure(bg=bg, fg=ink)
        self.status_label.configure(bg=bg, fg=ink, text=text)
        if action is None:
            self.fix_btn.pack_forget()
        else:
            self.fix_btn.pack(side="right", before=self.status_label, padx=(10, 0))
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
        if self._fix_action == "tunnel":
            return "Tunnel starten"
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
        if self.status_inflight:
            # Der laufende Status-Abruf gehört noch zum alten Profil — gleich
            # erneut versuchen (Statusabfragen laufen parallel zu Aktionen).
            self._profile_change_job = self.root.after(300, self._status_after_profile_change)
            return
        self._set_text(self.status_text, "Status wird geladen …")
        self._render_readiness("")
        self.refresh_status(quiet=False)

    def _set_engine_badge(self, engine: str) -> None:
        self.engine_badge.configure(text=engine or "—")

    def _update_profile_info(self) -> None:
        profile = self._current_profile()
        if profile is None:
            self.info_label.configure(text="")
            self.command_var.set("")
            self._set_engine_badge("")
            self.start_btn.configure(text="▶ Starten")
            return
        self.info_label.configure(text=profile_info_text(profile, compact=True))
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
        starting = self._status_state == "starting"
        if starting and has_profile:
            self.start_btn.configure(state="disabled", text="⏳ Start läuft …")
        elif ready and has_profile:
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
            state="normal" if has_profile and not self.status_inflight else "disabled"
        )
        if starting:
            self.fix_btn.configure(state="disabled", text="Start läuft …")
        elif self._fix_action is not None and has_profile and not self.busy:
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
        tracked: bool = True,
    ) -> tuple[int, str]:
        """Startet einen Prozess, streamt Ausgabe in die Queue, gibt (rc, out).

        tracked=False für parallele Statusabfragen während einer Aktion: sie
        nehmen keinen proc_lock und überschreiben nicht current_proc (Abbruch
        bezieht sich ausschließlich auf die laufende Aktion).
        """
        if tracked:
            self.proc_lock.acquire()
        try:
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
            if tracked:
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
                if tracked:
                    self.current_proc = None
        finally:
            if tracked:
                self.proc_lock.release()

    def _run_script(
        self,
        args: list[str],
        *,
        root: Path | None = None,
        input_text: str | None = None,
        quiet: bool = False,
        tag: str = "log",
        tracked: bool = True,
    ) -> tuple[int, str]:
        """Startet ein Projektskript (Default: dieses Repo) über _run_command."""
        project_root = root or REPO
        return self._run_command(
            [str(project_root / args[0]), *args[1:]],
            input_text=input_text,
            quiet=quiet,
            tag=tag,
            cwd=project_root,
            tracked=tracked,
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
        if profile is None or self.status_inflight:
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
                    tracked=False,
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
        if self.auto_status_var.get() and not self.status_inflight:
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
        self._busy_label = state_text
        self._busy_started_at = time.monotonic()
        self.state_var.set(state_text)
        self._schedule_busy_tick()
        self._update_buttons()
        # Frühzeitige Statusabfrage, damit der Banner nach dem Pod-Start auf
        # "Start läuft" wechselt, ohne bis zum nächsten Auto-Tick zu warten.
        self.root.after(3000, lambda: self.refresh_status(quiet=True))

    def _end_action(self) -> None:
        if self._busy_timer is not None:
            try:
                self.root.after_cancel(self._busy_timer)
            except Exception:  # noqa: BLE001 - Timer kann schon gefeuert haben
                pass
            self._busy_timer = None
        self._busy_label = ""
        self._busy_started_at = None
        self.busy = False
        self.current_proc = None
        self.cancel_event.clear()
        self._update_buttons()

    def _schedule_busy_tick(self) -> None:
        if self._busy_timer is not None:
            return
        self._busy_timer = self.root.after(1000, self._update_busy_state)

    def _update_busy_state(self) -> None:
        self._busy_timer = None
        if not self.busy or self._busy_started_at is None:
            return
        elapsed = time.monotonic() - self._busy_started_at
        self.state_var.set(
            format_busy_state(
                self._busy_label,
                elapsed,
                long_running=elapsed >= 30,
            )
        )
        self._busy_timer = self.root.after(1000, self._update_busy_state)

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
        self._busy_label = "Breche ab …"
        self.state_var.set(self._busy_label)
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
                    self._render_usage(event[1])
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
        self._stop_wave()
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
