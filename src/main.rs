mod ai;
mod apps;
mod compositor;
mod config;
mod i18n;
mod ipc;
mod ocr;
mod setup;
mod ui;
mod wallpaper_engine;
mod wayland;
mod windows;
mod zoom;

use config::Config;
use ipc::{send_command, IpcCommand, SnapZoneArg, WindowAction};
use std::env;
use std::process;

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let result = dispatch_cli(&args);
    if let Err(err) = result {
        eprintln!("strawhat: {err}");
        process::exit(1);
    }
}

fn dispatch_cli(args: &[String]) -> Result<(), String> {
    let cmd = args.first().map(String::as_str).unwrap_or("help");
    match cmd {
        "daemon" => {
            let cfg = Config::load();
            wayland::run_daemon(cfg)
        }
        "super" => send_and_print(&IpcCommand::SuperTap),
        "overview" => send_and_print(&IpcCommand::OpenOverview),
        "overview-ws" => {
            let idx_str = args.get(1).ok_or("usage: strawhat overview-ws <index>")?;
            let index: usize = idx_str
                .parse()
                .map_err(|_| format!("invalid workspace index '{idx_str}'"))?;
            send_and_print(&IpcCommand::OverviewWorkspace { index })
        }
        "apps" => send_and_print(&IpcCommand::OpenApps),
        "settings" => {
            let tab = args.get(1).cloned();
            send_and_print(&IpcCommand::OpenSettings { tab })
        }
        "switcher" | "app-switcher" => {
            if cmd == "switcher" && args.get(1).map(String::as_str) == Some("click") {
                return send_and_print(&IpcCommand::SwitcherClick);
            }
            let mut reverse = false;
            let mut hold = false;
            let mut same_app = cmd == "app-switcher";
            for arg in &args[1..] {
                match arg.as_str() {
                    "next" => reverse = false,
                    "prev" | "previous" | "back" => reverse = true,
                    "--hold" => hold = true,
                    "--same-app" => same_app = true,
                    other => {
                        return Err(format!(
                            "usage: strawhat switcher [next|prev] [--hold] [--same-app] | click (got '{other}')"
                        ));
                    }
                }
            }
            send_and_print(&IpcCommand::Switcher {
                reverse,
                hold,
                same_app,
            })
        }
        "close" => send_and_print(&IpcCommand::Close),
        "search" => {
            let query = args[1..].join(" ");
            send_and_print(&IpcCommand::Search { query })
        }
        "window" => {
            let action = match args.get(1).map(String::as_str).unwrap_or("") {
                "maximize" => WindowAction::Maximize,
                "restore-or-minimize" | "minimize" | "restore" => WindowAction::RestoreOrMinimize,
                "minimize-active" => WindowAction::MinimizeActive,
                "minimize-id" => {
                    let id = args
                        .get(2)
                        .cloned()
                        .ok_or("usage: strawhat window minimize-id <addr>")?;
                    WindowAction::MinimizeId { id }
                }
                "close-id" => {
                    let id = args
                        .get(2)
                        .cloned()
                        .ok_or("usage: strawhat window close-id <addr>")?;
                    WindowAction::CloseId { id }
                }
                "maximize-id" => {
                    let id = args
                        .get(2)
                        .cloned()
                        .ok_or("usage: strawhat window maximize-id <addr>")?;
                    WindowAction::MaximizeId { id }
                }
                "snap-left" | "left" => WindowAction::SnapLeft,
                "snap-right" | "right" => WindowAction::SnapRight,
                "snap-zone" => {
                    let zone = match args.get(2).map(String::as_str).unwrap_or("") {
                        "left" => SnapZoneArg::Left,
                        "right" => SnapZoneArg::Right,
                        "top" | "max" | "maximize" => SnapZoneArg::Top,
                        "bottom" => SnapZoneArg::Bottom,
                        "top-left" => SnapZoneArg::TopLeft,
                        "top-right" => SnapZoneArg::TopRight,
                        "bottom-left" => SnapZoneArg::BottomLeft,
                        "bottom-right" => SnapZoneArg::BottomRight,
                        other => {
                            return Err(format!("unknown snap zone '{other}'"));
                        }
                    };
                    WindowAction::SnapZone { zone }
                }
                "snap-at-cursor" => WindowAction::SnapAtCursor,
                "center" => WindowAction::Center,
                "cycle" => WindowAction::Cycle,
                "close" => WindowAction::Close,
                other => {
                    return Err(format!(
                        "usage: strawhat window <maximize|restore-or-minimize|minimize-active|minimize-id|snap-left|snap-right|snap-zone|snap-at-cursor|center|cycle|close> (got '{other}')"
                    ));
                }
            };
            send_and_print(&IpcCommand::Window { action })
        }
        "zoom" => match args.get(1).map(String::as_str).unwrap_or("") {
            "in" => send_and_print(&IpcCommand::ZoomIn),
            "out" => send_and_print(&IpcCommand::ZoomOut),
            "reset" => send_and_print(&IpcCommand::ZoomReset),
            other => Err(format!(
                "usage: strawhat zoom <in|out|reset> (got '{other}')"
            )),
        },
        "screenshot" => match args.get(1).map(String::as_str).unwrap_or("region") {
            "region" => send_and_print(&IpcCommand::ScreenshotRegion),
            "ocr" => send_and_print(&IpcCommand::ScreenshotOcr),
            "full" => send_and_print(&IpcCommand::ScreenshotFull),
            other => Err(format!(
                "usage: strawhat screenshot [region|ocr|full] (got '{other}')"
            )),
        },
        "ocr-full" => send_and_print(&IpcCommand::OcrFull),
        "ocr-worker" => {
            crate::i18n::set_language(&Config::load().language);
            let png_path = args
                .get(1)
                .ok_or("usage: strawhat ocr-worker <png-path> [langs]")?;
            let langs = args.get(2).map(String::as_str).unwrap_or("auto");
            let text = ocr::run_ocr_file(std::path::Path::new(png_path), langs)?;
            print!("{text}");
            Ok(())
        }
        "ocr-install" => {
            let packs: Vec<String> = if args.len() > 1 {
                args[1..].to_vec()
            } else {
                vec!["default".to_string()]
            };
            ocr::install_ocr_models(&packs)
        }
        "drag-update" => {
            let x: i32 = args
                .get(1)
                .ok_or("usage: strawhat drag-update <x> <y>")?
                .parse()
                .map_err(|_| "invalid x coordinate")?;
            let y: i32 = args
                .get(2)
                .ok_or("usage: strawhat drag-update <x> <y>")?
                .parse()
                .map_err(|_| "invalid y coordinate")?;
            send_and_print(&IpcCommand::DragUpdate { x, y })
        }
        "drag-end" => send_and_print(&IpcCommand::DragEnd),
        "wallpaper" => handle_wallpaper_cli(&args[1..]),
        "ai" => handle_ai_cli(&args[1..]),
        "voice" => handle_voice_cli(&args[1..]),
        "status" => send_and_print(&IpcCommand::Status),
        "quit" | "stop" => send_and_print(&IpcCommand::Quit),
        "setup" => {
            let mut apply = false;
            let mut comp = "auto".to_string();
            let mut mode: Option<String> = None;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--apply" => apply = true,
                    "--compositor" => {
                        i += 1;
                        comp = args
                            .get(i)
                            .cloned()
                            .ok_or("missing value after --compositor")?;
                    }
                    other if other.starts_with("--compositor=") => {
                        comp = other.trim_start_matches("--compositor=").to_string();
                    }
                    "--mode" => {
                        i += 1;
                        mode = Some(args.get(i).cloned().ok_or("missing value after --mode")?);
                    }
                    other if other.starts_with("--mode=") => {
                        mode = Some(other.trim_start_matches("--mode=").to_string());
                    }
                    other => return Err(format!("unknown setup option: {other}")),
                }
                i += 1;
            }
            let resolved_mode = mode.unwrap_or_else(|| Config::load().window_mode);
            setup::run_setup(&comp, &resolved_mode, apply)
        }
        "version" | "-V" | "--version" => {
            println!("strawhat {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        "help" | "-h" | "--help" => {
            print_help();
            Ok(())
        }
        other => Err(format!("unknown command '{other}'. Run `strawhat --help`.")),
    }
}

fn handle_wallpaper_cli(args: &[String]) -> Result<(), String> {
    let sub = args.first().map(String::as_str).unwrap_or("status");
    match sub {
        "list" => {
            let items = wallpaper_engine::discover_workshop_items();
            if items.is_empty() {
                println!("No Wallpaper Engine workshop items found.");
            } else {
                for it in items {
                    println!("{}\t[{}]\t{}", it.id, it.kind, it.title);
                }
            }
            Ok(())
        }
        "status" => {
            let cfg = Config::load();
            let running = wallpaper_engine::detect_running_bg(None);
            let out = serde_json::json!({
                "linux_wallpaperengine_installed": wallpaper_engine::is_installed(),
                "steam_wpe_install_dir": wallpaper_engine::find_steam_wpe_install_dir(),
                "steam_wpe_config": wallpaper_engine::steam_wpe_config_path(),
                "enabled": cfg.wallpaper_engine.enabled,
                "configured_bg": cfg.wallpaper_engine.bg,
                "running_bg": running,
                "engine": "linux-wallpaperengine",
                "scaling": cfg.wallpaper_engine.scaling,
                "fps": cfg.wallpaper_engine.fps,
                "silent": cfg.wallpaper_engine.silent,
                "pause_on_fullscreen": cfg.wallpaper_engine.pause_on_fullscreen,
                "sync_steam_ui": cfg.wallpaper_engine.sync_steam_ui,
                "workshop_items": wallpaper_engine::discover_workshop_items().len(),
            });
            println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
            Ok(())
        }
        "set" => {
            let mut bg: Option<String> = None;
            let mut monitor: Option<String> = None;
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--monitor" => {
                        i += 1;
                        monitor = args.get(i).cloned();
                    }
                    other if bg.is_none() => bg = Some(other.to_string()),
                    other => return Err(format!("unexpected argument '{other}'")),
                }
                i += 1;
            }
            let bg = bg.ok_or("usage: strawhat wallpaper set <id|path> [--monitor NAME]")?;
            let mut cfg = Config::load();
            cfg.wallpaper_engine.enabled = true;
            if let Some(m) = monitor {
                cfg.wallpaper_engine.monitors.insert(m, bg.clone());
            } else {
                cfg.wallpaper_engine.bg = bg.clone();
            }
            cfg.save()?;
            if send_command(&IpcCommand::WallpaperReload).is_ok() {
                println!("Applied wallpaper {bg} (reloaded via daemon)");
                return Ok(());
            }
            let backend = compositor::detect_backend();
            let mons: Vec<String> = backend.monitors().into_iter().map(|m| m.name).collect();
            let props = cfg
                .wallpaper_engine
                .properties
                .get(&bg)
                .cloned()
                .unwrap_or_default();
            let pid = wallpaper_engine::apply_wallpaper_plan(
                &bg,
                &mons,
                &cfg.wallpaper_engine.monitors,
                cfg.wallpaper_engine.fps,
                cfg.wallpaper_engine.volume,
                cfg.wallpaper_engine.silent,
                &cfg.wallpaper_engine.scaling,
                cfg.wallpaper_engine.pause_on_fullscreen,
                &props,
                &cfg.wallpaper_engine.extra_args,
            )?;
            println!("Applied wallpaper {bg} via linux-wallpaperengine (pid {pid})");
            Ok(())
        }
        "props" => {
            let id = args.get(1).ok_or("usage: strawhat wallpaper props <id|path>")?;
            let item = wallpaper_engine::find_item(id)
                .ok_or_else(|| format!("wallpaper not found: {id}"))?;
            if item.properties.is_empty() {
                println!("No configurable properties for '{}'.", item.title);
            } else {
                for p in item.properties {
                    println!("{}\t{:?}\t{}\tdefault={}", p.key, p.kind, p.label, p.value);
                }
            }
            Ok(())
        }
        "ui" => {
            wallpaper_engine::launch_steam_wpe_ui()?;
            println!("Launched Steam Wallpaper Engine UI.");
            Ok(())
        }
        "install-engine" => wallpaper_engine::install_engine(),
        "sync" => {
            let install = wallpaper_engine::find_steam_wpe_install_dir()
                .ok_or("Steam Wallpaper Engine installation not found")?;
            let cfg_path = install.join("config.json");
            let state = wallpaper_engine::parse_steam_wpe_config(&cfg_path, &install)
                .ok_or("failed to parse Steam Wallpaper Engine config.json")?;
            let mut cfg = Config::load();
            if let Some(bg) = state.selected_bg {
                cfg.wallpaper_engine.enabled = true;
                cfg.wallpaper_engine.bg = bg;
            }
            if !state.monitors.is_empty() {
                cfg.wallpaper_engine.monitors = state.monitors;
            }
            if let Some(fps) = state.fps {
                cfg.wallpaper_engine.fps = fps;
            }
            if let Some(vol) = state.volume {
                cfg.wallpaper_engine.volume = vol;
            }
            if let Some(silent) = state.silent {
                cfg.wallpaper_engine.silent = silent;
            }
            if let Some(pfs) = state.pause_on_fullscreen {
                cfg.wallpaper_engine.pause_on_fullscreen = pfs;
            }
            if let Some(scaling) = state.scaling {
                cfg.wallpaper_engine.scaling = scaling;
            }
            for (k, v) in state.properties {
                cfg.wallpaper_engine.properties.insert(k, v);
            }
            cfg.save()?;
            let _ = send_command(&IpcCommand::WallpaperReload);
            println!("Synced Wallpaper Engine config.json -> strawhat.");
            Ok(())
        }
        "stop" => {
            let mut cfg = Config::load();
            cfg.wallpaper_engine.enabled = false;
            cfg.save()?;
            if send_command(&IpcCommand::WallpaperReload).is_err() {
                wallpaper_engine::stop_wallpaper()?;
            }
            println!("Stopped Wallpaper Engine background.");
            Ok(())
        }
        other => Err(format!(
            "usage: strawhat wallpaper <list|set <id|path> [--monitor M]|stop|status|sync|ui|install-engine|props <id>> (got '{other}')"
        )),
    }
}

fn handle_ai_cli(args: &[String]) -> Result<(), String> {
    let sub = args.first().map(String::as_str).unwrap_or("toggle");
    match sub {
        "toggle" => send_and_print(&IpcCommand::AiToggle),
        "ask" => {
            let prompt = args[1..].join(" ");
            if prompt.trim().is_empty() {
                return Err("usage: strawhat ai ask <prompt>".to_string());
            }
            send_and_print(&IpcCommand::AiAsk { prompt })
        }
        "stop" => send_and_print(&IpcCommand::AiStop),
        "clear" => send_and_print(&IpcCommand::AiClear),
        "listen" => {
            let mode = args.get(1).map(String::as_str).unwrap_or("toggle").to_string();
            send_and_print(&IpcCommand::AiListen { mode })
        }
        "annotate" => {
            let json = args[1..].join(" ");
            if json.trim().is_empty() {
                return Err("usage: strawhat ai annotate '<json>'".to_string());
            }
            send_and_print(&IpcCommand::AiAnnotate { json })
        }
        "status" => send_and_print(&IpcCommand::AiStatus),
        other => Err(format!(
            "usage: strawhat ai <toggle|ask <prompt>|stop|clear|listen [on|off|toggle]|annotate <json>|status> (got '{other}')"
        )),
    }
}

fn handle_voice_cli(args: &[String]) -> Result<(), String> {
    let sub = args.first().map(String::as_str).unwrap_or("status");
    match sub {
        "install" => ai::voice::install_gigaam_v4(),
        "status" => {
            println!(
                "{}",
                serde_json::json!({
                    "gigaam_installed": ai::voice::is_gigaam_installed(),
                    "model_dir": ai::voice::gigaam_model_dir(),
                    "venv_python": ai::voice::gigaam_venv_python(),
                })
            );
            Ok(())
        }
        "transcribe" => {
            let wav = args
                .get(1)
                .ok_or("usage: strawhat voice transcribe <wav-path>")?;
            let cfg = Config::load();
            let text = ai::voice::transcribe_file_once(std::path::Path::new(wav), &cfg.ai)?;
            println!("{text}");
            Ok(())
        }
        other => Err(format!(
            "usage: strawhat voice <install|status|transcribe <wav>> (got '{other}')"
        )),
    }
}

fn send_and_print(cmd: &IpcCommand) -> Result<(), String> {
    let resp = send_command(cmd)?;
    if let Some(data) = resp.data {
        println!(
            "{}",
            serde_json::to_string_pretty(&data).unwrap_or_default()
        );
    } else if let Some(msg) = resp.message {
        println!("{msg}");
    }
    if resp.ok {
        Ok(())
    } else {
        Err("command failed".to_string())
    }
}

fn print_help() {
    println!(
        r#"strawhat {} — universal pure-Rust Wayland desktop UX daemon

USAGE:
    strawhat daemon                          Start background daemon (0% idle CPU)
    strawhat super                           Handle SUPER tap (1x Overview, 2x App Grid)
    strawhat overview                        Open multi-workspace overview + search
    strawhat overview-ws <index>             Open overview focused on workspace index
    strawhat apps                            Open installed applications grid
    strawhat switcher [next|prev] [--hold] [--same-app]  Switch windows (Alt+Tab or SUPER+~)
    strawhat app-switcher [next|prev] [--hold]           Switch windows of active app
    strawhat search <query>                  Open search overlay with query
    strawhat close                           Close active overlay
    strawhat window <action>                 Window control: maximize|restore-or-minimize|minimize-active|snap-left|snap-right|snap-zone|snap-at-cursor|center|cycle|close
    strawhat zoom <in|out|reset>             Zoom toward cursor (native or fallback)
    strawhat screenshot [region|ocr|full]    Capture/draw/OCR -> clipboard + folder
    strawhat ocr-full                        Run multilingual OCR on full screen
    strawhat ocr-install [default|all|...]   Download PP-OCRv5 neural OCR models
    strawhat ocr-worker <png> [langs]        Internal subprocess OCR runner
    strawhat wallpaper <list|set|stop|status|sync|ui|install-engine|props>  Manage Wallpaper Engine natively
    strawhat ai <toggle|ask|stop|clear|listen|annotate|status>  SkyDive-style AI Assistant
    strawhat voice <install|status|transcribe>  GigaAM v4 voice recognition & wake word
    strawhat status                          Show daemon status & active protocols
    strawhat setup [--apply] [--compositor] [--mode floating|tiling]
    strawhat quit                            Stop running daemon
    strawhat -V, --version                   Print version"#,
        env!("CARGO_PKG_VERSION")
    );
}
