# Versionen und Releases

Das Cockpit folgt [SemVer 2.0.0](https://semver.org/lang/de/). Die Versionsnummer in `Cargo.toml` ist maßgeblich. Cargo übernimmt sie beim Kompilieren über `CARGO_PKG_VERSION` in die Oberfläche und `runpod-cockpit --version`. Git-Tags tragen zusätzlich ein `v`.

Die Kompatibilitätszusage betrifft die dokumentierten Startoptionen, die öffentliche Rust-Schnittstelle und die Lesbarkeit gespeicherter Einstellungen. Das SDK und die Profil-CLIs werden unabhängig versioniert. Ein SDK-Update ändert die Cockpit-Version nach seiner Wirkung auf Cockpit-Nutzer.

| Änderung | Während 0.x | Ab 1.0.0 |
|---|---|---|
| Kompatible Fehlerkorrektur | 0.1.0 → 0.1.1 | 1.0.0 → 1.0.1 |
| Kompatible Funktion | 0.1.0 → 0.2.0 | 1.0.0 → 1.1.0 |
| Inkompatible Änderung | nächste Minor-Version mit Migrationshinweis | nächste Major-Version |

## Veröffentlichung

1. Version in `Cargo.toml` setzen, `cargo check` ausführen und `Cargo.lock` mit einchecken. Änderungen und Datum in [CHANGELOG.md](../CHANGELOG.md) ergänzen.
2. `cargo fmt --check`, `cargo test --locked` und `cargo clippy --locked --all-targets -- -D warnings` ausführen. Nach UI-Änderungen die Bilder mit `cargo test --locked render_readme -- --ignored` erneuern und prüfen.
3. Aus einem sauberen `main` mit `cargo build --release --locked` bauen. `--version` mit dem geplanten Tag vergleichen und `--demo` prüfen. Unter Linux erstellt `sh tools/package-linux.sh` das native Archiv und `SHA256SUMS` in `target/dist/vX.Y.Z/`.
4. Den geprüften Commit mit `git tag -a vX.Y.Z -m 'Runpod Cockpit vX.Y.Z'` markieren und den Tag pushen. Im GitHub Release die geprüften Plattformarchive und `SHA256SUMS` anhängen. Vorabversionen wie `v0.2.0-rc.1` als Pre-Release markieren.
5. Veröffentlichte Tags und Binaries nicht überschreiben. Korrekturen erhalten eine neue Version.
