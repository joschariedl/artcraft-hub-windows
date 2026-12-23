# AGENTS.md – ArtCraft Hub (Windows)

This file documents the project for AI agents (and humans) working on the codebase. It describes
the architecture, data flow, key decisions, file layout and conventions so changes stay consistent.

## Project overview

ArtCraft Hub (Windows) is a native installer/updater for the 16 Craft Apps supported by
ArtCraft Hub (https://getartcraft.com/apps) on Windows 10/11 (x86_64). It downloads the official
Windows portable-zip releases from GitHub, verifies them (SHA-256 + VirusTotal + optional
GPG), installs them per-user into `%LOCALAPPDATA%\ArtCraft`, creates Start Menu shortcuts, and
provides a native GUI and CLI.

- Language: all user-facing text is **English**.
- License: MIT.
- Author: Joscha Riedl (online handle: derfleischmann).
- Repository: https://github.com/joschariedl/artcraft-hub-windows (public).

## Workspace layout

```
artcraft-hub-windows/
├── Cargo.toml                  # workspace root
├── crates/
│   ├── artcraft-core/          # shared library (no UI deps)
│   └── artcraft-hub/           # GUI (eframe/egui)
├── assets/
│   ├── artcraft-hub.svg        # hub icon
│   └── icons/                  # embedded app icons (PNG, 256x256, padding-free)
├── .github/workflows/
│   └── build.yml               # Windows + Linux CI
├── README.md
├── AGENTS.md
└── LICENSE
```

## Crates

### artcraft-core (`crates/artcraft-core`)

Shared library. No UI dependencies. Used by both GUI and CLI.

Key modules:
- `catalog.rs` – `AppDef`, `SUITE: [AppDef; 16]`, `by_id()`, `release_arch()`, `icon_paths()`.
  - 16 apps in website order (incl. AniCraft, TextureCraft, MaterialCraft). pdfcraft has stem `printcraft`.
- `config.rs` – `Config` (TOML, 0600 on Unix). Fields: github_token, virustotal_api_key, metadata_cache_minutes,
  check_interval_minutes, require_sha256sums, install_1024_icons, keep_versions, parallel_checks,
  network_retries, verify_attestations, require_attestations, verify_signed_manifest,
  require_signed_manifest, require_gpg_signature, gpg_keyring, gpg_trusted_fingerprints,
  follow_omarchy_theme, vt (VtConfig), language (default "en").
- `paths.rs` – `Paths::from_env()`. `window_file()` is `state_dir/window.json`. On Windows:
  config `%APPDATA%\artcraft-hub`, install root `%LOCALAPPDATA%\ArtCraft`, Start Menu shortcuts
  under `%APPDATA%\Microsoft\Windows\Start Menu\Programs\ArtCraft`; `dirs::state_dir()` is
  `None`, so state lives under `%LOCALAPPDATA%\artcraft-hub\state\artcraft-hub` and cache under
  `%LOCALAPPDATA%\artcraft-hub`. `ensure()`.
- `github.rs` – release discovery. `latest()`, `resolve()`, `resolve_conditional()`, `resolve_tag()`,
  `plan_from_release()`, `select_asset()` (Windows: portable zip / msi; Unix: tar.gz).
- `vt.rs` – VirusTotal client, URL-scan flow, caching.
- `download.rs` – resumable downloads with SHA-256 verification.
- `install/` – `mod.rs` routes to `unix.rs` or `windows.rs` based on target OS.
  - `windows.rs`: portable-zip extraction via PowerShell, Start Menu `.lnk` shortcuts, pruning.
- `ops.rs` – high-level ops shared by GUI and CLI.
- `state.rs` – installed versions, cached releases, history, pins, skipped.
- `theme.rs` – Theme loading (Omarchy palette on Linux; built-in fallback elsewhere).
- `lock.rs` – cross-process lock (flock on Unix; no-op on Windows).
- `trust.rs` – attestations, manifest signatures, GPG.

### artcraft-hub (`crates/artcraft-hub`)

Native GUI. eframe 0.37 + egui 0.37, glow backend, Windows + Linux.

- `main.rs` – `HubApp`. Views: Apps, Settings. Panels: top, bottom, left sidebar, central.
  - Remembers window geometry in `window.json` (state dir): `Geometry { main, main_maximized,
    log, selected_app, filter }`; `main` loaded before `NativeOptions` to restore position/size
    and `main_maximized`; geometry captured each frame from egui's `ViewportInfo` (`outer_rect`,
    `inner_rect`), persisted with a 600 ms debounce and on `on_exit`.
  - Log window: `Id::unique("artcraft-log-window")`, `default_pos`/`default_size` from
    `geometry.log`, rect written back after each `show`; header has Copy/Clear.
  - Keyboard: F5/Ctrl+R refresh, Ctrl+F search, Ctrl+U updates, Ctrl+L log, Ctrl+, settings,
    1–4 filters, Esc closes dialogs. Ctrl shortcuts inspect event modifiers (robust when the
    modifier is released in the same frame).
  - UI: pill header tabs (`nav_tab`), filter chips with counts (`filter_chip`), status badge,
    scrollable detail view, download size/published date/pre-release channel, link to the release
    page, release-notes wrapping, live theme reload (`apply_visuals`) after settings save,
    window title shows pending updates.
  - Window title includes pending updates; the Log window has Copy/Clear and a line count; the
    selected app/filter are restored on launch.
  - Responsive layout: app details put Info and Security in an equal-height two-column row when
    `available_width() >= 640` (otherwise stacked). `detail_row_height` pads the shorter card via
    `ui.set_min_height`; each card returns its natural content height (cursor delta) so the next
    frame matches both boxes. Release notes always render full width below the row.
  - Settings masonry grid (`masonry_columns`, `masonry_assign`, `masonry_grid`): equal-width
    columns clamped to 1–4 by width; `masonry_assign` greedily picks the shortest column from
    estimated heights (3-column order puts VirusTotal+GitHub together, Behaviour and Advanced in
    their own columns; 2 columns balance VirusTotal+Advanced vs GitHub+Behaviour). Cards call
    `ui.set_min_width(ui.available_width())` so every card fills its column; text edits size to
    the column width.
  - Symmetric spacing: `CARD_GAP = 12.0` is used between every pair of boxes horizontally and
    vertically. `card_columns` temporarily sets `item_spacing.x = CARD_GAP` for `ui.columns` and
    restores 8 px inner spacing inside columns; `card_gap` tops up after egui's auto 8 px vertical
    spacing so each gap totals 12 px (detail row → notes, masonry cards, sidebar rows, before the
    Save buttons). Card inner margins are symmetric: `Margin::same(14)` for detail cards and
    `Margin::same(12)` for settings cards.
  - `window.rs` – `Geometry`/`Rect` load+save+sanitize (`window.json`), `WindowState`, plus the
    Linux/Hyprland helper (`hyprland` module, cfg linux only): waits for the window (150 ms for
    window rules to settle), only restores saved rect/maximize via `hyprctl` when the window is
    already floating (never forces floating/centering/resizing in tiling or scrolling workspaces;
    no saved rect means just observe), then polls `hyprctl clients -j` every 750 ms for floating
    geometry and reports changes; `snapshot()` on exit. On Windows
    `hyprland_active()/spawn_monitor()/snapshot()` are no-ops.
  - Startup guard: `opened_at` delays geometry capture for 800 ms so transient startup sizes
    (placement, DPI scaling, maximize animation) are not saved and replayed on the next launch.
  - Windows restoration applies the saved outer position, inner size and maximized flag once via
    `ViewportBuilder` at window creation; there is no runtime resize loop.
  - Tests: 6 in the hub binary (`format_date`, `format_size`, masonry column count/packing, and the
    two `window.rs` geometry sanitize/parse tests).
- Embedded icons via `include_bytes!`.
- `--version`/`--help` handled in main().

## Security model

- Download only from `https://github.com/<repo>/releases/download/<tag>/<name>`.
- SHA-256 checked against `SHA256SUMS.txt`; `SHA256SUMS.txt` checked against GitHub asset digest.
- VirusTotal: file report → URL scan → content hash comparison. Fail-closed. No file upload.
- Optional GPG verification.
- No elevation; installs only in the user profile.

## Key decisions

- **eframe 0.37 API**: `App::ui(&mut self, ui, frame)`. Panels via `egui::Panel::{top,bottom,left}`.
- **ureq 3.5** (blocking) instead of Tokio. HTTP in background threads.
- **No Electron/webview**: native Rust.
- **Icons**: embedded WebP→PNG (256×256, padding-free) via `include_bytes!`.
- **Cross-platform install**: `install/` module routes by `target_os`.
- **Windows specifics**: portable-zip assets, PowerShell for extraction/shortcuts, no Omarchy integration.
- **Window geometry**: stored in `state_dir/window.json` (independent of `config.toml`).
  Windows restores via winit's initial position/size at creation, with an 800 ms startup capture
  guard. Wayland can't expose positions; on Hyprland the hub honors the workspace layout
  (tiling/floating/scrolling) and never forces floating or resizes a tiled window — `hyprctl`
  restores/observes only a window that is already floating.
- **UI polish** (v0.1.9): header tab pills, sidebar filter counts + empty state, status badge on
  the app detail, download size/published date/release link, whole detail pane scrolls, Log
  toolbar (Copy/Clear), theme changes apply live, window title shows update count.

## Conventions

- All user-facing text in English.
- Error messages via `thiserror` in `error.rs`, all English.
- Rust edition 2021, rust-version 1.85. Clippy clean (0 warnings).
- Tests: 44 in artcraft-core + 6 in artcraft-hub. Run `cargo test --workspace`.

## Build & CI

```bash
cargo build --workspace --release
cargo test --workspace
cargo clippy --workspace --all-targets
```

CI (`.github/workflows/build.yml`) builds on `windows-latest` and `ubuntu-latest`.

## Common pitfalls

- Windows install backend uses PowerShell (`Expand-Archive`, `WScript.Shell`); ensure PowerShell
  is available (default on Windows 10/11).
- The `image` crate features are workspace-defined; keep `webp` available for embedded icons.
- eframe Wayland/X11 features are Linux-only; do not enable them on Windows.
- No Omarchy bar plugin on Windows.
- Window geometry: if the window ever opens somewhere unreachable, delete `window.json` in the
  state dir (next to `state.json`) to fall back to the centered defaults.

## Recent changes (summary)

Version history: v0.1.0 first build · v0.1.1 GUI subsystem + icon · v0.1.2 install fixes ·
v0.1.3 LocalAppData + shortcut name · v0.1.4 GPG key handling · v0.1.5 compact settings ·
v0.1.6 AniCraft · v0.1.7 stable file associations · v0.1.8 recognize RC releases ·
v0.1.9 remembered window geometry + UI polish.

- Initial Windows port from artcraft-hub: platform guards, Windows paths, asset selection,
  PowerShell-based install backend, CI workflow.
- Embedded icons for 15 apps.
- Windows standalone `.exe` published as v0.1.0.
- Added AniCraft (2D vector animation) to the supported app suite (16 apps total).
- Releases are source-only (GitHub's auto-generated source archives); build with
  `cargo build --workspace --release`.
- v0.1.9: remembered main + Log window geometry (`window.rs`, `window.json`), filter counts,
  status badge, richer app details, equal-height Info/Security boxes with full-width release
  notes, symmetric 12 px gaps and symmetric card padding, 1–4 column masonry settings grid, Log
  Copy/Clear, live theme reload, extra shortcuts (Ctrl+L, Ctrl+,), release/date/size formatting,
  6 hub tests (50 total). Geometry capture waits 800 ms after startup; on Hyprland only already
  floating windows are restored, honoring tiling/scrolling/floating workspaces.
