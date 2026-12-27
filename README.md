# Runpod Cockpit

**GPU finden. Kosten im Blick behalten. Pods und Profile nativ verwalten.**

Runpod Cockpit ist eine native Desktop-App für Linux, macOS und Windows. Sie
bringt GPU-Verfügbarkeit, Stundenpreise, Pod- und Volume-Verwaltung,
Containerdiagnose und lokale LLM-/ComfyUI-Profile in ein Fenster. Die
Live-Verwaltung nutzt die Runpod-API v2 direkt; für den normalen Betrieb sind
weder Python noch `runpodctl` nötig.

[**Download**](https://github.com/reglev/runpod-cockpit/releases/latest) ·
[Schnellstart](#schnellstart) ·
[English](docs/QUICKSTART.md#english) ·
[Español](docs/QUICKSTART.md#español) ·
[Handbuch](docs/HANDBUCH.md) · [Änderungen](CHANGELOG.md) ·
[Roadmap](ROADMAP.md)

![Übersicht mit Guthaben, stündlichen Compute-Kosten, drei Pods und ihren Network Volumes](docs/images/overview.png)

*Die Screenshots zeigen die echte Oberfläche mit Beispieldaten. Preise und
Verfügbarkeiten sind keine Live-Angebote.*

## Schnellstart

**Welche Version?** Der veröffentlichte Download eignet sich zum Ausprobieren.
Für Profilpakete, native Profilaktionen und die direkte Regionswahl verwende
den Quellcode dieses Branches. Diese Funktionen sind in `v0.1.0` noch nicht enthalten.

### Linux · x86-64

Lade `runpod-cockpit-linux-x86_64.tar.gz` aus dem [neuesten
Release](https://github.com/reglev/runpod-cockpit/releases/latest) herunter.
Öffne im Download-Ordner ein Terminal:

```bash
tar -xzf runpod-cockpit-linux-x86_64.tar.gz
./runpod-cockpit --demo
```

**Die Demo braucht keinen API-Key und verursacht keine Runpod-Kosten.** Wähle
das Profil `mistral`, starte den simulierten Pod und beobachte die
Statusanzeige. Für den normalen Start genügt `./runpod-cockpit`;
`./runpod-cockpit --version` zeigt die installierte Version.

### Aus dem Quellcode · Linux, macOS und Windows

Du brauchst [Rust](https://rustup.rs/) (Stable, mindestens 1.88) und Git mit
SSH-Zugriff auf das **private** Repository
[`reglev/runpod-rs`](https://github.com/reglev/runpod-rs). Cargo lädt die
festgelegte SDK-Version beim Build; die fertige App braucht weder Python noch
`runpodctl`.

```bash
git clone git@github.com:reglev/runpod-cockpit.git
cd runpod-cockpit
cargo run --locked -- --demo
```

Für den normalen Start `cargo run --locked`, für eine optimierte Version
`cargo build --release --locked`. Die Datei liegt in `target/release/`, unter
Windows mit `.exe`.

## Vom Login zum Pod

1. **Konto verbinden.** Öffne aus der Demo die Kontenauswahl oder starte ohne
   `--demo`. Füge einen [Runpod-API-Key](https://console.runpod.io/user/credentials)
   ein und wähle **Verbindung prüfen**. Zum Ansehen genügen Leserechte; eine
   vorhandene `runpodctl`-Konfiguration wird optional schreibgeschützt für die
   Sitzung übernommen. Schlüssel lassen sich nur für die Sitzung oder im
   Schlüsselbund des Betriebssystems speichern. **Trennen** wechselt das Konto,
   stoppt aber keine Pods.
2. **GPU finden.** Öffne die GPU-Suche mit **Strg+G** (macOS: **Cmd+G**), wähle
   Secure oder Community, filtere nach VRAM und vergleiche Stundenpreise. Ein
   Klick auf ein Angebot öffnet Image- und Vorlagenauswahl.
3. **Start verfolgen.** Prüfe die Zusammenfassung vor der kostenpflichtigen
   Erstellung. Unter **Pods** siehst du Image-Layer, Containerlaufzeit,
   Hostfehler und bei CUDA-Konflikten benötigte und verfügbare Version. SSH und
   HTTPS werden erst bei positiver Containerlaufzeit angeboten.

![GPU-Suche mit Filtern für Cloud, Anzahl und VRAM sowie einer nach Verfügbarkeit sortierten Preisliste](docs/images/gpus.png)

## Profile nativ steuern

### Ein Profilpaket hinzufügen

1. Lade [LLM](https://github.com/reglev/runpod-llm) oder
   [ComfyUI](https://github.com/reglev/runpod-comfyui) herunter und entpacke
   das Projekt, z. B. unter `plugins/` neben der Cockpit-Anwendung.
2. Öffne **Profile → Plugin hinzufügen**. Wähle den vorgeschlagenen Eintrag
   oder über **Durchsuchen…** den Ordner mit `runpod-plugin.toml`.
3. Wähle einen **Arbeitsbereich** für deine persönlichen Profile, etwa
   `Dokumente/Runpod/LLM`. Klicke **Arbeitsbereich einrichten**.
4. Wähle ein Profil und klicke auf **Status prüfen**. Ein **●** markiert
   laufende Profile. Der Profilname im Banner wechselt zum aktiven Pod.

Du hast schon einen Projektordner? Öffne ihn über **Profile neu laden**.
[Eigene Profilpakete erstellen](docs/PLUGINS.md) ·
[Status und Reparatur](docs/HANDBUCH.md#live-verwaltung)

![Profile mit aktivem Pod, Tunnelstatus und Prüfzeit](docs/images/profiles.png)

### Start, Stopp und Kosten

- **Gemeinsame native Abläufe:** Cockpit und die Profil-CLIs `runpod-llm` und
  `runpod-comfyui` nutzen denselben Rust-Controller `runpod-workflows` aus
  [`runpod-rs`](https://github.com/reglev/runpod-rs). Lokal werden nur
  **OpenSSH (`ssh`) im PATH** und ein passender SSH-Schlüssel benötigt – keine
  lokalen Bash-Skripte, `jq`, `curl` oder `runpodctl`. Das Einrichtungs- und
  Modelldownload-Skript läuft ausschließlich per Bash im entfernten
  Linux-Container. **Starten** kann kostenpflichtige Pods und Volumes anlegen;
  **Problem beheben** startet Einrichtung und Dienst neu, wobei Kosten
  weiterlaufen können. **Tunnel reparieren** verbindet nur den lokalen
  SSH-Tunnel neu. Ein In-place-Engine-Wechsel ist nur bei ausdrücklich dafür
  konfigurierten, kompatiblen LLM-Profilen möglich.
- **Pod entfernen:** **Stoppen (Pod entfernen)** verlangt die Eingabe des
  angezeigten Pod-Namens und prüft ID, Name und Volume erneut. Danach wird der
  Pod entfernt; das Network Volume und seine Daten bleiben erhalten.
- **Kostenschutz:** Ist in `config.env` `COST_GUARD_HOURS` gesetzt (ganze Zahl
  von 1 bis 8760), sendet Cockpit beim Neuerstellen oder erneuten Starten eines
  gestoppten Pods ein serverseitiges `stopAt`. Ein bereits laufender Pod behält
  seine bisherige Frist. Das ist ein **Stopp, keine Löschung**: Volume-Speicher
  und andere Kosten können weiterlaufen. Ohne `COST_GUARD_HOURS` gibt es keinen
  automatischen Stopp; Timer alter Shell-Skripte bleiben unabhängig davon aktiv.
- **Abbrechen:** **Abbrechen** beendet den lokalen Ablauf. Bereits erstellte
  Cloud-Ressourcen und auf dem Pod gestartete Prozesse können weiterlaufen und
  Kosten verursachen.

## Migration und Datenübernahme

- **Direkte Migration mit gewähltem Rechenzentrum:** Unter **Pods** oder direkt
  an einem Network Volume lässt sich ein Ziel unabhängig von einem
  Startfehler wählen. Bei laufenden Pods zuerst Schreibzugriffe stoppen und den
  Pod stoppen, nicht entfernen. Der Quell-Pod und seine Volumes bleiben immer
  erhalten; es wird nichts automatisch gelöscht. Nach Fehlern oder Abbruch
  können neu angelegte Volumes und der Quell-Pod weiter Kosten verursachen.
- **Network Volume:** Am selben Standort wird das vorhandene Volume ohne
  Datenkopie wiederverwendet. Für ein anderes Rechenzentrum wird ein neues
  Volume angelegt und über die Runpod S3-API kopiert; beide Standorte müssen
  S3 unterstützen und ein separater S3-Schlüssel muss im Vault hinterlegt sein.
  Dateien werden einzeln mit Größen-/ETag- bzw. SHA-256-Prüfung übertragen,
  vorhandene abweichende Ziele führen zum Abbruch. S3 überträgt keine
  Linux-Dateirechte, Eigentümer oder Symlinks und ist kein eingefrorener
  Snapshot.
- **Global Volume:** Ein exklusives Global Volume wird direkt wiederverwendet
  und nicht kopiert. Mehrere Global Volumes oder eine Kombination mit lokaler
  Volume-Disk werden nicht unterstützt.
- **Lokale Volume-Disk:** Standardmäßig wird nur die Konfiguration übernommen;
  der neue Pod erhält eine leere Disk. Optional gibt es die **experimentelle
  Kopie per CPU-only + rsync** mit Root-/Terminal-Berechtigung, `rsync`, SSH-
  Werkzeugen, `/usr/bin/rrsync` im Ziel-Image, Bash und GNU-Werkzeugen,
  direktem IPv4-SSH-Endpunkt und leerem Mount-Pfad. Die Quellanwendung läuft
  dabei auf CPU, **beide Pods können Kosten verursachen**, und der Quell-Pod
  bleibt gestoppt erhalten. Schreibzugriffe vorher stoppen und nach Fehlern
  beide Pods prüfen.
- **Ohne persistenten Speicher oder mit unbekanntem Speicherprofil:** Es wird
  nur die Konfiguration übernommen; es werden keine Dateien kopiert.
- **Automatische Migration:** Optional bei ausdrücklicher GPU-
  Kapazitätsablehnung für gestoppte, entsperrte Pods mit bekanntem GPU-Modell,
  Cloud und Standort. Sie wechselt weder GPU-Typ noch Rechenzentrum und bricht
  ab, wenn der Listenpreis über dem bisherigen Compute-Preis liegt. Das ist
  keine verbindliche Preisgarantie.

## Kosten und Alltag

- **Guthaben und Stundenrate:** Die Übersicht zeigt Guthaben und die Summe der
  Compute-Preise laufender Pods pro Stunde. **Speicher und andere Dienste sind
  nicht enthalten** und können auch bei gestoppten Pods weiter berechnet
  werden.
- **Konten und Schlüsselbund:** Gespeicherte Schlüssel liegen im
  Betriebssystem-Schlüsselbund (Linux mit entsperrtem Secret Service, macOS
  Keychain, Windows Credential Manager). Ohne Schlüsselbund funktioniert der
  Sitzungsmodus.
- **Volumes:** Network Volumes lassen sich anlegen, umbenennen, vergrößern und
  löschen. Vor dem Löschen prüft das Cockpit, ob Pods sie verwenden.
- **Sprache und Design:** Die Oberfläche spricht **Deutsch, Englisch und
  Spanisch**; beide Einstellungen bleiben nach dem Neustart erhalten.

![Offline-Demo mit Profilauswahl, Status und Ereignisprotokoll](docs/images/demo.png)

## Profil-CLIs und ergänzende Tools

Die eigenständigen Binaries liegen in
[`runpod-llm`](https://github.com/reglev/runpod-llm) und
[`runpod-comfyui`](https://github.com/reglev/runpod-comfyui). Sie lesen Profile
explizit über `--root`, bieten `describe`, `doctor`, `profiles list`, `status`,
`start`, `stop` und für LLM auch `repair-tunnel` und `switch-engine`, validieren mit
`--dry-run` ohne Cloud-Zugriff und verlangen für Änderungen `--account` und
`--confirm`; `stop` und `switch-engine` benötigen zusätzlich `--pod-id` und
`--pod-name`. Die ergänzende CLI `rp` im Repository
[`runpod-rs`](https://github.com/reglev/runpod-rs) speichert Konten lokal und
fragt Pods und Volumes lesend ab. Befehle und Beispiele stehen in der
[runpod-rs-README](https://github.com/reglev/runpod-rs).

## Mehr erfahren

[Handbuch und Tastenkürzel](docs/HANDBUCH.md) ·
[Englischer Schnellstart](docs/QUICKSTART.md#english) ·
[Inicio rápido en español](docs/QUICKSTART.md#español) ·
[Versionsregeln](docs/RELEASES.md) ·
[Python-Archiv](https://github.com/reglev/runpod-cockpit/tree/archive/python-final)

Runpod Cockpit ist ein unabhängiges Projekt. Für allgemeine Aufgaben im
Terminal gibt es die offizielle
[Runpod-CLI `runpodctl`](https://github.com/runpod/runpodctl).
