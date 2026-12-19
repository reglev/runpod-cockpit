# Runpod Cockpit

Lokales Desktop-Cockpit (Python 3 + Tkinter, nur Standardbibliothek) für
Runpod-Deployments. Es steuert die Projekte über deren vorhandene Skripte
(`up.sh`, `status.sh`, `down.sh`) und bietet eine klare Statuszeile,
Kontostand/Usage, Volume-Verwaltung und automatische Problemlösung.

Aktuell werden die Profile des LLM-Projekts (`../runpod-llm`) gesteuert; die
Erweiterung auf weitere Runpod-Projekte (z. B. ComfyUI) folgt.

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
    `POD läuft, Volume voll` oder anderes Profil auf demselben Volume — mit
    Button **„Problem beheben“**
  - neutral: `Kein POD aktiv` mit Button **„Starten“**
- **Problem beheben** wählt automatisch die passende Aktion: Tunnel starten
  (`--tunnel-only`), `up.sh`-Reparaturlauf (inkl. GPU-Retry), Profilwechsel
  oder Anleitung bei vollem Volume (mit Button ins Volumes-Menü).
- **Credits-/Usage-Zeile**: eigener Hintergrund-Thread alle 60 s —
  `runpodctl user` (Credits, Verbrauch $/h, Spend-Limit) und
  `runpodctl billing pods --pod-id …` für alle aktiven Pods.
- **Profilauswahl** aus `conf/*/config.env` + Root-`config.env`, vorausgewählt
  nach `.active-conf`; Engine-Badge (`Strata`, `llama.cpp`, `vLLM`, `Ollama`,
  `ComfyUI`).
- **Profil umbenennen** (`conf/<name>/`, passt `.active-conf` an).
- **Starten / Stoppen / Status**: rufen `up.sh`/`down.sh`/`status.sh --conf
  <profil>` auf. „Starten“ ist bei grünem Status deaktiviert (`✓ Läuft bereits`).
- **Volumes…**: alle Network Volumes des Accounts; **vergrößern** (nur größer,
  mit Kostenanzeige) oder **löschen** (mit doppelter Bestätigung).
- **Log-Bereich** mit Live-Ausgabe aller Aufrufe; Aktionen sind serialisiert.

## Tests

```bash
python3 -m unittest discover -s tools -q
```
