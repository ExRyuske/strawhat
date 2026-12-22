# strawhat

Universal lightweight Rust Wayland desktop UX daemon and CLI for Wayland compositors supporting standard protocols.

[Русский](README.ru.md)

## Install

From GitHub Releases (one command):

```bash
curl -fsSL https://raw.githubusercontent.com/ExRyuske/strawhat/main/install.sh | bash
```

[install.sh](install.sh) automatically:
1. Installs the binary to `~/.local/bin/strawhat` (reuses a fresh local build or adjacent binary, otherwise downloads `strawhat-linux-<arch>.tar.gz` with SHA-256 verification; pass `--from-source` to force `cargo build --release`).
2. Downloads multilingual **PP-OCRv5** neural OCR models (`eslav`, `latin`, `cjk`) to `~/.local/share/strawhat/ocr/`.
3. On **Hyprland** in `floating` mode, compiles the patched **hyprbars** plugin to `~/.local/lib/strawhat/hyprbars.so` (vector Cairo window icons, exact `%WIN%` targeting, and `DragController` live Aero Snap preview hooks) and disables `suppress-maximize-events` in `windowrules.lua` (with backup).
4. Runs `strawhat setup --apply`, reloads the compositor, and restarts the daemon.

Options: `--mode floating|tiling`, `--compositor NAME`, `--ocr-all` (adds `korean`), `--no-ocr-models`, `--no-hyprbars`, `--from-source`, `--uninstall`. Override the GitHub repo via `STRAWHAT_REPO` (default: `ExRyuske/strawhat`).

Uninstall (restores config backups):

```bash
curl -fsSL https://raw.githubusercontent.com/ExRyuske/strawhat/main/install.sh | bash -s -- --uninstall
```

## Architecture

- **Minimal runtime dependencies**: static musl release binaries have no dependency on GTK, Qt, `libwayland-client`, `libxkbcommon`, GPU drivers, or `libonnxruntime`.
- **Consistent UI everywhere**: vector interface rendered with `tiny-skia` + `fontdue` and bundled `DejaVuSans` / `DejaVuSans-Bold` fonts (Latin + Cyrillic), automatically following system theme and accent colors (`GTK4`/`GTK3` CSS including Noctalia/Matugen/Pywal `@import`s, KDE `kdeglobals`, and GNOME `gsettings`; disable with `"follow_system_theme": false`).
- **Zero idle overhead**: when overlays are closed and the dock is auto-hidden, the event loop sleeps indefinitely in `poll()`. Neural OCR runs in a short-lived `strawhat ocr-worker` subprocess so models never stay resident in daemon RAM.
- **Standard Wayland protocols**: `zwlr_layer_shell_v1`, `ext_image_copy_capture_v1` (fallback: `zwlr_screencopy_manager_v1`), `ext_foreign_toplevel_list_v1` / `zwlr_foreign_toplevel_manager_v1`, `ext_data_control_v1` (fallback: `zwlr_data_control_v1` and `wl-copy`), `ext_workspace_manager_v1`, `wp_cursor_shape_v1`, `wp_fractional_scale_v1`, `wp_viewporter`.

## Features

1. **GNOME-style Overview, App Grid, Search & Dock (`SUPER`)**
   - Single-tap `SUPER`: horizontal carousel of all workspaces with live window previews, top thumbnail strip, and drag-and-drop windows across workspaces. Selecting any window closes the overlay and brings it to focus on top of other windows.
   - Double-tap `SUPER` (or click the 9-dot dock button): installed `.desktop` App Grid with SVG/PNG icons and right-click pin/unpin.
   - `SUPER + Tab` / `SUPER + Shift + Tab`: Windows-style floating visual window switcher (hold `SUPER`, tap `Tab`, release `SUPER` to raise and focus the selected window).
   - Typing anywhere in Overview or App Grid searches open windows and installed apps simultaneously (Latin & Cyrillic).
   - Shared macOS/GNOME-style bottom Dock with pinned apps, running/focus/minimized indicators, **drag-and-drop reordering** (dragging an unpinned app into the pinned zone pins it there), and right-click context menu. On the desktop it **auto-hides** (`dock_autohide: true`, `exclusive_zone = 0`), reveals smoothly when moving the pointer to the bottom edge, hides while dragging windows, and is destroyed in fullscreen so direct scanout/VRR stay unobstructed.
   - Right-click any app tile to pin/unpin or hide it into the GNOME-style **`Скрытые`** folder; `Ctrl+A` selects all search text in both Latin and Cyrillic layouts.
   - Adapts automatically to monitor integer/fractional scale (`wp_fractional_scale_v1` / optional `ui_scale` override) and renders smoothly at ultrawide resolutions like 3440×1440 via card-local clipping masks, cached backdrops/screenshot layers, reusable scratch buffers, and vsync-paced frame commits.
2. **Windows-style Floating Window Management (default `--mode floating`)**
   - New windows open floating with edge/window snapping, border resize, and click-to-focus (`follow_mouse = 2`).
   - On **Hyprland** (with `hyprbars.so`), pixel-aligned Cairo `− □ ×` buttons are embedded natively inside non-CSD windows, tinted from the system theme; CSD apps like Brave/Chromium/Electron/Firefox/GTK are skipped automatically via `appID`, `suggestsNoBorder`, and `/proc/<pid>/maps`.
   - `SUPER + LMB / RMB` moves and resizes windows natively; dragging any floating window toward an edge or corner shows a live translucent Aero Snap preview across all 8 zones.
   - `SUPER + Left / Right` (snap half), `SUPER + Up` (maximize/restore), `SUPER + Down` (restore or minimize). Switch back to tiling with `strawhat setup --mode tiling --apply`.
3. **Smooth Cursor Zoom (`SUPER + Scroll`)**
   - Uses native `cursor:zoom_factor` on Hyprland (both Lua IPC and legacy `keyword`) with `zoom_detached_camera = false` for smooth proportional panning; `SUPER + Wheel Up` zooms in, `SUPER + Wheel Down` zooms out, and `SUPER + Middle Click` resets zoom to `1.0`. Includes a proportional Wayland magnifier fallback on Sway/Niri.
4. **Draggable Icon-only Screenshot Toolbar (`SUPER + Shift + S`)**
   - Captures any screen state including Overview and fullscreen windows, saves PNG to `$XDG_PICTURES_DIR/Screenshots`, and copies `image/png` to clipboard.
   - Toolbar drags by the left 6-dot handle and provides region, OCR, pen, arrow, rectangle, highlighter, 5 colors, undo (`Ctrl+Z`), and clear actions.
5. **Multilingual Neural OCR (`SUPER + Shift + T`)**
   - Runs **PP-OCRv5** via pure-Rust `pure-onnx-ocr` (`tract-onnx`) inside `strawhat ocr-worker`, supporting Cyrillic (`eslav`), Latin (English + 32 European languages), CJK, and optionally Korean (`--ocr-all`), with automatic `tesseract` fallback.

## CLI

```text
strawhat daemon                          Start background daemon
strawhat super                           Handle SUPER tap (1x Overview, 2x App Grid)
strawhat overview                        Open multi-workspace overview + search
strawhat overview-ws <index>             Open overview focused on workspace index
strawhat apps                            Open installed applications grid
strawhat switcher [next|prev] [--hold]   Switch windows (Windows-style SUPER+Tab)
strawhat search <query>                  Open search overlay with query
strawhat close                           Close active overlay
strawhat window <action>                 maximize|restore-or-minimize|minimize-active|minimize-id <addr>|maximize-id <addr>|close-id <addr>|snap-left|snap-right|snap-zone <zone>|snap-at-cursor|center|cycle|close
strawhat drag-update <x> <y>             Update live Aero Snap preview zone
strawhat drag-end                        Finish drag and apply pending snap
strawhat zoom <in|out|reset>             Zoom toward cursor (native or fallback)
strawhat screenshot [region|ocr|full]    Capture/draw/OCR -> clipboard + folder
strawhat ocr-full                        Run multilingual OCR on full screen
strawhat ocr-install [default|all|...]   Download PP-OCRv5 neural OCR models
strawhat status                          Show daemon status & active protocols
strawhat setup [--apply] [--compositor] [--mode floating|tiling]
strawhat quit                            Stop running daemon
strawhat -V, --version                   Print version
```

Supported `--compositor` targets: `auto`, `hyprland-lua`, `hyprland-conf`, `sway`, `niri`, `kde`, `gnome`.

## Configuration

Optional `~/.config/strawhat/config.json`:

```json
{
  "double_tap_ms": 450,
  "animation_ms": 170,
  "zoom_step": 1.18,
  "zoom_max": 6.0,
  "screenshot_dir": null,
  "show_notifications": true,
  "window_mode": "floating",
  "wallpaper_path": null,
  "snap_gap": 4,
  "window_titlebar": true,
  "ocr_langs": "auto",
  "dock_enabled": true,
  "dock_autohide": true,
  "pinned_apps": [],
  "hidden_apps": [],
  "ui_scale": null,
  "follow_system_theme": true
}
```

## Development

```bash
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release
```

## License

Licensed under [GPL-3.0-or-later](LICENSE). Bundled DejaVu fonts are licensed under [LICENSE-DejaVu.txt](assets/fonts/LICENSE-DejaVu.txt).
