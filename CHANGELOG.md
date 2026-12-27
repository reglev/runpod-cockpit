# Änderungen

Die Versionen folgen [Semantic Versioning](https://semver.org/lang/de/). Die frühere Python-Version ist als [`python-final`](https://github.com/reglev/runpod-cockpit/tree/python-final) archiviert.

## [0.1.0] – 2026-12-27

Erste versionierte Rust-Ausgabe von Runpod Cockpit.

- Native Desktop-Oberfläche mit drei Designs und deutscher, englischer und spanischer Bedienung.
- Offline-Demo per `--demo`, Versionsanzeige im Fenster und per `--version`.
- Kontoverwaltung mit optionalem Systemschlüsselbund und schreibgeschützter Übernahme der `runpodctl`-Konfiguration.
- GPU-Suche, Vorlagen, Pod- und Network-Volume-Verwaltung über die Runpod-API.
- Containerstart mit Layer-Fortschritt, CUDA-Diagnose, SSH und HTTPS-Zugriff.
- Manuelle GPU-Auswahl und optionale Migration bei fehlender Kapazität. Lokale Disk-Kopie ist experimentell.
- Schreibgeschützte Anzeige lokaler LLM- und ComfyUI-Profile.

[0.1.0]: https://github.com/reglev/runpod-cockpit/releases/tag/v0.1.0
