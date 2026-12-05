<div align="center">
  <img src="src-tauri/icons/128x128@2x.png" alt="Picauri Logo" width="96" />
  <h1>Picauri</h1>
  <p><strong>A simple, fast local photo browser built with Rust + Tauri.</strong><br>
  In the spirit of Picasa 3 — with no cloud, no face recognition, and no bloated editing tools.</p>

  <p>
    <a href="https://github.com/brauchlik/picauri/releases/download/v0.3.0/picauri.exe"><strong>⬇ Download picauri.exe</strong></a> ·
    <a href="https://github.com/brauchlik/picauri/releases">All releases</a><br>
    <sub>Windows 10/11, portable — just run it.</sub>
  </p>
</div>

<!-- Screenshot-Platzhalter: ![Picauri Screenshot](assets/screenshot-main.png) -->

## Features

* **Folders & Collections:** Lokaler Read-Only-Zugriff auf Bildordner, SQLite-Indexierung (`library.db`) samt Favoriten, Alben, Timeline und Unterordnern.
* **Gallery & View bar:** Flexible Ansichten sowie anpassbare Optionen (Filter, Diashow, Sortierung, Miniaturgrößen).
* **`[+]` Add content:** Ordner scannen, Fotos importieren (Duplikate werden übersprungen) oder eine **Picasa-3-Datenbank importieren**.
* **Lightbox & Edit:** Tastaturnavigation (`←` `→` `Space` `Esc`) und einfache Weißabgleich-Korrektur (Original wird als `.picaaoriginals` gesichert).

> **Architecture note:** Siehe [`docs/UI-LAYOUT.md`](docs/UI-LAYOUT.md) für Details.

## Installation (Windows)

1. Lade die `picauri.exe` von den [Releases](https://github.com) herunter.
2. Starte die Datei direkt (keine klassische Installation nötig).

*(Hinweis bei SmartScreen-Warnung: Auf „Weitere Informationen“ und dann „Trotzdem ausführen“ klicken).*

## Data & Storage

Lokale Datenbank & Thumbnail-Cache liegen standardmäßig unter:
```text
%LOCALAPPDATA%\gaston.picauri
```

## Build from Source

Vorausgesetzt werden [Rust](https://rust-lang.org) und die [Tauri-Prerequisites](https://tauri.app):

```bash
git clone https://github.com
cd picauri/src-tauri
cargo run --release --offline
```

## License

MIT License.
