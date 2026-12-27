# Profilpakete einrichten

Ein Plugin liefert Profilvorlagen. Der **Plugin-Ordner** ist die Quelle; der
**Arbeitsbereich** ist die persönliche, bearbeitbare Kopie. Du kannst zum
Beispiel das LLM-Projekt im Download-Ordner entpacken und die Profile unter
`Dokumente/Runpod/LLM` einrichten. Der Arbeitsbereich ist ein lokaler Ordner,
kein kostenpflichtiges Network Volume.

## Einrichten

1. Verbinde dein Konto und öffne **Profile → Plugin hinzufügen**.
2. Wähle unter **Gefundene Plugins** den Eintrag aus. Alternativ öffnest du
   mit **Durchsuchen…** direkt den Ordner mit `runpod-plugin.toml`.
3. Wähle einen leeren oder neuen **Arbeitsbereich**. Hast du schon eigene
   Profile, kannst du deren kompatibles Projektverzeichnis weiterverwenden.
4. Klicke **Arbeitsbereich einrichten**. Das Cockpit lädt den Profilkatalog.
   Beim Einrichten wird kein Pod gestartet.

Unter **Installierte Plugins** wechselst du zwischen registrierten Paketen.
Die Zuordnung wird pro Konto und Plugin-ID in `plugins.json` im lokalen
Konfigurationsverzeichnis gespeichert. Eine erneute Einrichtung derselben ID
ersetzt die Zuordnung. **Deregistrieren** löscht keine Dateien, Pods oder
Volumes. Für einen unveränderten Original-Checkout wähle beim Einrichten
einen separaten leeren Arbeitsbereich.

## Wo sucht das Cockpit?

- `plugins/` neben der Anwendung und im aktuellen Arbeitsverzeichnis
- `runpod-cockpit/plugins/` im lokalen Datenverzeichnis des Betriebssystems
- `../runpod-llm` und `../runpod-comfyui` bei benachbarten Checkouts

Das Cockpit prüft dort die Ordner selbst und ihre direkten Unterordner.
Es führt beim Suchen keine Programme aus. Eigene Ablageorte wählst du im
Dialog; die gespeicherte Zuordnung enthält Quelle und Arbeitsbereich.

## Ein eigenes Paket erstellen

Kopiere als Ausgangspunkt ein funktionierendes Profil inklusive der zugehörigen
Modelllisten und Workflows aus dem LLM- oder ComfyUI-Projekt. Beispiel:

```text
plugins/mein-studio/
├── runpod-plugin.toml
└── conf/
    └── studio/
        ├── config.env
        ├── models.txt
        └── workflows/
```

```toml
protocol = 1
id = "studio.comfy"
name = "Mein Studio"
family = "comfyui"
capabilities = ["profiles.list", "status", "start", "stop"]
```

Verwende eine eigene stabile ID und `family = "llm"` oder `"comfyui"`.
Bei `runpod.llm` und `runpod.comfyui` ergibt sich die Familie aus der ID.
Die Profile verwenden das Format der jeweiligen Familie. Die ausführende
Logik kommt aus dem eingebauten Rust-Controller. Ein `executable`-Eintrag
startet keine fremde Binärdatei. Zugangsdaten gehören nicht ins Paket.

Für die CLI ist der persönliche Arbeitsbereich der Wert von `--root`:

```sh
runpod-comfyui --root "Dokumente/Runpod/ComfyUI" profiles list
```
