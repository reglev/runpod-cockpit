# Runpod Cockpit

## Native Rust-UI – interaktive Demo

Auf `feature/rust-port`: mit aktuellem stabilem Rust `cargo run --locked`
starten. Für ein optimiertes Binary `cargo build --release --locked` verwenden
(`target/release/runpod-cockpit`, unter Windows mit `.exe`). iced zeichnet
die Oberfläche nativ mit Tiny Skia. Das Logo ist eingebettet.

Die Demo arbeitet mit lokalen Beispieldaten. Aktionen ändern nur den
Speicherzustand bis zum nächsten Start; die Designauswahl wird gespeichert.
Es werden keine Projekte, Shell-Skripte oder Runpod-Dienste aufgerufen.
Zum Ausprobieren: `llama-local` für den Profilwechsel, `ComfyUI Profile`
für Start/Abbruch, `Pods → qwen-32b → Neustart` für die Tunnelreparatur.
Der GPU-Retry ist vorerst nur eine Einstellung. Tests: `cargo test --locked`.

## Python-Version (`python-final`)

Lokales Desktop-Cockpit (Python 3 + Tkinter, nur Standardbibliothek) für
Runpod-Deployments. Es steuert die Projekte über deren vorhandene Skripte
(`up.sh`, `status.sh`, `down.sh`) und bietet eine klare Statuszeile,
Kontostand/Usage, Volume-Verwaltung und automatische Problemlösung.

Das Cockpit steuert mehrere Runpod-Projekte über deren vorhandene Skripte
(`up.sh`, `status.sh`, `down.sh`) und bietet eine klare Statuszeile,
Kontostand/Usage, Volume-Verwaltung und automatische Problemlösung.

Standardmäßig erkannt:

| Gruppe | Projekt-Root | Profile |
|---|---|---|
| `LLM Profile` | `../runpod-llm` | `conf/*/config.env` + `config.env` |
| `ComfyUI Profile` | `../runpod/comfyui` | `conf/*/config.env` |

Weitere Projekte per Umgebungsvariable:

```bash
RUNPOD_COCKPIT_PROJECTS="Mein Projekt=/pfad/zum/projekt;Anderes=/pfad2" ./cockpit.py
```

Jedes Projekt braucht `up.sh`, `status.sh`, `down.sh` und `conf/<profil>/config.env`
(oder `config.env` im Root). Die Profilauswahl erfolgt oben über **Gruppe** und
**Profil**; jede Gruppe merkt sich ihr zuletzt gewähltes Profil. Vorauswahl kommt
aus dem `.active-conf` des jeweiligen Projekts.

## Aufruf

```bash
./cockpit.py                       # Fenster starten
./cockpit.py --install-desktop     # Starter im Anwendungsmenü anlegen
```

Benötigt Python 3 mit `tkinter` (CachyOS/Arch: `python-tk` bzw. `tk`) und
`runpodctl` im PATH (`~/.local/bin` wird automatisch ergänzt).

## Funktionen

- **Eine Statuszeile oben** (Dark Mode, Runpod-Icon im Kopf und Fenster):
  - grün: `POD und Tunnel laufen — <profil> (<engine>)` bzw. `POD und Server
    laufen` bei Ollama/Proxy; Button deaktiviert („Alles bereit“)
  - orange: `POD läuft, Tunnel fehlt`, `POD läuft, Server/API antwortet nicht`,
    `POD läuft, Volume voll` — jeweils mit Button **„Problem beheben“**
  - blau (`info`): ein anderes Profil läuft bereits (`Aktiver POD: … ·
    ausgewählt: …`) — Button **„Zum aktiven Profil wechseln“** wechselt direkt
    auf das laufende Profil, ohne etwas zu starten oder zu löschen
  - neutral: `Kein POD aktiv` mit Button **„Starten“**
- **Problem beheben** wählt automatisch die passende Aktion: Tunnel starten
  (`--tunnel-only`), `up.sh`-Reparaturlauf (inkl. GPU-Retry), Profilwechsel
  oder Anleitung bei vollem Volume (mit Button ins Volumes-Menü).
- **Credits-/Usage-Zeile**: eigener Hintergrund-Thread alle 60 s —
  `runpodctl user` (Credits, Verbrauch $/h, Spend-Limit) und
  `runpodctl billing pods --pod-id …` für alle aktiven Pods.
- **Gruppe + Profil** oben: Gruppen wie `LLM Profile` und `ComfyUI Profile`,
  darunter die Profile der gewählten Gruppe. Engine-Badge (`Strata`,
  `llama.cpp`, `vLLM`, `Ollama`, `ComfyUI`). Die Info-Zeile zeigt Pod, GPU,
  Volume, Größe, DC und ggf. die OpenCode-URL.
- **Profil umbenennen** (`conf/<name>/` im jeweiligen Projekt, passt dessen
  `.active-conf` an).
- **Starten / Stoppen / Status**: rufen `up.sh`/`down.sh`/`status.sh --conf
  <profil>` im Projekt-Root des Profils auf. „Starten“ ist bei grünem Status
  deaktiviert (`✓ Läuft bereits`). ComfyUI-Status wird auf dieselben
  Bereitschaftsfelder normalisiert (kein Tunnel nötig → `POD und Server laufen`).
  Bei LLM-Profilen mit `INPLACE_SWITCH=1` kann „Starten“ den laufenden Pod
  eines anderen Profils auf demselben Volume übernehmen und die Engine im
  selben Pod tauschen (kein Pod-Neuaufbau, kein GPU-Stock-Risiko); das Cockpit
  fragt vorher nach.
- **Volumes…**: alle Network Volumes des Accounts inkl. der Profile **aller
  Gruppen**; **vergrößern** (nur größer, mit Kostenanzeige) oder **löschen**
  (mit doppelter Bestätigung).
- **Pods…**: alle Pods des Accounts (auch gestoppte) mit Status, GPU, Kosten/h
  und Profilzuordnung; **Start / Stop / Neustart / Löschen** (mit Bestätigung),
  **Logs…** (letzte Zeilen) und **SSH-Befehl kopieren**.
- **Log-Bereich** mit Live-Ausgabe aller Aufrufe; Aktionen sind serialisiert.

## Tests

```bash
python3 -m unittest discover -s tools -q
```
