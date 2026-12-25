# strawhat

Universal lightweight pure-Rust Wayland desktop shell daemon and CLI — evolving from a multi-compositor UX layer into the core shell of a custom Linux desktop environment.

[Русский](README.ru.md)

## Install

From GitHub Releases (one command):

```bash
curl -fsSL https://raw.githubusercontent.com/ExRyuske/strawhat/main/install.sh | bash
```

[install.sh](install.sh) automatically:
1. Installs the binary to `~/.local/bin/strawhat` (reuses a fresh local build or adjacent binary, otherwise downloads `strawhat-linux-<arch>.tar.gz` with SHA-256 verification; pass `--from-source` to force `cargo build --release`).
2. Downloads multilingual **PP-OCRv5** neural OCR models (`eslav`, `latin`, `cjk`) to `~/.local/share/strawhat/ocr/`.
3. On **Hyprland** in `floating` mode, compiles the patched **hyprbars** plugin to `~/.local/lib/strawhat/hyprbars.so` (vector Cairo `− □ ×` buttons, exact `%WIN%` targeting, `DragController` live Aero Snap preview, fullscreen drag/resize protection, stuck-click release fix, floating-over-fullscreen bar input fix for Citrix/wfica, smart cursor-relative placement for undocked/child floating panels like OBS, and focus refresh on fullscreen/floating transitions) and disables `suppress-maximize-events` in `windowrules.lua` (with backup).
4. Runs `strawhat setup --apply`, reloads the compositor, and restarts the daemon.

Options: `--mode floating|tiling`, `--compositor NAME`, `--ocr-all` (adds `korean`), `--no-ocr-models`, `--no-hyprbars`, `--from-source`, `--uninstall`. Override the GitHub repo via `STRAWHAT_REPO` (default: `ExRyuske/strawhat`).

Uninstall (restores config backups):

```bash
curl -fsSL https://raw.githubusercontent.com/ExRyuske/strawhat/main/install.sh | bash -s -- --uninstall
```

## Architecture

- **Minimal runtime dependencies**: pure-Rust core without GTK, Qt, `libwayland-client`, `libxkbcommon`, GPU drivers, or `libonnxruntime`.
- **Consistent UI everywhere**: vector interface rendered with `tiny-skia` + `fontdue` and bundled `DejaVuSans` / `DejaVuSans-Bold` fonts (Latin + Cyrillic, **EN / RU / Auto** i18n), automatically following system theme and accent colors (`GTK4`/`GTK3` CSS including Noctalia/Matugen/Pywal `@import`s, KDE `kdeglobals`, and GNOME `gsettings`).
- **Zero idle overhead**: when overlays and the AI HUD are closed and the dock is auto-hidden, overlay surfaces are destroyed and the event loop sleeps indefinitely in `poll()` (reactive `eventfd` wakeup for AI/voice). Heavy models (`PP-OCRv5`, `GigaAM v4`) and video wallpapers run in isolated worker processes so daemon RAM stays lean.
- **Standard Wayland protocols**: `zwlr_layer_shell_v1`, `ext_image_copy_capture_v1` (fallback: `zwlr_screencopy_manager_v1`), `ext_foreign_toplevel_list_v1` / `zwlr_foreign_toplevel_manager_v1`, `ext_data_control_v1` (fallback: `zwlr_data_control_v1` and `wl-copy`), `ext_workspace_manager_v1`, `wp_cursor_shape_v1`, `wp_fractional_scale_v1`, `wp_viewporter`, `zwlr_virtual_pointer_manager_v1`, `zwp_virtual_keyboard_manager_v1`.

## Features

1. **GNOME-style Overview, App Grid, Search & Dock (`SUPER`)**
   - `SUPER` tap cycle: **1st tap** -> multi-workspace Overview with live window previews & drag-and-drop across workspaces; **2nd tap** -> full installed `.desktop` App Grid with 2D arrow navigation (`←/→/↑/↓/PageUp/PageDown/Home/End`); **3rd tap** -> back to desktop.
   - Clicking the 9-dot dock button opens App Grid directly, and clicking it again returns straight to desktop.
   - Right-click any app tile to pin/unpin or hide it into the **`Скрытые` / Hidden** folder; clicking empty space closes only the open folder first.
   - Typing anywhere in Overview or App Grid searches open windows and installed apps simultaneously (Latin & Cyrillic, `Ctrl+A` layout-independent).
   - Shared bottom Dock with drag-and-drop reordering, auto-hide (`exclusive_zone = 0`), hide on window drag, and destruction in fullscreen for unobstructed VRR / direct scanout.
2. **Window Switchers (`ALT + Tab` & `SUPER + ~`)**
   - `ALT + Tab` / `ALT + Shift + Tab`: Windows-style visual switcher with tight spacing and per-card close button (`×`).
   - `SUPER + ~` / `SUPER + Shift + ~` (bound via physical `code:49`, works on both EN `~` and RU `Ё`): cycles windows belonging only to the currently active application, showing count badge (`App (1/3)`).
3. **Stable Floating & Windowed Management (`--mode floating`)**
   - New non-empty-class windows open floating (`match: class = "^.+$"`), preserving `fix-xwayland-drags`.
   - Windowed/tiling mode cleanly restores `follow_mouse = 1`, `float_switch_override_focus = 1`, and `mouse_refocus = true` so switching modes never breaks window clicks.
   - Protocol-native CSD/SSD detection: **`− □ ×` buttons are shown via `xdg-decoration-unstable-v1` (Wayland) and `_MOTIF_WM_HINTS` (XWayland)** with no hardcoded app list (optional manual overrides in `csd_skip_classes`).
   - Fullscreen drag/resize protection (`SUPER + LMB/RMB` ignored on fullscreen windows) and automatic fullscreen clearing when minimizing so apps like Citrix/wfica and OpenCode stay responsive.
   - Smart cursor-relative placement for child/undocked floating panels (e.g., OBS detached docks) instead of snapping far away to screen center.
   - `SUPER + Left / Right / Up / Down` Aero Snap, maximize/restore, minimize; live Aero Snap preview on drag.
4. **Wallpaper Engine Compatibility Bridge (`linux-wallpaperengine`)**
   - All Wallpaper Engine rendering (`Scene`, `Video`, `Web`, `Image`) runs exclusively via **`linux-wallpaperengine`** (install with `strawhat wallpaper install-engine`), passing `--assets-dir`, `--fps`, `--volume`/`--silent`, `--scaling`, `--no-fullscreen-pause`, `--set-property`, and per-monitor `--screen-root`.
   - **Steam Wallpaper Engine `config.json` bridge**: detects Steam libraries, parses `config.json` with Proton path translation (`Z:\`, `C:\`), reads `project.json` metadata, launches the official Steam Wallpaper Engine UI (`strawhat wallpaper ui`), and optionally live-syncs changes (`sync_steam_ui`).
5. **SkyDive-Style AI Assistant (Computer Use, Screen Drawing & GigaAM v4 Voice)**
   - **Zero-lag click-through overlay** (`strawhat-ai-overlay`, empty `wl_region`, `KeyboardInteractivity::None`) destroyed completely when idle.
   - **Screen vision & virtual input**: captures the desktop as scaled JPEG, drives a dedicated Wayland virtual pointer/keyboard (`zwlr_virtual_pointer_v1` + `zwp_virtual_keyboard_v1`, with Unicode/Cyrillic clipboard paste support) and **restores your real cursor position** after actions (`restore_cursor: true`).
   - **On-screen annotations & HUD text**: draws highlight boxes, underlines, arrows, circles, freehand strokes, floating text notes, a distinct AI cursor with click ripple, and a glass response HUD card (no TTS required).
   - **Voice & wake word**: isolated **GigaAM v4** (`v4_ctc.int8.onnx` via `onnx-asr[cpu]`) worker with adaptive RMS VAD and fuzzy Russian/English wake word matching (`strawhat`, `страухат`, `ассистент`, `эй ассистент`), or `whisper-api`.
   - **Multi-provider backend**: `openai`, `openai-compat` (OpenRouter/DeepSeek/vLLM/LiteLLM), `anthropic`, `gemini`, `ollama`, plus subscription CLIs (`codex-cli`, `claude-cli`, `gemini-cli`, `custom-cli`).
6. **Settings UI (4 Tabs) & i18n (`Auto | EN | RU`)**
   - `strawhat settings [general|shortcuts|wallpapers|ai]` opens the clipped 4-tab overlay: **General** (language + live toggles), **Shortcuts** (interactive key rebinding), **Wallpapers** (Steam Wallpaper Engine compatibility status, auto-sync, launch UI via `linux-wallpaperengine`), and **AI Assistant** (provider dropdown, editable `Model`, `Base URL`, masked `API Key` with show/hide & `Ctrl+V` paste, custom CLI, wake words, toggles, GigaAM v4 installer).
7. **Smooth Cursor Zoom (`SUPER + Scroll`)**
   - Instant Lua-native zoom on Hyprland with `zoom_detached_camera = true`; `SUPER + Middle Click` resets to `1.0`.
8. **Screenshot & Multilingual Neural OCR (`SUPER + Shift + S` / `SUPER + Shift + T`)**
   - Draggable icon-only annotation toolbar (`Select`, `OCR`, `Pen`, `Arrow`, `Rect`, `Highlighter`, 5 colors, undo, clear) saving PNG to `$XDG_PICTURES_DIR/Screenshots` and clipboard.
   - Pure-Rust **PP-OCRv5** neural OCR (`eslav`, `latin`, `cjk`, optional `korean`) in a short-lived `strawhat ocr-worker` subprocess.

## CLI

```text
strawhat daemon                                      Start background daemon (0% idle CPU)
strawhat super                                       SUPER tap cycle (Overview -> App Grid -> close)
strawhat overview / overview-ws <index> / apps       Open workspace overview or app grid
strawhat settings                                    Open 4-tab Settings overlay
strawhat switcher [next|prev] [--hold] [--same-app]  Switch windows (Alt+Tab or SUPER+~)
strawhat app-switcher [next|prev] [--hold]           Switch windows of the active app
strawhat search <query> / close                      Search or close active overlay
strawhat window <action>                             maximize|restore-or-minimize|minimize-active|minimize-id|maximize-id|close-id|snap-left|snap-right|snap-zone|snap-at-cursor|center|cycle|close
strawhat zoom <in|out|reset>                         Zoom toward cursor (native or fallback)
strawhat screenshot [region|ocr|full]                Capture/draw/OCR -> clipboard + folder
strawhat ocr-full / ocr-install [default|all|...]    Full-screen OCR / install PP-OCRv5 models
strawhat wallpaper <list|set|stop|status|sync|ui|install-engine|props>  Manage Wallpaper Engine via linux-wallpaperengine
strawhat ai <toggle|ask|stop|clear|listen|annotate|status>  Control SkyDive-style AI assistant
strawhat voice <install|status|transcribe <wav>>     Install/run GigaAM v4 voice recognition
strawhat setup [--apply] [--compositor] [--mode floating|tiling]
strawhat status / quit / -V, --version
```

Supported `--compositor` targets: `auto`, `hyprland-lua`, `hyprland-conf`, `sway`, `niri`, `kde`, `gnome`.

## Configuration (`~/.config/strawhat/config.json`)

Includes `language` (`auto`/`en`/`ru`), `window_mode`, `window_titlebar`, `csd_skip_classes`, `opaque_windows`, `focus_on_activate`, `dock_enabled`, `dock_autohide`, `pinned_apps`, `hidden_apps`, `follow_system_theme`, `wallpaper_engine` (`enabled`, `bg`, `fps`, `volume`, `silent`, `scaling`, `pause_on_fullscreen`, `sync_steam_ui`, `properties`, `monitors`, `extra_args`), `ai` (`provider`, `model`, `base_url`, `api_key`, `custom_cli_cmd`, `computer_use_enabled`, `restore_cursor`, `allow_shell_tool`, `max_steps`, `hud_text_enabled`, `voice_enabled`, `wake_word_enabled`, `wake_words`, `stt_backend`), and `shortcuts` (including `app_switcher_next`, `app_switcher_prev`, `ai_assistant`).

## Development

```bash
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
```

## License

Licensed under [GPL-3.0-or-later](LICENSE). Bundled DejaVu fonts are licensed under [LICENSE-DejaVu.txt](assets/fonts/LICENSE-DejaVu.txt).
