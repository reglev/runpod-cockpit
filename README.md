# Runpod Cockpit

**Native Rust-Desktop-App für Linux, macOS und Windows.**

**Welche GPU ist frei? Was kostet der laufende Pod? Und warum klappt SSH noch nicht?**
Runpod Cockpit bringt GPU-Suche, Kosten und Containerstatus in ein natives Desktopfenster.
Vom ersten Preisvergleich bis zur SSH-Sitzung kannst du im Cockpit bleiben.

[**Download**](https://github.com/reglev/runpod-cockpit/releases/latest) · [Schnellstart](#schnellstart) · [English](docs/QUICKSTART.md#english) · [Español](docs/QUICKSTART.md#español) · [Handbuch](docs/HANDBUCH.md) · [Änderungen](CHANGELOG.md) · [Roadmap](ROADMAP.md)

![Übersicht mit Guthaben, stündlichen Compute-Kosten, drei Pods und ihren Network Volumes](docs/images/overview.png)

*Die Screenshots zeigen die echte Oberfläche mit Beispieldaten. Preise und Verfügbarkeiten sind keine Live-Angebote.*

## Schnellstart

### Linux · x86-64

Lade das Linux-Archiv aus dem [neuesten Release](https://github.com/reglev/runpod-cockpit/releases/latest) herunter. Öffne im Download-Ordner ein Terminal:

```bash
tar -xzf runpod-cockpit-linux-x86_64.tar.gz
./runpod-cockpit --demo
```

**Die Demo braucht keinen API-Key und verursacht keine Runpod-Kosten.** Wähle das Profil `mistral`, starte den simulierten Pod und beobachte die Statusanzeige. Für den normalen Start genügt `./runpod-cockpit`. Mit `./runpod-cockpit --version` prüfst du die installierte Version.

### Aus dem Quellcode · Linux, macOS und Windows

Du brauchst [Rust](https://rustup.rs/) (Stable, mindestens 1.88) und Git mit SSH-Zugriff auf das private [runpod-rs](https://github.com/reglev/runpod-rs). Cargo lädt die festgelegte SDK-Version beim Build. Für die fertige App brauchst du weder das SDK noch Python oder `runpodctl`.

```bash
git clone git@github.com:reglev/runpod-cockpit.git
cd runpod-cockpit
cargo run --locked -- --demo
```

Für den normalen Start: `cargo run --locked`. Für eine optimierte Version: `cargo build --release --locked`. Die Datei liegt in `target/release/`, unter Windows mit `.exe`.

## Vom ersten Login zum Pod

1. **Konto verbinden.** Öffne aus der Demo die Kontenauswahl oder starte die App ohne `--demo`. Füge einen [Runpod-API-Key](https://console.runpod.io/user/credentials) ein und klicke auf **Verbindung prüfen**. Zum Ausprobieren reichen Leserechte. Eine vorhandene `runpodctl`-Konfiguration kannst du auch schreibgeschützt verwenden.
2. **GPU finden.** Öffne die GPU-Suche mit **Strg+G** (macOS: **Cmd+G**). Wähle Secure oder Community, filtere nach VRAM und vergleiche die Stundenpreise. Ein Klick auf ein Angebot öffnet die Image- und Vorlagenauswahl.
3. **Start verfolgen.** Prüfe vor der kostenpflichtigen Erstellung die Zusammenfassung. Unter **Pods** siehst du, ob das Image noch entpackt wird, der Container läuft oder ein Startfehler vorliegt. SSH und HTTPS werden erst bei positiver Containerlaufzeit angeboten.

![GPU-Suche mit Filtern für Cloud, Anzahl und VRAM sowie einer nach Verfügbarkeit sortierten Preisliste](docs/images/gpus.png)

## Was im Alltag hilft

- **Kosten im Blick:** Die Übersicht zeigt Guthaben und die Compute-Kosten laufender Pods pro Stunde. Speicher kostet separat und kann auch bei gestoppten Pods weiter berechnet werden.
- **Startprobleme erkennen:** Ein Pod kann bereits `RUNNING` melden, während sein Container noch startet. Das Cockpit zeigt Image-Layer, Hostfehler und bei CUDA-Konflikten die benötigte und verfügbare Version.
- **GPU wechseln:** Unter **Pods → Starten → Migrieren / GPU wählen** kannst du für geeignete Pods ein anderes Angebot auswählen. Der Quell-Pod bleibt erhalten. Eine lokale Disk ist am Ziel standardmäßig leer. Lies vor dem Wechsel die [Hinweise zur Datenübernahme](docs/HANDBUCH.md#live-verwaltung).
- **Konten trennen:** Verwende einen Schlüssel nur für die Sitzung oder speichere ihn im Schlüsselbund des Betriebssystems. **Trennen** wechselt das Konto, stoppt aber keine Pods.
- **Profile steuern:** Der Tab **Profile** liest lokale LLM- und ComfyUI-Konfigurationen und prüft Pod, Volume-Zuordnung, API und Tunnel nativ in Rust. Ein **●** markiert aktive Profile. Im Banner wechselst du zum laufenden Profil. **Umbenennen** funktioniert ebenfalls ohne Shell. **Starten**, **Problem beheben**, **Tunnel reparieren** und **Stoppen (Pod entfernen)** verwenden nach Bestätigung noch Bash-Projektskripte (Linux/macOS). Das Cockpit zeigt Phase, Dauer, Live-Logs und Exit-Code. Bei GPU-Mangel kann der Start wiederholt werden. Konflikte auf demselben Volume und der In-place-Engine-Wechsel werden vor der Ausführung angezeigt.

![Offline-Demo mit Profilauswahl, Status und Ereignisprotokoll](docs/images/demo.png)

Die Oberfläche spricht **Deutsch, Englisch und Spanisch**. Sprache und Design bleiben nach dem Neustart erhalten.

## Mehr erfahren

[Handbuch und Tastenkürzel](docs/HANDBUCH.md) · [Versionsregeln](docs/RELEASES.md) · [Python-Archiv](https://github.com/reglev/runpod-cockpit/tree/archive/python-final)

Runpod Cockpit ist ein unabhängiges Projekt. Für allgemeine Aufgaben im Terminal gibt es die offizielle [Runpod-CLI](https://github.com/runpod/runpodctl).
