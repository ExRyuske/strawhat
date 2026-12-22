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
        "settings" => send_and_print(&IpcCommand::OpenSettings),
        "switcher" => {
            if args.get(1).map(String::as_str) == Some("click") {
                return send_and_print(&IpcCommand::SwitcherClick);
            }
            let mut reverse = false;
            let mut hold = false;
            for arg in &args[1..] {
                match arg.as_str() {
                    "next" => reverse = false,
                    "prev" | "previous" | "back" => reverse = true,
                    "--hold" => hold = true,
                    other => {
                        return Err(format!(
                            "usage: strawhat switcher [next|prev] [--hold] | click (got '{other}')"
                        ));
                    }
                }
            }
            send_and_print(&IpcCommand::Switcher { reverse, hold })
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
                "installed": wallpaper_engine::is_installed(),
                "enabled": cfg.wallpaper_engine.enabled,
                "configured_bg": cfg.wallpaper_engine.bg,
                "running_bg": running,
                "fps": cfg.wallpaper_engine.fps,
                "silent": cfg.wallpaper_engine.silent,
                "workshop_items": wallpaper_engine::discover_workshop_items().len(),
            });
            println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
            Ok(())
        }
        "set" => {
            let bg = args
                .get(1)
                .ok_or("usage: strawhat wallpaper set <id|path>")?;
            let mut cfg = Config::load();
            cfg.wallpaper_engine.enabled = true;
            cfg.wallpaper_engine.bg = bg.clone();
            cfg.save()?;
            let backend = compositor::detect_backend();
            let mons: Vec<String> = backend.monitors().into_iter().map(|m| m.name).collect();
            wallpaper_engine::apply_wallpaper(
                bg,
                &mons,
                cfg.wallpaper_engine.fps,
                cfg.wallpaper_engine.silent,
                &cfg.wallpaper_engine.extra_args,
            )?;
            let _ = send_command(&IpcCommand::WallpaperReload);
            println!("Applied Wallpaper Engine background: {bg}");
            Ok(())
        }
        "stop" => {
            let mut cfg = Config::load();
            cfg.wallpaper_engine.enabled = false;
            cfg.save()?;
            wallpaper_engine::stop_wallpaper()?;
            let _ = send_command(&IpcCommand::WallpaperReload);
            println!("Stopped Wallpaper Engine background.");
            Ok(())
        }
        other => Err(format!(
            "usage: strawhat wallpaper <list|set <id|path>|stop|status> (got '{other}')"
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
    strawhat switcher [next|prev] [--hold]   Switch windows (Windows-style SUPER+Tab)
    strawhat search <query>                  Open search overlay with query
    strawhat close                           Close active overlay
    strawhat window <action>                 Window control: maximize|restore-or-minimize|minimize-active|snap-left|snap-right|snap-zone|snap-at-cursor|center|cycle|close
    strawhat zoom <in|out|reset>             Zoom toward cursor (native or fallback)
    strawhat screenshot [region|ocr|full]    Capture/draw/OCR -> clipboard + folder
    strawhat ocr-full                        Run multilingual OCR on full screen
    strawhat ocr-install [default|all|...]   Download PP-OCRv5 neural OCR models
    strawhat ocr-worker <png> [langs]        Internal subprocess OCR runner
    strawhat wallpaper <list|set|stop|status> Manage Wallpaper Engine backgrounds
    strawhat status                          Show daemon status & active protocols
    strawhat setup [--apply] [--compositor] [--mode floating|tiling]
    strawhat quit                            Stop running daemon
    strawhat -V, --version                   Print version"#,
        env!("CARGO_PKG_VERSION")
    );
}
