# Runpod Cockpit

## Native Rust-UI – Konten und Demo

Auf `feature/rust-port`: mit aktuellem stabilem Rust `cargo run --locked`
starten. Für ein optimiertes Binary `cargo build --release --locked` verwenden
(`target/release/runpod-cockpit`, unter Windows mit `.exe`). iced zeichnet
die Oberfläche nativ mit Tiny Skia. Das Logo ist eingebettet.

### Runpod-Konto verbinden

**Mit bestehender runpodctl-Konfiguration:** Ist `~/.runpod/config.toml`
vorhanden, erscheint im Startfenster eine Karte **runpodctl → Verbinden**.
Erst beim Klick liest das Cockpit den Schlüssel (`apikey`, `apiKey` oder
`api_key` auf oberster Ebene) für diese Sitzung. Es ändert die Datei nicht
und speichert keine Kopie im Vault. Nach einer Schlüsseländerung einfach
trennen und neu verbinden. Die Verbindung nutzt immer die offizielle
Runpod-API v2, unabhängig vom `apiurl`-Eintrag der CLI.

Nach einem erfolgreichen Verbinden merkt sich das Cockpit die zuletzt
verwendete Verbindung (gespeichertes Konto oder `runpodctl`) und verbindet
sich beim nächsten Start automatisch. Schlägt das fehl, erscheint die
Kontenauswahl mit der Fehlermeldung. **Trennen** beendet nur die aktuelle
Sitzung; die zuletzt verwendete Verbindung bleibt gespeichert, bis eine andere
Verbindung erfolgreich hergestellt wurde. Der Sitzungsmodus wird nicht
gespeichert.

**Mit manueller Eingabe:**

1. Im Startfenster einen lokalen Kontonamen wählen (optional, Standard: E-Mail).
2. Unter [Runpod Credentials](https://console.runpod.io/user/credentials) einen
   API-Key erstellen, einfügen und **Verbindung prüfen** wählen. Zum Ansehen
   genügen Leserechte, Änderungen benötigen die entsprechenden Schreibrechte.
3. **Nur für diese Sitzung** oder **Speichern und verbinden** wählen.

Die Kontoprüfung liest `GET /v2/account`. Die Live-Ansicht liest Guthaben,
Pods und Network Volumes über `/v2/billing/balance`, `/v2/pods` und
`/v2/network-volumes` auf `https://api.runpod.io`. Fehlende Leserechte werden
je Bereich angezeigt. Die angezeigte Stundenrate summiert die Compute-Preise
laufender Pods und schließt Speicher und andere Dienste aus. **Trennen**
beendet die Sitzung und führt zurück zur Kontenauswahl.

### Live-Verwaltung

Die Bereiche **Pods** und **Network Volumes** in der Übersicht sind auf der
gesamten Fläche anklickbar. In der GPU-Tabelle öffnet ein Klick auf eine
verfügbare Zeile das Formular zur Pod-Erstellung.

| Tastenkürzel (unter macOS Cmd statt Strg) | Aktion |
| --- | --- |
| Strg+O | Übersicht |
| Strg+P | Pods |
| Strg+N | Network Volumes |
| Strg+G | GPU-Verfügbarkeit |
| Strg+R | Aktuelle Ansicht aktualisieren |

Im Demomodus stehen Strg+P, Strg+N und Strg+R zur Verfügung. Offene
Dialoge haben Vorrang vor Tastenkürzeln.

- **GPU-Verfügbarkeit:** nach Modell und Standort suchen, z. B. `4090 EU`.
  Secure/Community und Anzahl bestimmen die angefragte Konfiguration. VRAM
  gilt pro GPU, der Listenpreis pro Stunde für alle gewählten GPUs zusammen.
  Spaltenüberschriften sortieren die Tabelle. Der Bestand wird beim Öffnen,
  auf Klick oder optional alle 60 Sekunden neu abgefragt. Ohne Standortangabe
  liefert Runpod nur eine allgemeine Verfügbarkeit, keine Reservierung.
- **Pods:** Über eine GPU-Zeile einen Pod mit Image oder Template-ID erstellen.
  **Images durchsuchen** zeigt offizielle und verifizierte Pod-Vorlagen aus
  dem Runpod-Katalog, optional auch die Community-Top-100. Die Suche nach
  Name, Image, Tag und ID läuft innerhalb der gewählten Liste. Die Vorschläge
  berücksichtigen GPU-Typ und deklarierte VRAM-Anforderungen. **Nur Image**
  setzt den Docker-Tag, **Vorlage nutzen** übernimmt stattdessen die Template-ID.
  Die vorgeschlagene Containergröße lässt sich vor der Bestätigung anpassen.
  Optional ein Network Volume desselben Standorts unter `/workspace` einbinden.
  Bestehende Pods lassen sich umbenennen und je nach Status starten, stoppen,
  neu starten oder löschen. Stoppen und endgültiges Löschen sind getrennt.
- **Gestoppten GPU-Pod starten:** Im Startdialog lässt sich die Wiederholung
  bei expliziter Kapazitätsablehnung aktivieren (Standard: 30 Sekunden,
  einstellbar zwischen 5 und 3600 Sekunden).
  Der Grund und die verbleibende Wartezeit stehen direkt am Pod. **Wiederholung
  abbrechen** beendet die Schleife. Auch beim Trennen oder Beenden des Cockpits
  endet sie. Ohne aktivierte Migration wird nur derselbe Pod erneut gestartet.
  Bei einer angenommenen Anfrage prüft das Cockpit den Status bis zu fünf
  Minuten. `EXITED` allein, Kontolimits oder unklare Antworten lösen keinen
  erneuten Start aus. **Letzte Systemereignisse** fragt das Host-Protokoll ab.
- **Automatische Migration** ist pro Start optional. Nur bei einer expliziten
  GPU-Kapazitätsablehnung sucht das Cockpit eine neue Maschine mit identischem
  GPU-Modell, GPU-Anzahl, Cloud und Datacenter-ID. Bei fehlendem Bestand greift
  das gewählte Retry-Intervall. Liegt der Listenpreis über dem bisherigen
  Compute-Preis, wird die Migration abgebrochen. Der Vergleich ist keine
  verbindliche Preisgarantie des Anbieters.
  Ein Ersatz-Pod erhält eine neue ID, die Containerkonfiguration und dieselben
  Network Volumes an denselben Pfaden. Der alte Pod bleibt gestoppt, mögliche
  Speicherkosten laufen weiter. Es werden keine Daten der lokalen Containerdisk
  kopiert. Die Funktion steht für gestoppte GPU-Pods mit exklusiv nutzbaren
  Network Volumes ohne lokale Volume-Disk zur Verfügung. Sie wechselt weder das
  Rechenzentrum noch den GPU-Typ und löscht weder Pods noch Volumes.
- **Ersatz-GPU / anderes Rechenzentrum:** Im Startdialog öffnet **Andere GPU
  / anderes Rechenzentrum** die Auswahl. Gleiches Rechenzentrum verwendet das
  bestehende Volume ohne Datenkopie. Für ein anderes Rechenzentrum wird ein
  neues Network Volume angelegt und über die Runpod S3-API (separater S3-Key
  im Vault) Datei für Datei kopiert, per Größe/ETag bzw. SHA-256 geprüft und
  erst danach der Ersatz-Pod erstellt. Der Fortschritt erscheint am Pod, die
  Übertragung ist abbrechbar. Bei Fehlern bleiben neue Volumes zur Prüfung
  erhalten. Ein Standortwechsel ist nur in S3-fähigen Rechenzentren möglich
  und erfordert Schreibzugriff. Es werden keine alten Pods oder Volumes
  gelöscht.
- **SSH:** Die Schaltfläche öffnet das Systemterminal mit OpenSSH über
  `ssh.runpod.io`. Alternativ den Befehl kopieren. Der Pod muss SSH mit einem
  registrierten öffentlichen Schlüssel unterstützen. Die Anmeldung verwendet
  einen lokalen SSH-Schlüssel, nicht den Runpod-API-Key. Unter **Pods →
  SSH-Schlüssel** stehen `~/.runpod/ssh/runpodctl-ssh-key` und der ältere
  `~/.runpod/ssh/RunPod-Key-Go` zur Auswahl, sofern vorhanden. **OpenSSH**
  verwendet die normale SSH-Konfiguration samt Agent. Die Auswahl gilt für
  das Terminal und den kopierten Befehl.
- **Volumes:** Network Volumes anlegen, umbenennen, vergrößern und löschen.
  Über **GPU-Verfügbarkeit** in einer Volume-Zeile direkt zum Standort springen.
  Das Cockpit prüft vor der Löschung, ob Pods das Volume verwenden.

Live-Änderungen werden erst nach Bestätigung gesendet. Zum Löschen muss
zusätzlich der angezeigte Name eingegeben werden. Bei einem unklaren Ergebnis
nach Verbindungsabbruch zuerst die Liste aktualisieren.

Pro Runpod-Konto kann ein Schlüssel im System hinterlegt und nach erneuter
Prüfung ersetzt werden. Unter Linux wird ein entsperrter Secret Service
benötigt, unter macOS die Keychain und unter Windows der Credential Manager.
Ohne verfügbaren Schlüsselspeicher funktioniert der Sitzungsmodus. In der
Datei `runpod-cockpit/accounts.json` im Konfigurationsordner stehen nur
Konto-ID und Anzeigename. **Lokal entfernen** löscht den gespeicherten Zugang
auf diesem Gerät. Widerrufen lässt sich ein Key in der Runpod-Konsole.

### Demo ohne Konto

**Demo öffnen** arbeitet mit lokalen Beispieldaten. Aktionen ändern nur den
Speicherzustand bis zum nächsten Start. Rechts oben lassen sich Design und
Sprache (**English**, **Deutsch**, **Español**) unabhängig auswählen. Beide
Einstellungen bleiben nach dem Neustart erhalten. Voreinstellung ist Deutsch.
Im Demomodus werden keine Projekte, Shell-Skripte oder Runpod-Dienste aufgerufen.
Zum Ausprobieren: `llama-local` für den Profilwechsel, `ComfyUI Profile`
für Start/Abbruch, `Pods → qwen-32b → Neustart` für die Tunnelreparatur.
Der GPU-Retry ist vorerst nur eine Einstellung. Tests: `cargo test --locked`.

### Wo ändere ich was?

Für die Oberfläche zuerst `App::view` in [src/view.rs](src/view.rs) öffnen.
Die Reihenfolge im Code entspricht dem Fenster von oben nach unten.

| Aufgabe | Einstieg |
| --- | --- |
| Fenstergröße, Startwerte und Nachrichten (`Msg`) | [main.rs](src/main.rs) |
| Kontoeinrichtung und Live-Übersicht | [view/accounts.rs](src/view/accounts.rs), [view/live.rs](src/view/live.rs) |
| GPU-Suche, Live-Formulare und SSH | [live.rs](src/live.rs), [live/](src/live/), [view/live/](src/view/live/) |
| Katalogabfragen und REST-Änderungen | [catalog.rs](src/runpod/catalog.rs), [operations.rs](src/runpod/operations.rs) |
| Sitzungen und Kontowechsel | [accounts.rs](src/accounts.rs) |
| UI-unabhängige Dienste für Vault und REST v2 | [vault.rs](src/vault.rs), [runpod.rs](src/runpod.rs) |
| Kopfzeile, Metriken, Profilauswahl und Konsolen | [view.rs](src/view.rs) |
| Statusmeldung, Farbe und passende Aktion | [view/status.rs](src/view/status.rs) |
| Pod- und Volume-Listen, Doppelklick, Mehrfachauswahl | [view/resources.rs](src/view/resources.rs) |
| Umbenennen, Vergrößern und Bestätigungen | [view/dialogs.rs](src/view/dialogs.rs) |
| Gemeinsame Buttons, Karten und Abzeichen | [view/components.rs](src/view/components.rs) |
| Designs, Icons und [Aurora-Animation](src/design/aurora.rs) | [design.rs](src/design.rs) |
| Reaktion auf Klicks, Eingaben und Timer | [update.rs](src/update.rs) |
| Sprachauswahl und Texte | [i18n.rs](src/i18n.rs), [English](src/i18n/en.rs), [Deutsch](src/i18n/de.rs), [Español](src/i18n/es.rs) |
| Design und Sprache speichern | [settings.rs](src/settings.rs) |
| Ereignisse und übersetzbare Log-Ausgabe | [log.rs](src/log.rs) |
| Beispieldaten, Profilzuordnung und Regeln für Aktionen | [demo.rs](src/demo.rs) |
| Tests der Bedienabläufe | [tests.rs](src/tests.rs) |

**Beispiel: Doppelklick auf einen Pod.** `resource_rows` sendet
`Msg::ShowProfile(index)`. `update` schließt die Liste und wählt das Profil aus.
`view` zeigt daraufhin die neue Gruppe, das Profil und den Status an.
Der Button „Zum aktiven Profil“ sendet dieselbe Nachricht. Der tatsächliche
Wechsel des laufenden Pods ist eine eigene Aktion (`Op::Switch`) mit Rückfrage.

**Vor einem Commit:** `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`
und `cargo test --locked` ausführen.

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
