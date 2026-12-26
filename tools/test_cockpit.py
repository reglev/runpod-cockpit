"""Selbsttests für die reinen Logik-Helfer in cockpit.py (ohne GUI)."""

from __future__ import annotations

import sys
import tempfile
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
if str(REPO_ROOT) not in sys.path:
    sys.path.insert(0, str(REPO_ROOT))

import cockpit  # noqa: E402


class CockpitConfigTests(unittest.TestCase):
    def test_read_config_values_quotes_and_comments(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "config.env"
            path.write_text(
                "# Kommentar\n"
                'POD_NAME="qwen-strata"\n'
                "GPU_ID=NVIDIA RTX PRO 4500 Blackwell   # 32 GB\n"
                "STRATA_PORT=8080\n"
                "STRATA_MODEL_ARGS='--model-path /x --family unsloth'\n",
                encoding="utf-8",
            )
            values = cockpit.read_config_values(path)
        self.assertEqual(values["POD_NAME"], "qwen-strata")
        self.assertEqual(values["GPU_ID"], "NVIDIA RTX PRO 4500 Blackwell")
        self.assertEqual(values["STRATA_PORT"], "8080")
        self.assertEqual(values["STRATA_MODEL_ARGS"], "--model-path /x --family unsloth")

    def test_discover_profiles_and_engine_detection(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp)
            (repo / "conf" / "strata").mkdir(parents=True)
            (repo / "conf" / "llama").mkdir(parents=True)
            (repo / "conf" / "strata" / "config.env").write_text(
                'POD_NAME="p-strata"\nSTRATA_PORT=8080\nVOLUME_NAME="llm"\n',
                encoding="utf-8",
            )
            (repo / "conf" / "llama" / "config.env").write_text(
                "POD_NAME=p-llama\nLLAMACPP_PORT=8080\n", encoding="utf-8"
            )
            (repo / "conf" / "vllm").mkdir(parents=True)
            (repo / "conf" / "vllm" / "config.env").write_text(
                "POD_NAME=p-vllm\nVLLM_PORT=8000\n"
                'VLLM_OPENCODE_BASEURL="http://127.0.0.1:8180"\n',
                encoding="utf-8",
            )
            (repo / "config.env").write_text(
                "POD_NAME=p-ollama\nOLLAMA_PULL_MODELS=qwen3.8:27b\n", encoding="utf-8"
            )
            profiles = cockpit.discover_profiles(repo)
        self.assertEqual(
            [p.key for p in profiles], ["llama", "strata", "vllm", "config.env"]
        )
        by_key = {p.key: p for p in profiles}
        self.assertEqual(by_key["strata"].engine, "Strata")
        self.assertEqual(by_key["llama"].engine, "llama.cpp")
        self.assertEqual(by_key["vllm"].engine, "vLLM")
        self.assertEqual(by_key["vllm"].opencode_url, "http://127.0.0.1:8180")
        self.assertEqual(by_key["config.env"].engine, "Ollama")
        self.assertEqual(cockpit.profile_label(by_key["strata"]), "strata  ·  Strata")
        self.assertIn("llama.cpp", cockpit.profile_label(by_key["llama"]))

    def test_default_profile_from_active_conf(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp)
            (repo / "conf" / "a").mkdir(parents=True)
            (repo / "conf" / "b").mkdir(parents=True)
            (repo / "conf" / "a" / "config.env").write_text("POD_NAME=a\n", encoding="utf-8")
            (repo / "conf" / "b" / "config.env").write_text("POD_NAME=b\n", encoding="utf-8")
            (repo / ".active-conf").write_text("conf/b/config.env\n", encoding="utf-8")
            profiles = cockpit.discover_profiles(repo)
            selected = cockpit.default_profile_key(profiles, repo)
        self.assertEqual(selected, "b")

    def test_rename_profile_moves_dir_and_updates_active_conf(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp)
            (repo / "conf" / "alt").mkdir(parents=True)
            (repo / "conf" / "alt" / "config.env").write_text(
                "POD_NAME=p\nSTRATA_PORT=8080\n", encoding="utf-8"
            )
            (repo / ".active-conf").write_text(
                "conf/alt/config.env\n", encoding="utf-8"
            )
            new_config = cockpit.rename_profile(repo, "alt", "neu")
            self.assertEqual(new_config, repo / "conf" / "neu" / "config.env")
            self.assertFalse((repo / "conf" / "alt").exists())
            self.assertTrue(new_config.is_file())
            self.assertEqual(
                (repo / ".active-conf").read_text(encoding="utf-8").strip(),
                "conf/neu/config.env",
            )
            profiles = cockpit.discover_profiles(repo)
            self.assertEqual([p.key for p in profiles], ["neu"])

    def test_rename_profile_rejects_invalid_and_collisions(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp)
            for name in ("a", "b"):
                (repo / "conf" / name).mkdir(parents=True)
                (repo / "conf" / name / "config.env").write_text(
                    "POD_NAME=p\n", encoding="utf-8"
                )
            with self.assertRaises(ValueError):
                cockpit.rename_profile(repo, "a", "b")
            with self.assertRaises(ValueError):
                cockpit.rename_profile(repo, "a", "mit leer")
            with self.assertRaises(ValueError):
                cockpit.rename_profile(repo, "a", "config.env")
            with self.assertRaises(ValueError):
                cockpit.rename_profile(repo, "config.env", "neu")
            self.assertTrue((repo / "conf" / "a" / "config.env").is_file())

    def test_parse_volumes_json(self) -> None:
        raw = (
            '[{"id":"zzz","name":"Zeta","size":120,"dataCenterId":"EU-RO-1"},'
            '{"id":"aaa","name":"alpha","size":80,"dataCenterId":"EU-RO-1"},'
            '{"name":"ohne-id","size":10}]'
        )
        volumes = cockpit.parse_volumes_json(raw)
        self.assertEqual([v.id for v in volumes], ["aaa", "zzz"])
        self.assertEqual(volumes[0].name, "alpha")
        self.assertEqual(volumes[0].size_gb, 80)
        self.assertEqual(volumes[0].data_center, "EU-RO-1")
        with self.assertRaises(ValueError):
            cockpit.parse_volumes_json('{"not":"a-list"}')

    def test_load_dotenv_values(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / ".env"
            path.write_text(
                "export HF_TOKEN='hf_dummy-placeholder'\n"
                "RUNPOD_API_KEY=abc123\n"
                "# ignoriert\n",
                encoding="utf-8",
            )
            values = cockpit.load_dotenv_values(path)
        self.assertEqual(values["HF_TOKEN"], "hf_dummy-placeholder")
        self.assertEqual(values["RUNPOD_API_KEY"], "abc123")


class CockpitDesktopTests(unittest.TestCase):
    def test_desktop_entry(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp) / "runpod llm"
            repo.mkdir()
            text = cockpit.desktop_entry_text(repo)
            self.assertIn("Type=Application", text)
            self.assertIn(f"Path={repo}", text)
            self.assertIn("cockpit.py", text)
            self.assertIn(f'"{repo / "cockpit.py"}"', text)  # Pfad mit Leerzeichen gequotet


class CockpitRetryTests(unittest.TestCase):
    def test_gpu_unavailable_is_retryable(self) -> None:
        out = (
            "==> Erstelle Pod ...\n"
            "FEHLER: Pod-Erstellung fehlgeschlagen: no instances available\n"
        )
        self.assertTrue(cockpit.should_retry_output(out))

    def test_generic_pod_create_error_is_retryable(self) -> None:
        out = "FEHLER: Pod-Erstellung fehlgeschlagen: something upstream\n"
        self.assertTrue(cockpit.should_retry_output(out))

    def test_auth_error_is_not_retryable(self) -> None:
        out = "FEHLER: kein gültiger RUNPOD_API_KEY — 'runpodctl doctor' ausführen\n"
        self.assertFalse(cockpit.should_retry_output(out))

    def test_strata_setup_error_is_not_retryable(self) -> None:
        out = "FEHLER: Strata-Setup (Install/Download/Start) fehlgeschlagen\n"
        self.assertFalse(cockpit.should_retry_output(out))


class CockpitBusyStatusTests(unittest.TestCase):
    def test_format_elapsed(self) -> None:
        self.assertEqual(cockpit.format_elapsed(0), "0:00")
        self.assertEqual(cockpit.format_elapsed(75), "1:15")
        self.assertEqual(cockpit.format_elapsed(-5), "0:00")

    def test_format_busy_state_shows_elapsed_and_hint_when_long(self) -> None:
        short = cockpit.format_busy_state("Starte x (vLLM) …", 12, long_running=False)
        self.assertIn("läuft seit 0:12", short)
        self.assertNotIn("Details im Log", short)
        long = cockpit.format_busy_state("Starte x (vLLM) …", 125, long_running=True)
        self.assertIn("läuft seit 2:05", long)
        self.assertIn("läuft noch, Details im Log unten", long)


class CockpitActivePodTests(unittest.TestCase):
    def _profiles(self, tmp: Path) -> list[cockpit.Profile]:
        (tmp / "conf" / "qwen38-strata").mkdir(parents=True)
        (tmp / "conf" / "qwen38-strata" / "config.env").write_text(
            'POD_NAME="qwen-strata"\nSTRATA_PORT=8080\nVOLUME_NAME="llm"\n',
            encoding="utf-8",
        )
        (tmp / "conf" / "qwen38-flash-next").mkdir(parents=True)
        (tmp / "conf" / "qwen38-flash-next" / "config.env").write_text(
            'POD_NAME="qwen-flash-next"\nLLAMACPP_PORT=8080\nVOLUME_NAME="llm"\n',
            encoding="utf-8",
        )
        return cockpit.discover_profiles(tmp)

    def test_parse_pods_json(self) -> None:
        raw = (
            '[{"id":"p1","name":"qwen-flash-next","desiredStatus":"RUNNING",'
            '"runtimeStatus":"running","networkVolumeId":"vol1"},'
            '{"id":"p2","name":"qwen-strata","desiredStatus":"EXITED",'
            '"runtimeStatus":"exited"}]'
        )
        pods = cockpit.parse_pods_json(raw)
        self.assertEqual([p.id for p in pods], ["p1", "p2"])
        self.assertEqual(pods[0].volume_id, "vol1")
        self.assertEqual(pods[1].desired_status, "EXITED")

    def test_selected_profile_not_running_shows_other_active_profile(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            profiles = self._profiles(Path(tmp))
        pods = [
            cockpit.PodInfo(
                id="p1",
                name="qwen-flash-next",
                desired_status="RUNNING",
                runtime_status="running",
                volume_id="vol1",
            )
        ]
        text, level, switch_key = cockpit.describe_active_pods(
            pods, profiles, "qwen38-strata"
        )
        self.assertEqual(level, "warn")
        self.assertEqual(switch_key, "qwen38-flash-next")
        self.assertIn("qwen38-flash-next · llama.cpp", text)
        self.assertIn("qwen38-strata · Strata", text)
        self.assertIn("NICHT aktiv", text)

    def test_selected_running_profile_is_ok(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            profiles = self._profiles(Path(tmp))
        pods = [
            cockpit.PodInfo(
                id="p2",
                name="qwen-strata",
                desired_status="RUNNING",
                runtime_status="running",
                volume_id="vol1",
            )
        ]
        text, level, switch_key = cockpit.describe_active_pods(
            pods, profiles, "qwen38-strata"
        )
        self.assertEqual(level, "ok")
        self.assertIsNone(switch_key)
        self.assertIn("Läuft: qwen38-strata · Strata", text)

    def test_no_active_pod(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            profiles = self._profiles(Path(tmp))
        pods = [
            cockpit.PodInfo(
                id="p1",
                name="qwen-flash-next",
                desired_status="EXITED",
                runtime_status="exited",
                volume_id="vol1",
            )
        ]
        text, level, switch_key = cockpit.describe_active_pods(
            pods, profiles, "qwen38-strata"
        )
        self.assertEqual(level, "none")
        self.assertIsNone(switch_key)
        self.assertIn("Kein Pod aktiv", text)

    def test_all_active_pods_are_shown(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            profiles = self._profiles(Path(tmp))
        pods = [
            cockpit.PodInfo(
                id="p1",
                name="qwen-flash-next",
                desired_status="RUNNING",
                runtime_status="running",
                volume_id="vol1",
            ),
            cockpit.PodInfo(
                id="p2",
                name="qwen-strata",
                desired_status="RUNNING",
                runtime_status="initializing",
                volume_id="vol1",
            ),
            cockpit.PodInfo(
                id="p3",
                name="comfyui",
                desired_status="RUNNING",
                runtime_status="running",
                volume_id="vol2",
            ),
        ]
        text, level, switch_key = cockpit.describe_active_pods(
            pods, profiles, "qwen38-strata"
        )
        self.assertEqual(level, "ok")
        self.assertIsNone(switch_key)
        self.assertIn("Aktive Pods (3)", text)
        self.assertIn("qwen38-flash-next · llama.cpp", text)
        self.assertIn("qwen38-strata · Strata", text)
        self.assertIn("fremder Pod comfyui", text)
        self.assertIn("Volume vol2", text)

    def test_stopping_pod_still_counts_as_active(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            profiles = self._profiles(Path(tmp))
        pods = [
            cockpit.PodInfo(
                id="p1",
                name="qwen-flash-next",
                desired_status="EXITED",
                runtime_status="running",
                volume_id="vol1",
            )
        ]
        text, level, _switch = cockpit.describe_active_pods(
            pods, profiles, "qwen38-strata"
        )
        self.assertEqual(level, "warn")
        self.assertIn("qwen38-flash-next · llama.cpp", text)

    def test_derive_status_ready_tunnel_missing_and_volume_full(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            profiles = self._profiles(Path(tmp))
        pods = [
            cockpit.PodInfo(
                id="p1",
                name="qwen-flash-next",
                desired_status="RUNNING",
                runtime_status="running",
                volume_id="vol1",
            )
        ]
        ready = {
            "Volume-Bereitschaft": "BEREIT — Schreibzugriff ok",
            "Pod-Bereitschaft": "BEREIT — Pod läuft, Server/API erreichbar",
            "Tunnel-Bereitschaft": "BEREIT — http://127.0.0.1:8180/v1",
            "Gesamtstatus": "BEREIT — Pod und Tunnel sind einsatzbereit",
        }
        state, text, action, _ = cockpit.derive_cockpit_status(
            pods, profiles, "qwen38-flash-next", ready
        )
        self.assertEqual(state, "green")
        self.assertIsNone(action)
        self.assertIn("POD und Tunnel laufen", text)

        no_tunnel = dict(ready)
        no_tunnel["Tunnel-Bereitschaft"] = "NICHT BEREIT — Tunnel fehlt"
        no_tunnel["Gesamtstatus"] = "NICHT BEREIT — Tunnel fehlt"
        state, text, action, _ = cockpit.derive_cockpit_status(
            pods, profiles, "qwen38-flash-next", no_tunnel
        )
        self.assertEqual((state, action), ("orange", "tunnel"))
        self.assertIn("POD läuft, Tunnel fehlt", text)

        full = dict(no_tunnel)
        full["Volume-Bereitschaft"] = "NICHT BEREIT — Volume voll"
        full["Gesamtstatus"] = "NICHT BEREIT — Volume voll, Tunnel fehlt"
        state, text, action, _ = cockpit.derive_cockpit_status(
            pods, profiles, "qwen38-flash-next", full
        )
        self.assertEqual((state, action), ("orange", "volume"))
        self.assertIn("Volume voll", text)

        starting = dict(no_tunnel)
        starting["Pod-Bereitschaft"] = (
            "STARTET — vLLM wird installiert (pip) · Log zuletzt vor 4s aktualisiert"
        )
        starting["Gesamtstatus"] = "NICHT BEREIT — Start läuft, Tunnel fehlt"
        state, text, action, _ = cockpit.derive_cockpit_status(
            pods, profiles, "qwen38-flash-next", starting
        )
        self.assertEqual((state, action), ("starting", None))
        self.assertIn("Start läuft", text)
        self.assertIn("vLLM wird installiert (pip)", text)

    def test_derive_status_mismatch_other_profile(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            profiles = self._profiles(Path(tmp))
        pods = [
            cockpit.PodInfo(
                id="p1",
                name="qwen-flash-next",
                desired_status="RUNNING",
                runtime_status="running",
                volume_id="vol1",
            )
        ]
        state, text, action, conflict = cockpit.derive_cockpit_status(
            pods, profiles, "qwen38-strata", {}
        )
        self.assertEqual((state, action), ("info", "mismatch"))
        self.assertIsNotNone(conflict)
        self.assertEqual(conflict.key, "qwen38-flash-next")
        self.assertIn("Aktiver POD", text)

    def test_resolve_start_conflict_and_inplace_alias(self) -> None:
        def profile(key, engine, pod_name, group, inplace, names=()):
            return cockpit.Profile(
                key=key,
                path=Path("/x/config.env"),
                engine=engine,
                pod_name=pod_name,
                gpu="",
                volume="vol",
                volume_size="",
                data_center="",
                opencode_url="",
                group=group,
                root=Path("/x"),
                inplace_switch=inplace,
                inplace_pod_names=names,
            )

        names = ("p-llama", "p-strata")
        llama = profile("llama", "llama.cpp", "p-llama", "LLM Profile", True, names)
        strata = profile("strata", "Strata", "p-strata", "LLM Profile", True, names)
        comfy = profile("comfy", "ComfyUI", "p-comfy", "ComfyUI Profile", False)
        self.assertEqual(cockpit.resolve_start_conflict(llama, strata), "inplace")
        self.assertEqual(cockpit.resolve_start_conflict(llama, comfy), "other")
        self.assertEqual(cockpit.resolve_start_conflict(llama, llama), "none")
        # Alias-Zuordnung, exakter Name hat Vorrang
        pod = cockpit.PodInfo(
            id="p1",
            name="p-strata",
            desired_status="RUNNING",
            runtime_status="running",
            volume_id="",
        )
        self.assertEqual(cockpit.profile_for_pod(pod, [llama, strata]), strata)

    def test_parse_readiness_ready_and_not_ready(self) -> None:
        ready = (
            "Volume (llm): v1\n"
            "Pod-Bereitschaft:    BEREIT — Pod läuft, Server/API erreichbar\n"
            "Tunnel-Bereitschaft: BEREIT — http://127.0.0.1:8180/v1\n"
            "Gesamtstatus:        BEREIT — Pod und Tunnel sind einsatzbereit\n"
        )
        fields = cockpit.parse_readiness(ready)
        self.assertEqual(
            fields["Gesamtstatus"], "BEREIT — Pod und Tunnel sind einsatzbereit"
        )
        self.assertTrue(fields["Pod-Bereitschaft"].startswith("BEREIT"))
        self.assertTrue(fields["Tunnel-Bereitschaft"].startswith("BEREIT"))

        not_ready = (
            "Pod-Bereitschaft:    BEREIT — Pod läuft, Server/API erreichbar\n"
            "Tunnel-Bereitschaft: NICHT BEREIT — Tunnel fehlt\n"
            "Gesamtstatus:        NICHT BEREIT — Tunnel fehlt\n"
        )
        fields = cockpit.parse_readiness(not_ready)
        self.assertEqual(fields["Gesamtstatus"], "NICHT BEREIT — Tunnel fehlt")
        self.assertEqual(fields["Tunnel-Bereitschaft"], "NICHT BEREIT — Tunnel fehlt")

    def test_unknown_active_pod_warns(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            profiles = self._profiles(Path(tmp))
        pods = [
            cockpit.PodInfo(
                id="p9",
                name="fremd-pod",
                desired_status="RUNNING",
                runtime_status="initializing",
                volume_id="",
            )
        ]
        text, level, switch_key = cockpit.describe_active_pods(
            pods, profiles, "qwen38-strata"
        )
        self.assertEqual(level, "warn")
        self.assertIsNone(switch_key)
        self.assertIn("fremder Pod fremd-pod", text)


class CockpitMultiProjectTests(unittest.TestCase):
    def _tree(self, tmp: Path) -> Path:
        cockpit_root = tmp / "runpod-cockpit"
        llm = tmp / "runpod-llm"
        comfy = tmp / "runpod" / "comfyui"
        for path in (cockpit_root, llm / "conf" / "a", comfy / "conf" / "4090"):
            path.mkdir(parents=True)
        (llm / "up.sh").write_text("#!/bin/sh\n", encoding="utf-8")
        (llm / "conf" / "a" / "config.env").write_text(
            'POD_NAME="p-llm"\nLLAMACPP_PORT=8080\nVOLUME_NAME="vol-llm"\nINPLACE_SWITCH=1\n',
            encoding="utf-8",
        )
        (llm / ".active-conf").write_text("conf/a/config.env\n", encoding="utf-8")
        (comfy / "up.sh").write_text("#!/bin/sh\n", encoding="utf-8")
        (comfy / "conf" / "4090" / "config.env").write_text(
            'POD_NAME="comfyui-prebuilt"\nCOMFYUI_PORT=8188\nVOLUME_NAME="comfy-vol"\n',
            encoding="utf-8",
        )
        (comfy / ".active-conf").write_text("conf/4090/config.env\n", encoding="utf-8")
        return cockpit_root

    def test_discover_all_projects_and_groups(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = self._tree(Path(tmp))
            profiles = cockpit.discover_profiles(root, all_projects=True)
        groups = [p.group for p in profiles]
        self.assertEqual(groups, ["LLM Profile", "ComfyUI Profile"])
        by_key = {p.key: p for p in profiles}
        self.assertEqual(by_key["4090"].engine, "ComfyUI")
        self.assertEqual(by_key["4090"].root.name, "comfyui")
        self.assertEqual(by_key["a"].engine, "llama.cpp")
        self.assertEqual(by_key["a"].root.name, "runpod-llm")
        self.assertTrue(by_key["a"].inplace_switch)
        self.assertFalse(by_key["4090"].inplace_switch)

    def test_default_profile_per_group(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = self._tree(Path(tmp))
            profiles = cockpit.discover_profiles(root, all_projects=True)
            llm = [p for p in profiles if p.group == "LLM Profile"]
            comfy = [p for p in profiles if p.group == "ComfyUI Profile"]
            llm_key = cockpit.default_profile_key(llm, llm[0].root, group="LLM Profile")
            comfy_key = cockpit.default_profile_key(
                comfy, comfy[0].root, group="ComfyUI Profile"
            )
        self.assertEqual(llm_key, "a")
        self.assertEqual(comfy_key, "4090")

    def test_normalize_comfy_status_ready_and_stopped(self) -> None:
        profile = cockpit.Profile(
            key="4090",
            path=Path("/x/config.env"),
            engine="ComfyUI",
            pod_name="comfyui-prebuilt",
            gpu="",
            volume="comfy-vol",
            volume_size="",
            data_center="",
            opencode_url="",
            group="ComfyUI Profile",
            root=Path("/x"),
        )
        ready_text = (
            "Volume (comfy-vol): v1\n"
            "Pod (comfyui-prebuilt): p1   runtimeStatus=running\n"
            "ComfyUI: erreichbar unter https://p1-8188.proxy.runpod.net\n"
        )
        fields = cockpit.normalize_readiness(profile, ready_text)
        self.assertTrue(fields["Gesamtstatus"].startswith("BEREIT"))
        self.assertTrue(fields["Tunnel-Bereitschaft"].startswith("NICHT NÖTIG"))

        pods = [
            cockpit.PodInfo(
                id="p1",
                name="comfyui-prebuilt",
                desired_status="RUNNING",
                runtime_status="running",
                volume_id="vol-comfy",
            )
        ]
        state, text, action, _ = cockpit.derive_cockpit_status(
            pods, [profile], "4090", fields
        )
        self.assertEqual((state, action), ("green", None))
        self.assertIn("POD und Server laufen", text)

        stopped = cockpit.normalize_readiness(
            profile, "Pod (comfyui-prebuilt): p1   runtimeStatus=exited\n"
        )
        self.assertIn("Pod nicht aktiv", stopped["Pod-Bereitschaft"])
        self.assertTrue(stopped["Gesamtstatus"].startswith("NICHT BEREIT"))


class CockpitUsageTests(unittest.TestCase):
    def test_parse_account_usage(self) -> None:
        usage = cockpit.parse_account_usage(
            {"clientBalance": 21.04, "currentSpendPerHr": 0.76, "spendLimit": 80}
        )
        self.assertAlmostEqual(usage["balance"], 21.04)
        self.assertAlmostEqual(usage["spend_per_hr"], 0.76)
        self.assertAlmostEqual(usage["spend_limit"], 80.0)

    def test_sum_billing_json(self) -> None:
        data = [{"totalAmount": 0.5}, {"totalAmount": 0.25}, {"totalAmount": None}]
        self.assertAlmostEqual(cockpit.sum_billing_json(data), 0.75)

    def test_format_usage_text(self) -> None:
        text = cockpit.format_usage_text(
            {
                "balance": 21.04,
                "spend_per_hr": 0.76,
                "spend_limit": 80,
                "pods": [{"name": "qwen-flash-next", "id": "p1", "cost": 0.56}],
                "pods_total": 0.56,
                "error": "",
            }
        )
        self.assertIn("Credits: $21,04", text)
        self.assertIn("Aktive Pods bisher: $0,56", text)
        self.assertIn("Verbrauch: $0,76/h", text)
        self.assertIn("qwen-flash-next", text)
        self.assertIn("Usage nicht abrufbar", cockpit.format_usage_text({"error": "x"}))


if __name__ == "__main__":
    unittest.main()
