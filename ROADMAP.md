# Roadmap: LLM- und ComfyUI-Profile als eigenständige Add-ons

**Referenz:** Rust `main`, archiviertes `python-final` und lokale Nachbarprojekte. Die Etappen beschreiben das Zielbild. Für die aktuell verfügbaren Befehle siehe [README](README.md).

### Umsetzungsstand der ersten Lieferung

| Bereich | Stand | Nächster Schritt |
|---|---|---|
| M0 | `runpod-rs`: gemeinsame Profiltypen, Katalog v1 und lokaler Leser | Schemas für Aktionen, Fortschritt, Fehler und Versionsverhandlung |
| M1 | `runpod-rs` mit `runpod-core`, `runpod-plugin-api`, `runpod-profile-cli` und `rp`; `runpod-llm` und `runpod-comfyui` binden eine feste Revision ein und liefern eigene Binaries. | Releases und Authentifizierung der privaten Abhängigkeit für CI klären, Dienst- und Tunnelprüfung |
| M2 | Native Ansicht für die beiden eingebauten Gruppen, Auswahl je Konto und Projekt, explizites Laden. Der eingebaute Leser benötigt keinen Kindprozess. | Externe Manifestregistrierung, Prozessadapter und bestätigte Zuordnung über Ressourcen-IDs |
| M3/M4 | Im Branch `feature/profile-actions`: Profilkatalog, Umbenennen, Pod- und Volume-Zuordnung, HTTP-Dienstprüfung und Tunnelüberwachung nativ in Rust. Start, Reparatur, In-place-Wechsel und Stopp nutzen noch Projekt-Skripte. | Dienstprüfung mit den CLIs teilen. Tunnelverwaltung, Provisionierung, Engine-Wechsel und Stopp einschließlich Kostenwächter in Rust umsetzen. Bash und `runpodctl` aus dem Cockpit-Aktionspfad entfernen. |
| M5 | Geplant | Native Pakete auf allen Zielplattformen prüfen |

Die gemeinsamen Bibliotheken liegen in `reglev/runpod-rs`. Das Cockpit und die Projekt-Repositories hängen über Git-Revisionen davon ab; lokal ist kein gemeinsamer Workspace nötig. Die Manifests in `runpod-llm` und `runpod-comfyui` beschreiben die spätere Paketstruktur und lösen noch keine Programmausführung aus. Die Repositories sind privat; CI und andere Rechner benötigen deshalb Zugriff auf `runpod-rs`.

## Architekturprinzip: `runpodctl` ergänzen

Für allgemeine Infrastrukturaufgaben bleibt die [offizielle CLI `runpodctl`](https://github.com/runpod/runpodctl) die erste Wahl. Vor jeder größeren Erweiterung prüfen wir, welche Funktionen Runpod bereits anbietet. Eigene Befehle lohnen sich vor allem für projektübergreifende Abläufe wie verifizierte Migrationen oder die Diagnose eines fehlgeschlagenen Modellstarts.

Cockpit und Profil-CLIs greifen über `runpod-core` direkt auf die API zu. Dadurch laufen sie eigenständig. Wir streben keine vollständige Nachbildung der offiziellen CLI an. Die gemeinsamen Pakete liegen im Repository `reglev/runpod-rs`; die Projekt-Repositories verwenden eine feste Revision daraus.

## Verbindliches Ziel: native Rust-CLIs ab M1

`runpod-llm`, `runpod-comfyui` und die optionale allgemeine CLI `rp` werden von Anfang an in Rust entwickelt. Jedes Projekt liefert ein eigenes ausführbares Programm ohne Cockpit, Python, Bash oder `runpodctl` als Laufzeitvoraussetzung. Die bisherigen Skripte dienen als Referenz und bleiben separat nutzbar. Kein Shell-Wrapper als erste Ausbaustufe.

- **Zielplattformen:** Linux x86_64/ARM64, macOS Apple Silicon/Intel und Windows x64 (MSVC). Native CI-Jobs für Linux, macOS und Windows ab M1; weitere Architekturen separat bauen und den tatsächlichen Teststand ausweisen.
- **Werkzeuge:** `clap` für Argumente und Hilfe, `serde`/`serde_json` für den Vertrag, `tokio` für asynchrone Abläufe. Gemeinsame Typen in einem kleinen versionierten `runpod-plugin-api`-Crate ohne GUI-Abhängigkeiten. CLI-Builds dürfen iced nicht mitbauen.
- **Portabilität:** `PathBuf` und native Konfigurationspfade, Windows-`.exe` bei der Plugin-Auflösung, UTF-8 und CRLF bei Profilen, Tests mit Leerzeichen und Umlauten. Betriebssystem-Schlüsselbund über die Vault-Abstraktion. Abbruch, Prozessverwaltung und Sperren auf allen drei Systemen testen.
- **Systemabhängigkeiten:** SSH und Tunnel über eine austauschbare Schnittstelle; wenn System-OpenSSH erforderlich ist, prüft `doctor` die Verfügbarkeit. Lokale Linux-Sonderwege wie `systemd`, `/dev/shm` und `rrsync` sind keine Voraussetzung für den Profilbetrieb. Remote-Kommandos auf Linux-Pods klar von lokalen Anforderungen trennen. Nicht unterstützte Zusatzfunktionen einzeln kennzeichnen.
- **Auslieferung:** Pro Zielplattform eigenständiges CLI-Archiv mit Binary, Manifest, Beispielprofil, Prüfsummen und Kurzanleitung. Bereits ab M1 auf sauberen Systemen `--help`, `doctor`, `profiles list --json` und einen simulierten Status ohne installiertes Cockpit prüfen.

## Architekturentscheidung

Jedes Projekt liefert eine eigenständig installierbare CLI und ein kleines `runpod-plugin.toml`. Das Cockpit startet die CLI als lokalen Prozess und zeigt deren strukturierte Ergebnisse nativ in iced an. Dieselben Befehle funktionieren im Terminal, in Skripten und in CI ohne installiertes Cockpit. Keine laufende Desktop-App, kein zentraler HTTP-Server und keine dynamische Rust-Bibliothek erforderlich.

**Vereinheitlichen:** Befehle, Profilidentität, Zustände, Fehler, Fortschritt und die Bedeutung von Aktionen. **Projektspezifisch lassen:** Konfigurationsformat, Engines, Modellbereitstellung, Tunnel, Workflows und Batchverarbeitung. Bestehende Profile bleiben an ihrem Ort.

| Baustein | Zuständigkeit |
|---|---|
| `runpod-core` (aus den UI-unabhängigen Diensten in `src/lib.rs`) | REST v2, Konten, Vault, Pod- und Volume-Aktionen, Containerstatus, Migration und S3. Als versioniertes Rust-Paket ohne iced nutzbar. |
| `runpod-llm` | Eigene CLI, LLM-Profile, Strata, llama.cpp, vLLM, Ollama, Modellstatus, Tunnel und bestätigter Engine-Wechsel. |
| `runpod-comfyui` | Eigene CLI, ComfyUI-Profile, Dienstbereitschaft, später Batch und Resume. |
| Cockpit | Add-ons registrieren, Konto und Profil auswählen, Aktionen prüfen und bestätigen, Fortschritt anzeigen, Ressourcen gruppenübergreifend zuordnen. Allgemeine Pod- und Volume-Verwaltung bleibt im Basisprogramm. |
| Optionale `rp`-CLI | Gemeinsame Kontoverwaltung und bestehende Statusabfragen. Neue Befehle nur bei einem konkreten Mehrwert gegenüber `runpodctl`. |

Das Protokoll ist die verbindliche Schnittstelle. Ein gemeinsames Rust-Paket ist eine Wiederverwendungsmöglichkeit, keine Vorgabe für Drittanbieter. Der Katalog v1 und seine Schemas liegen in `runpod-rs`. Projekte testen gegen eine feste Revision, ohne benachbarten Checkout.

## 1. Bestand und Migrationsgrenzen

| Python-Gruppe | Projekt | Quellen und Besonderheiten |
|---|---|---|
| LLM Profile | `../runpod-llm` | `conf/*/config.env` und Root-`config.env`; `.active-conf`, Modell- und Tunnelstatus, optionaler In-place-Wechsel. |
| ComfyUI Profile | `reglev/runpod-comfyui` | `conf/*/config.env`; `.active-conf`, Dienststatus, Batch und Wiederaufnahme. Die frühere Kopie unter `reglev/runpod/comfyui` bleibt als Bestand erhalten. |

Beide Projekte haben bereits `up.sh`, `status.sh` und `down.sh` mit `--conf`. Beide `down.sh` rufen **`pod remove`** auf. Auch Kostenwächter und `--auto-down` können Pods entfernen. `up.sh` kann Ressourcen erstellen und die aktive Konfiguration verändern. Deshalb keine direkte Zuordnung von `down.sh` zu „Stoppen“ und kein ungeprüftes Ausführen von `up.sh` über die GUI.

Die bisherigen Shell-Befehle bleiben eigenständig nutzbar. Übergangsadapter dürfen ihre Abhängigkeiten wie Bash und `runpodctl` für den bisherigen Terminalbetrieb voraussetzen. Der neue Cockpit-Livepfad verwendet direkt REST v2 über den Core und benötigt kein `runpodctl`. Projektlogik schrittweise von Provisionierung und Kontozugriff trennen. Bereits laufende Kostenwächter vor Übernahme melden; bei ungeklärter automatischer Löschung keine Übernahme.

## 2. Gemeinsame CLI v1

Beispiele für beide Projekte, jeweils mit explizitem Profil und bei Live-Aktionen explizitem Konto:

```bash
runpod-llm profiles list
runpod-llm status --profile llama-local --account work --json
runpod-llm plan start --profile llama-local --account work --json
runpod-llm start --profile llama-local --account work
runpod-llm repair tunnel --profile llama-local --account work
runpod-comfyui profiles list --json
runpod-comfyui status --profile 4090 --account work
runpod-comfyui start --profile 4090 --account work
runpod-comfyui stop --profile 4090 --account work
```

- **Pflicht für lesende Add-ons:** `describe`, `doctor`, `profiles list`, `status`. `profiles list` funktioniert offline. `doctor` prüft lokale Voraussetzungen ohne Änderungen. Kein Parsen übersetzter Terminaltexte.
- **Optional nach Fähigkeit:** `plan`, `start`, `stop`, `repair tunnel`, `switch`, `profiles rename`, `batch run`, `batch resume`. Das Cockpit bietet nur deklarierte und auf der Plattform verfügbare Aktionen an. Allgemeines Löschen bleibt im Ressourcenbereich.
- Standardausgabe für Menschen; `--json` liefert genau ein maschinenlesbares Ergebnis. `--events` liefert bei längeren Aktionen zeilenweise JSON mit `request_id`, fortlaufender Nummer, Phase und genau einem Abschluss (`result` oder `error`). Diagnoseausgaben getrennt und bereinigt. Zeitlimit, Ausgabegröße und Protokollversion prüfen.
- Stabile Fehlercodes wie `CAPACITY_UNAVAILABLE`, `PROFILE_CONFLICT`, `ACCOUNT_MISMATCH`, `OUTCOME_UNKNOWN`; Exitcode 0 bei erfolgreicher Abfrage, auch wenn der Dienst gestoppt ist. Unbekannte Zustände nicht als „aus“ interpretieren. Das Cockpit übersetzt Codes in DE/EN/ES.
- `plan` ist nebenwirkungsfrei und nennt Konto, Profil, betroffene IDs, neue Ressourcen, Speicherwirkung, Kosten soweit bekannt und etwaige Dienstunterbrechungen. GUI und interaktive CLI bestätigen denselben Plan. Im Maschinenmodus nur mit bestätigtem Plan-Hash, vor Ausführung erneut prüfen; bei Abweichung neu planen. Keine interaktiven Rückfragen im Plugin-Prozess.

Beispielmanifest für die erste, lesende Version:

```toml
protocol = 1
id = "runpod.llm"
name = "LLM Profile"
executable = "bin/runpod-llm"
capabilities = ["profiles.list", "status", "doctor"]
```

Beispiel für einen erfolgreichen Statusabruf mit noch fehlendem Tunnel:

```json
{
  "protocol": 1, "plugin": "runpod.llm", "profile": "llama-local",
  "account": "work", "pod_id": "examplepod", "volume_ids": ["examplevol"],
  "engine": "llama.cpp", "container": "ready", "service": "ready",
  "tunnel": "missing", "storage": "ok", "actions": ["repair.tunnel"]
}
```

Die Ressourcen-ID und der Containerstatus werden mit dem Core abgeglichen. Erst positive Containerlaufzeit, erreichbarer Dienst und ggf. erforderlicher Tunnel ergeben „Bereit“. ComfyUI meldet `tunnel: not_required`. Fehlende Daten als `unknown` ausweisen. Bei vollem Speicher zur passenden Volume-Ansicht führen.

## 3. Ausführung und Konten

1. **Registrierung:** Projektordner oder installiertes Manifest auswählen. Bekannte Nachbarpfade und `RUNPOD_COCKPIT_PROJECTS` als Importvorschläge lesen. Keine Programme automatisch aus gefundenen Ordnern starten. Nur explizit aktivierte lokale Add-ons ausführen, Pfade validieren, Argumente ohne Shell übergeben. Ein lokaler Prozess ist keine Sandbox.
2. **Identität:** Konto-ID, Plugin-ID und stabile Profil-ID bilden den Schlüssel. Anzeigename und Verzeichnispfad sind veränderlich. Root-Profil eindeutig kennzeichnen. Zuordnung über bestätigte Ressourcen-IDs; Namensähnlichkeit oder gemeinsames Volume allein reichen nicht. Bei Mehrdeutigkeit manuell zuordnen.
3. **Authentifizierung:** Standalone-CLIs können über den gemeinsamen Core selbst ein Konto einrichten und auswählen. Im Cockpit bleibt der Schlüssel beim Host: lokale Profilbeschreibung und Ressourcenplan kommen vom Plugin, REST-Aktionen führt der Host aus. Für den GUI-Modus hierfür separate `--host-managed`-Aufrufe mit bereinigtem Ressourcenstatus über stdin und projektspezifischen Schritten am bestätigten Pod vorsehen. Keine zweite Provisionierung durch das Plugin. Temporäre Konten funktionieren ohne Speicherung. Keine Schlüssel in Argumenten, Manifesten, Events oder Logs; `~/.runpod/config.toml` nie schreiben.
4. **Gemeinsamer Ablauf:** Standalone orchestriert die Projekt-CLI denselben Plan mit eingebundenem Core. In der GUI orchestriert der Host und ruft die Projektphasen einzeln auf. `stop` stoppt ausschließlich; fehlt die Stop-Aktion, ist sie nicht verfügbar. Löschen erfordert die Eingabe des angezeigten Ressourcennamens. Keine automatische Löschung bei Abbruch, Fehler, Wechsel oder Migration.
5. **Parallelität:** GUI und CLI verwenden gemeinsame lokale Sperren je Konto und betroffener Ressource, einschließlich gemeinsam genutzter Volumes. Vor Änderungen Livezustand erneut lesen. Bei Abbruch bereits angelegte Ressourcen anzeigen. Bei unklarem Ausgang zuerst abgleichen, niemals blind erneut erstellen. Nur eine Instanz steuert Retry und Migration.

## 4. Umsetzung in Etappen

| Etappe | Umsetzung | Abnahme |
|---|---|---|
| **M0 – Vertrag** | Beide Projekte auf implizite Änderungen, Kostenwächter, Plattformanforderungen und Statusfelder prüfen. CLI-v1-Schemas, Beispiele und Testdaten festlegen. | Beide Projekte können denselben Vertrag implementieren; Stoppen und Entfernen sind eindeutig getrennt. |
| **M1 – Native Rust-CLIs** | In beiden Projekten Rust-Binary mit Manifest, `describe`, `doctor`, `profiles list` und lesendem Status umsetzen. Gemeinsame Vertragstypen und den lesenden REST-/Vault-Core ohne iced bereits jetzt auskoppeln. Konfiguration als Daten lesen, nicht als Shell-Code ausführen. | Beide Listen stimmen mit `python-final` überein, einschließlich Root-Profil. Native CI auf Linux, macOS und Windows; ohne Cockpit und ohne Schreibzugriff auf Projektdateien nutzbar. |
| **M2 – Native Profilansicht** | Plugin-Registry und Prozessadapter außerhalb von iced; Live-Tab „Profile“ mit Gruppe, Profil, Engine, Pod, GPU, Volume, DC, Dienststatus und Endpunkten. Verknüpfung aus Pods und Volumes. | Gruppen unabhängig auswählbar. Letzte Auswahl je Konto und Gruppe gespeichert, `.active-conf` nur initialer Vorschlag. „Zum aktiven Profil“ ändert nur die Auswahl. Demo bleibt simuliert. |
| **M3 – Erster schreibender Liveablauf** | Gemeinsamen Core um schreibende Aktionen erweitern. LLM mit einer Engine als Pilot: Plan → Bestätigung → Pod bereit → Dienst starten → ggf. Tunnel → Status → Stoppen. | Dieselbe Aktion funktioniert per CLI ohne GUI und per GUI ohne `runpodctl`. Kein Doppelstart, kein Ressourcenverlust, klare Fehler bei CUDA oder Kapazität. |
| **M4 – Beide Gruppen vollständig** | Weitere LLM-Engines, gezielte Reparatur, bestätigter In-place-Wechsel, ComfyUI-Start und Dienstprüfung. Profilumbenennung im jeweiligen Projekt einschließlich Referenzen und `.active-conf`. | Profilkonflikte über Gruppengrenzen erkannt; Wechsel nur bei kompatiblem Pod und eindeutigem Volume. Umbenennung erhält Zuordnung und ist bei Fehlern rücksetzbar. |
| **M5 – Distribution und Erweiterungen** | Native Pakete je Plattform, Installationsanleitung, Beispiel-Plugin, Kompatibilitätsmatrix. Optional `rp`, ComfyUI-Batch/Resume und weitere Projekte. | Frische Installation jeder CLI ohne Cockpit getestet. Fehlende Plattformfunktionen werden klar angezeigt; inkompatible Plugins blockieren das Basisprogramm nicht. |

## 5. Prüfstrategie und erste Lieferung

- Gemeinsame Vertragstests für beide CLIs: gültige und fehlerhafte Antworten, unbekannte Version, fehlende Tools, Zeitüberschreitung, Prozessabbruch, keine Geheimnisse. GUI-Simulationen mit Fake-Plugins für alle drei Sprachen und Designs.
- Offline-Fälle: gleicher Profilname in zwei Gruppen, Root-Profil, falsches Konto, konkurrierende Starts, fehlender Tunnel, Dienst noch nicht bereit, volles Volume, Kostenwächter, abgebrochene Erstellung und nicht unterstütztes Stoppen.
- Erst nach Offline-Abnahme begrenzter Live-Test mit separaten Testressourcen im vereinbarten Gesamtbudget von 2 USD, sofern noch verfügbar. Kosten und verbleibende Ressourcen dokumentieren. Keine automatischen Löschungen.

**Erste Lieferung: M0–M2 für beide Projekte.** Damit lassen sich echte Profile in den nativen Rust-CLIs und im Cockpit auswählen und prüfen, während die vorhandenen Skripte weiter nutzbar sind. In M0 die Veröffentlichung der gemeinsamen Rust-Pakete festlegen, vor M3 die LLM-Pilotengine auswählen.
