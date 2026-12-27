# Runpod Cockpit

## Native Rust-UI – Konten und Demo

Mit aktuellem stabilem Rust `cargo run --locked`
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
| Strg+L | Profile |
| Strg+R | Aktuelle Ansicht aktualisieren |

Im Demomodus stehen Strg+P, Strg+N und Strg+R zur Verfügung. Offene
Dialoge haben Vorrang vor Tastenkürzeln.

- **Live-Profile:** Der Tab **Profile** (Strg+L, unter macOS Cmd+L) liest
  lokale Projektkonfigurationen schreibgeschützt über den gemeinsamen
  integrierten Rust-Leser; dabei werden keine Projekt-Shell-Skripte
  ausgeführt. Nach Eingabe des Pfads im Feld **Projektverzeichnis** (z. B.
  `../runpod-llm` oder `../runpod-comfyui`) lädt **Profile neu laden** die
  Profile. Verzeichnis und gewählte Gruppe bzw. das gewählte Profil werden
  pro Konto und Gruppe gemerkt. Der Hinweis **Lokale Konfiguration ·
  Ressourcennamen bestätigen keine Zuordnung** kennzeichnet lokale
  Konfigurationsdaten: Gleichnamige Pods oder Volumes sind daraus allein
  keine bestätigte Zuordnung. Schlägt das Lesen fehl, erscheint
  **Projektverzeichnis kann nicht gelesen werden**. In dieser Ansicht werden
  nur lokale Metadaten gelesen; schreibende Live-Aktionen sind noch nicht
  umgesetzt (siehe [ROADMAP.md](ROADMAP.md)).
- **GPU-Verfügbarkeit:** nach Modell und Standort suchen, z. B. `4090 EU`.
  Secure/Community und Anzahl bestimmen die angefragte Konfiguration. VRAM
  gilt pro GPU, der Listenpreis pro Stunde für alle gewählten GPUs zusammen.
  Spaltenüberschriften sortieren die Tabelle. Der Bestand wird beim Öffnen,
  auf Klick oder optional alle 60 Sekunden neu abgefragt. Ohne Standortangabe
  liefert Runpod nur eine allgemeine Verfügbarkeit, keine Reservierung.
- **Pods:** Über eine GPU-Zeile einen Pod mit Image oder Template-ID erstellen.
  Nach **Pod jetzt erstellen** zeigt der Dialog die laufende Anfrage. Bei einer
  Ablehnung bleiben Vorlage und Eingaben erhalten, die Fehlermeldung steht
  direkt im Dialog. Bei Erfolg erscheint der neue Pod sofort in der Pod-Liste.
  Ist das Ergebnis unklar, prüfe vor einem erneuten Versuch die Pod-Liste.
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
- **Containerstatus:** In der Pod-Liste prüft das Cockpit die Containerlaufzeit
  getrennt vom Runpod-Status `RUNNING`. Bis zum Start zeigt es Download,
  Entpacken und die Anzahl fertiger Image-Layer an. Der Balken zählt die von
  Runpod gemeldeten Layer, nicht übertragene Bytes. Der letzte Hostfehler
  bleibt auf der Pod-Karte sichtbar, auch wenn weitere Meldungen eintreffen.
  Bei einer CUDA-Inkompatibilität werden benötigte und verfügbare Version
  gegenübergestellt. SSH und HTTPS werden erst bei positiver Containerlaufzeit
  freigeschaltet. Der Dienst im Container kann danach noch Anlaufzeit benötigen.
- **Automatische Migration** ist pro Start optional. Nur bei einer expliziten
  GPU-Kapazitätsablehnung sucht das Cockpit eine neue Maschine mit identischem
  GPU-Modell, GPU-Anzahl, Cloud und Datacenter-ID. Bei fehlendem Bestand greift
  das gewählte Retry-Intervall. Liegt der Listenpreis über dem bisherigen
  Compute-Preis, wird die Migration abgebrochen. Der Vergleich ist keine
  verbindliche Preisgarantie des Anbieters. Ein Ersatz-Pod erhält eine neue ID,
  die Containerkonfiguration und dieselben Network- bzw. Global Volumes an
  denselben Pfaden; eine lokale Volume-Disk ist dafür nicht zulässig. Der alte
  Pod bleibt gestoppt, mögliche Speicherkosten laufen weiter. Die Funktion
  steht für gestoppte, entsperrte GPU-Pods mit bekanntem Speicherprofil ohne
  lokale Volume-Disk und ohne externe Volumes zur Verfügung; Network- und
  Global Volumes dürfen nicht von einem anderen aktiven Pod genutzt werden.
  Sie wechselt weder das Rechenzentrum noch den GPU-Typ und löscht weder Pods
  noch Volumes.
- **Migration / GPU wählen:** Im Startdialog öffnet **Migrieren / GPU wählen**
  die Zielauswahl. Das Cockpit übernimmt die Containerkonfiguration und wählt
  das Verfahren anhand des tatsächlichen Speichers. Der Quell-Pod und seine
  Volumes bleiben immer erhalten. Die explizite Zielauswahl zeigt alle
  verfügbaren Rechenzentren desselben GPU-Modells, derselben GPU-Anzahl und
  Cloud. Meldet Runpod Bestand ohne Rechenzentrum (typisch für Community),
  erscheint das Angebot als „Nicht angegeben“ und wird ohne
  `dataCenterIds` angefragt; der Anbieter ordnet es dann zu. Fehlt bei einem
  gestoppten Pod die Datacenter-ID, ist die explizite Zielauswahl ohne Network
  Volume weiterhin möglich; die automatische Migration verlangt dagegen eine
  bekannte Quellregion, um denselben Standort zu treffen.
  - **Kein persistenter Speicher oder unbekanntes Speicherprofil:** Es wird nur
    die Konfiguration übernommen; ein neuer Pod startet ohne Daten. Bei
    unbekanntem Speicherprofil weist das Cockpit darauf hin, dass keine Dateien
    kopiert werden.
  - **Network Volume:** Am gleichen Standort wird das vorhandene Volume ohne
    Datenkopie wiederverwendet. Für ein anderes Rechenzentrum wird ein neues
    Network Volume angelegt und über die Runpod S3-API (separater S3-Key im
    Vault) Datei für Datei kopiert. Ein Standortwechsel erfordert ein
    S3-fähiges Quell- und Ziel-Rechenzentrum sowie Schreibzugriff.
  - **Global Volume:** Ein vorhandenes Global Volume wird direkt wiederverwendet
    und nicht kopiert. Es muss exklusiv für den Quell-Pod sein; mehrere Global
    Volumes oder eine Kombination mit lokaler Volume-Disk werden nicht
    unterstützt.
  - **Lokale Volume-Disk:** Standardmäßig wird nur die Konfiguration übernommen;
    der neue Pod erhält eine leere lokale Volume-Disk. Optional lässt sich die
    **experimentelle Kopie per CPU-only + rsync** aktivieren (siehe unten).
- **Experimentelle lokale Volume-Disk-Kopie:** Bei dieser Variante legt das
  Cockpit den neuen Pod zunächst nur mit einem Wartecontainer und SSH-Zugang
  an, startet den Quell-Pod über die GraphQL-Mutation `podResumeZeroGpu` im
  CPU-only-Modus (die Quellanwendung läuft dabei auf CPU) und kopiert die
  lokale Volume-Disk direkt per SSH/rsync. `rsync -aHx --numeric-ids` erhält
  Dateirechte, Besitzer, symbolische Links und Hardlinks innerhalb des Mounts;
  anschließend prüft ein zweiter rsync-Lauf die Dateiinhalte per Prüfsumme.
  Ein Vergleich der Quellmetadaten vor und nach der Kopie erkennt zusätzlich
  währenddessen gelöschte und geänderte Dateien. Danach wird der Quell-Pod
  gestoppt und der Ziel-Pod mit der ursprünglichen Konfiguration gestartet.
  Voraussetzungen sind Root- und Terminal-Berechtigungen, `rsync`, SSH-Werkzeuge
  (`ssh`, `ssh-keygen`, `sshd` mit PAM), `/usr/bin/rrsync` im Ziel-Image,
  Bash und die GNU-Werkzeuge `find`, `sort`, `sha256sum` und `timeout`, ein direkter
  IPv4-SSH-Endpunkt des Ziel-Pods und ein leerer Mount-Pfad ohne Sonderzeichen.
  Der CPU-Start ist bei `terminateOnExit` gesperrt. Schreibzugriffe auf die
  Quelldaten sollten vorher gestoppt werden. Während
  der Migration können beide Pods Kosten verursachen. Nach Fehlern müssen beide
  Pods geprüft werden, da Ressourcen weiter abgerechnet werden können. Der
  Quell-Pod bleibt gestoppt erhalten; es wird nichts automatisch gelöscht.
- **S3-Grenzen:** Die S3-Übertragung ist nur für Network Volumes und nur
  zwischen unterstützten Rechenzentren verfügbar. Dateien werden einzeln
  gestreamt, per Größe und ETag bzw. zusätzlichem SHA-256 geprüft und der
  Fortschritt erscheint am Pod. Vorhandene Ziele mit gleicher Größe und gleichem
  ETag werden übersprungen; abweichende vorhandene Ziele führen zum Abbruch
  statt zum Überschreiben. Auch kleine Dateien werden fortlaufend mitgezählt.
  Der Abbruch wird beim Auflisten, Kopieren und Prüfen berücksichtigt. Nach der
  Kopie wird die Quellliste erneut verglichen, um Änderungen zu erkennen; ein
  eingefrorener Snapshot ist das nicht, daher können gleichzeitige
  Schreibzugriffe die Kopie verfälschen oder abbrechen. Eine S3-Objektkopie
  übernimmt außerdem keine Linux-Dateirechte, Eigentümer, symbolischen Links
  oder sonstigen Dateisystemattribute. Bei Fehlern oder Abbruch bleiben neu
  angelegte Volumes zur Prüfung erhalten; keine alten Pods oder Volumes werden
  automatisch gelöscht.
- **SSH:** Die Schaltfläche öffnet das Systemterminal mit OpenSSH über
  `ssh.runpod.io`. Alternativ den Befehl kopieren. Der Pod muss SSH mit einem
  registrierten öffentlichen Schlüssel unterstützen. Die Anmeldung verwendet
  einen lokalen SSH-Schlüssel, nicht den Runpod-API-Key. Der angezeigte
  Rückgabecode stammt vom SSH-Client; auch bei Code 0 kann der Proxy melden,
  dass der Container nicht läuft. Nach Verbindungsende schließt **Enter**
  oder **Strg+C** die Konsole. Unter **Pods →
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

### Gemeinsame Rust-Pakete und native CLIs

Der UI-unabhängige Core und die Plugin-Schnittstelle werden als versionierte
Rust-Pakete aus dem privaten Repository
[`reglev/runpod-rs`](https://github.com/reglev/runpod-rs) eingebunden. Das
Cockpit pinnt dort einen Commit; zum Bauen wird Zugriff über den lokalen
Git-SSH-Schlüssel benötigt. Der Core wird direkt einkompiliert, eine separate
Installation ist nicht nötig. `.cargo/config.toml` aktiviert dafür den
System-Git-Client.

Die eigenständigen Programme liegen in ihren Projekt-Repositorys:

```bash
# LLM-Profil-CLI
git clone git@github.com:reglev/runpod-llm.git
cd runpod-llm
git switch feature/rust-cli
cargo run --release -- --root . --json profiles list

# ComfyUI-Profil-CLI
git clone git@github.com:reglev/runpod-comfyui.git
cd runpod-comfyui
cargo run --release -- --json profiles list

# Ergänzende Runpod-CLI
git clone git@github.com:reglev/runpod-rs.git
cd runpod-rs
cargo run --release -p rp -- accounts list
```

Die Profil-CLIs sind derzeit auf lesende Befehle beschränkt (`describe`,
`doctor`, `profiles list`, `status`). Sie lesen die Konfiguration als Daten und
führen keine Projekt-Skripte aus. `--account ID --pod-id POD` prüft zusätzlich
einen ausdrücklich gewählten Pod; der Containerstatus belegt noch nicht, dass
ein Modell oder ComfyUI bereit ist. Die LLM-ID `@root` steht für die
Konfiguration direkt im Projektverzeichnis.

Für ein neues Konto den Schlüssel per Pipe an
`rp accounts add --name Arbeit --key-stdin` übergeben. Der Befehl prüft die
Identität bei Runpod, speichert den Schlüssel im Betriebssystem-Schlüsselbund
und lehnt bereits registrierte Konten ab. Eine GUI ist dafür nicht erforderlich.
`rp accounts list` zeigt die lokalen Konten; deren ID wird für
`rp pods list --account ID` und `rp volumes list --account ID` verwendet.
Weitere Etappen stehen in [ROADMAP.md](ROADMAP.md).

### Wo ändere ich was?

Für die Oberfläche zuerst `App::view` in [src/view.rs](src/view.rs) öffnen.
Die Reihenfolge im Code entspricht dem Fenster von oben nach unten.

| Aufgabe | Einstieg |
| --- | --- |
| Fenstergröße, Startwerte und Nachrichten (`Msg`) | [main.rs](src/main.rs) |
| Kontoeinrichtung und Live-Übersicht | [view/accounts.rs](src/view/accounts.rs), [view/live.rs](src/view/live.rs) |
| GPU-Suche, Live-Formulare und SSH | [live.rs](src/live.rs), [live/](src/live/), [view/live/](src/view/live/) |
| Katalogabfragen und REST-Änderungen | `runpod-rs`: `crates/core/src/runpod/catalog.rs`, `crates/core/src/runpod/operations.rs` |
| Sitzungen und Kontowechsel | [accounts.rs](src/accounts.rs) |
| UI-unabhängige Dienste für Vault, REST v2 und S3 | `runpod-rs`: `crates/core/src/{vault,runpod,s3}.rs` |
| Gemeinsame Profil-Metadaten und lokaler Leser | `runpod-rs`: `crates/plugin-api/src/lib.rs` |
| Native Profil-CLIs | `runpod-rs`: `crates/profile-cli/src/lib.rs`; Binaries in `runpod-llm` und `runpod-comfyui` |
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

Die früheren Module `src/runpod*`, `src/s3.rs` und `src/vault.rs` liegen jetzt
im externen Repository `reglev/runpod-rs` unter `crates/core/src/`.

**Beispiel: Doppelklick auf einen Pod.** `resource_rows` sendet
`Msg::ShowProfile(index)`. `update` schließt die Liste und wählt das Profil aus.
`view` zeigt daraufhin die neue Gruppe, das Profil und den Status an.
Der Button „Zum aktiven Profil“ sendet dieselbe Nachricht. Der tatsächliche
Wechsel des laufenden Pods ist eine eigene Aktion (`Op::Switch`) mit Rückfrage.

**Vor einem Commit:** `cargo fmt --check`,
`cargo clippy --locked --all-targets -- -D warnings`
und `cargo test --locked` ausführen.

## Archivierte Python-Version (`python-final`, `archive/python-final`)

Die frühere Python-Oberfläche bleibt im Tag `python-final` und im Branch
`archive/python-final` erhalten. Sie ist nicht mehr Bestandteil von `main`.
Zum Ausprobieren den Archiv-Branch auschecken:

```bash
git switch archive/python-final
```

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
| `ComfyUI Profile` | `../runpod-comfyui` | `conf/*/config.env` |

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
