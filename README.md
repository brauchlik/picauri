<div align="center">
  <img src="src-tauri/icons/128x128@2x.png" alt="Picauri Logo" width="96" />
  <h1>Picauri</h1>
  <p><strong>A simple, fast local photo browser built with Rust + Tauri.</strong><br>
  In the spirit of Picasa 3 — with no cloud, no face recognition, and no bloated editing tools.</p>

  <p>
    <a href="https://github.com/brauchlik/picauri/releases/latest/download/picauri.exe"><strong>⬇ Download picauri.exe</strong></a> ·
    <a href="https://github.com/brauchlik/picauri/releases">All releases</a><br>
    <sub>Windows 10/11, portable — just run it.</sub>
  </p>
</div>

<!-- Screenshot placeholder: ![Picauri Screenshot](assets/screenshot-main.png) -->

## Features

* **Folders & Collections:** Read-only access to your photo folders, indexed in SQLite (`library.db`), with favorites, albums, timeline and sub-folders.
* **Gallery & View bar:** Per-collection view options (filters, slideshow, sorting, thumbnail size).
* **`[+]` Add content:** Scan a folder, import photos (duplicates are skipped) or **import a Picasa 3 database**.
* **Lightbox & Edit:** Keyboard navigation (`←` `→` `Space` `Esc`) and simple white-balance correction (the original is backed up to `.picasaoriginals`).

> **Architecture note:** See [`docs/UI-LAYOUT.md`](docs/UI-LAYOUT.md) for the UI regions and view options.

## Installation (Windows)

1. Download `picauri.exe` from the [Releases](https://github.com/brauchlik/picauri/releases) page.
2. Run it directly — no installer needed.

*(If Windows SmartScreen warns about the unsigned exe: click "More info", then "Run anyway".)*

## Data & Storage

The local database and thumbnail cache live by default in:
```text
%LOCALAPPDATA%\ch.picauri
```

## Build from Source

Requires [Rust](https://rust-lang.org) and the [Tauri prerequisites](https://tauri.app/start/prerequisites/):

```bash
git clone https://github.com/brauchlik/picauri.git
cd picauri/src-tauri
cargo run --release --offline
```

## License

MIT License.
