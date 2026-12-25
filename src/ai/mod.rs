pub mod annotations;
pub mod providers;
pub mod tools;
pub mod voice;

use annotations::{parse_annotations_json, AiHudState, AnnotationItem};
use providers::{base64_encode, call_provider, encode_jpeg_scaled, is_cli_provider, ChatMessage};
use rustix::event::{eventfd, EventfdFlags};
use std::os::unix::io::{AsRawFd, OwnedFd, RawFd};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread;
use std::time::Duration;
use tiny_skia::Pixmap;
use voice::{run_voice_loop, VoiceEvent};

pub enum AiToMain {
    NeedScreenshot,
    DrawAnnotations(Vec<AnnotationItem>),
    ClearAnnotations,
    SetCursor {
        x: f32,
        y: f32,
        clicking: bool,
        label: String,
    },
    HideCursor,
    PointerMove {
        x: i32,
        y: i32,
    },
    PointerClick {
        x: i32,
        y: i32,
        button: String,
        double: bool,
    },
    PointerDrag {
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
    },
    PointerScroll {
        x: i32,
        y: i32,
        dy: f64,
    },
    TypeText(String),
    KeyPress(String),
    FocusWindow(String),
    LaunchApp(String),
    Status(String),
    Message(String),
    Finished(String),
    Error(String),
    VoiceWake,
    VoiceCommand(String),
    VoiceStatus(String),
}

pub enum MainToAi {
    Screenshot {
        pixmap: Pixmap,
        width: u32,
        height: u32,
    },
    ActionResult(String),
}

pub struct AiRuntime {
    pub hud: AiHudState,
    to_main_tx: Sender<AiToMain>,
    pub to_main_rx: Receiver<AiToMain>,
    pub to_ai_tx: Option<Sender<MainToAi>>,
    wakeup_fd: OwnedFd,
    cancel_flag: Arc<AtomicBool>,
    active_pid: Arc<AtomicU32>,
    voice_stop: Arc<AtomicBool>,
}

impl AiRuntime {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        let wakeup_fd =
            eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK).expect("eventfd");
        Self {
            hud: AiHudState::default(),
            to_main_tx: tx,
            to_main_rx: rx,
            to_ai_tx: None,
            wakeup_fd,
            cancel_flag: Arc::new(AtomicBool::new(false)),
            active_pid: Arc::new(AtomicU32::new(0)),
            voice_stop: Arc::new(AtomicBool::new(true)),
        }
    }

    pub fn wakeup_raw_fd(&self) -> RawFd {
        self.wakeup_fd.as_raw_fd()
    }

    pub fn drain_wakeup(&self) {
        let mut buf = [0u8; 8];
        let _ = rustix::io::read(&self.wakeup_fd, &mut buf);
    }

    fn signal_fd(fd: RawFd) {
        let one = 1u64.to_ne_bytes();
        unsafe {
            let borrowed = std::os::unix::io::BorrowedFd::borrow_raw(fd);
            let _ = rustix::io::write(borrowed, &one);
        }
    }

    pub fn is_voice_running(&self) -> bool {
        !self.voice_stop.load(Ordering::Relaxed)
    }

    pub fn stop_agent(&mut self) {
        self.cancel_flag.store(true, Ordering::Relaxed);
        let pid = self.active_pid.swap(0, Ordering::Relaxed);
        if pid > 0 {
            if let Some(p) = rustix::process::Pid::from_raw(pid as i32) {
                let _ = rustix::process::kill_process(p, rustix::process::Signal::TERM);
            }
        }
        self.hud.busy = false;
        self.hud.ai_cursor.visible = false;
        self.hud.ai_cursor.clicking = false;
        self.to_ai_tx = None;
    }

    pub fn start_voice(&mut self, cfg: crate::config::AiConfig) {
        if self.is_voice_running() {
            return;
        }
        self.voice_stop.store(false, Ordering::Relaxed);
        self.hud.listening = true;
        let stop = self.voice_stop.clone();
        let tx = self.to_main_tx.clone();
        let wfd = self.wakeup_fd.as_raw_fd();
        thread::spawn(move || {
            let _ = run_voice_loop(cfg, stop.clone(), move |ev| {
                let msg = match ev {
                    VoiceEvent::WakeDetected => AiToMain::VoiceWake,
                    VoiceEvent::Command(c) => AiToMain::VoiceCommand(c),
                    VoiceEvent::Status(s) => AiToMain::VoiceStatus(s),
                };
                let _ = tx.send(msg);
                Self::signal_fd(wfd);
            });
            stop.store(true, Ordering::Relaxed);
        });
    }

    pub fn stop_voice(&mut self) {
        self.voice_stop.store(true, Ordering::Relaxed);
        self.hud.listening = false;
        self.hud.wake_active = false;
    }

    pub fn start_task(&mut self, cfg: crate::config::AiConfig, prompt: String) {
        self.stop_agent();
        let trimmed = prompt.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        self.cancel_flag = Arc::new(AtomicBool::new(false));
        self.active_pid = Arc::new(AtomicU32::new(0));
        let (to_ai_tx, to_ai_rx) = mpsc::channel::<MainToAi>();
        self.to_ai_tx = Some(to_ai_tx);
        self.hud.busy = true;
        self.hud.status_line = crate::i18n::tr("Вижу экран…", "Seeing screen…").to_string();
        self.hud.response_expires_at = None;
        self.hud.step_info.clear();

        let tx = self.to_main_tx.clone();
        let wfd = self.wakeup_fd.as_raw_fd();
        let cancel = self.cancel_flag.clone();
        let active_pid = self.active_pid.clone();

        thread::spawn(move || {
            let send = |ev: AiToMain| {
                let _ = tx.send(ev);
                Self::signal_fd(wfd);
            };

            let recv_reply = |timeout: Duration| -> Option<MainToAi> {
                if cancel.load(Ordering::Relaxed) {
                    return None;
                }
                to_ai_rx.recv_timeout(timeout).ok()
            };

            // 1. Capture initial screenshot
            send(AiToMain::NeedScreenshot);
            let Some(MainToAi::Screenshot {
                pixmap,
                width: screen_w,
                height: screen_h,
            }) = recv_reply(Duration::from_secs(5))
            else {
                send(AiToMain::Error(
                    crate::i18n::tr("Не удалось захватить экран", "Failed to capture screen")
                        .to_string(),
                ));
                return;
            };

            let mut latest_jpg =
                encode_jpeg_scaled(&pixmap, cfg.screenshot_max_width.max(640), 76).ok();
            let init_b64 = latest_jpg.as_deref().map(base64_encode);
            let mut history = vec![ChatMessage::user(trimmed, init_b64)];
            let tool_defs = tools::tool_definitions(cfg.computer_use_enabled, cfg.allow_shell_tool);
            let sys_prompt = tools::build_system_prompt(
                screen_w,
                screen_h,
                &cfg.system_prompt,
                is_cli_provider(&cfg.provider),
            );
            let max_steps = cfg.max_steps.clamp(1, 30);

            for step in 1..=max_steps {
                if cancel.load(Ordering::Relaxed) {
                    send(AiToMain::Finished(
                        crate::i18n::tr("Остановлено", "Stopped").to_string(),
                    ));
                    return;
                }
                send(AiToMain::Status(format!(
                    "{} ({step}/{max_steps})",
                    crate::i18n::tr("Думаю…", "Thinking…")
                )));
                let turn = match call_provider(
                    &cfg,
                    &sys_prompt,
                    &history,
                    &tool_defs,
                    latest_jpg.as_deref(),
                    &cancel,
                    &active_pid,
                ) {
                    Ok(t) => t,
                    Err(e) => {
                        if cancel.load(Ordering::Relaxed) {
                            send(AiToMain::Finished(
                                crate::i18n::tr("Остановлено", "Stopped").to_string(),
                            ));
                        } else {
                            send(AiToMain::Error(e));
                        }
                        return;
                    }
                };

                if !turn.text.trim().is_empty() {
                    send(AiToMain::Message(turn.text.trim().to_string()));
                }
                if turn.tool_calls.is_empty() {
                    send(AiToMain::Finished(turn.text.trim().to_string()));
                    return;
                }

                history.push(ChatMessage::assistant(
                    turn.text.clone(),
                    turn.tool_calls.clone(),
                ));

                for tc in turn.tool_calls {
                    if cancel.load(Ordering::Relaxed) {
                        send(AiToMain::Finished(
                            crate::i18n::tr("Остановлено", "Stopped").to_string(),
                        ));
                        return;
                    }
                    let name = tc.name.as_str();
                    let a = &tc.args;
                    let mut reply_img_b64: Option<String> = None;
                    let result_text = match name {
                        "finish" => {
                            let msg = a
                                .get("message")
                                .and_then(serde_json::Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            send(AiToMain::HideCursor);
                            send(AiToMain::Finished(msg));
                            return;
                        }
                        "take_screenshot" => {
                            send(AiToMain::NeedScreenshot);
                            if let Some(MainToAi::Screenshot { pixmap: pm, .. }) =
                                recv_reply(Duration::from_secs(5))
                            {
                                latest_jpg =
                                    encode_jpeg_scaled(&pm, cfg.screenshot_max_width.max(640), 76)
                                        .ok();
                                reply_img_b64 = latest_jpg.as_deref().map(base64_encode);
                                "screenshot captured".to_string()
                            } else {
                                "screenshot failed".to_string()
                            }
                        }
                        "wait_ms" => {
                            let ms = a
                                .get("ms")
                                .and_then(serde_json::Value::as_u64)
                                .unwrap_or(250)
                                .clamp(50, 3000);
                            thread::sleep(Duration::from_millis(ms));
                            format!("waited {ms}ms")
                        }
                        "clear_annotations" => {
                            send(AiToMain::ClearAnnotations);
                            "cleared".to_string()
                        }
                        "show_message" => {
                            let txt = a
                                .get("text")
                                .and_then(serde_json::Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            send(AiToMain::Message(txt));
                            "shown".to_string()
                        }
                        "draw_text" | "draw_highlight" | "draw_underline" | "draw_arrow"
                        | "draw_circle" | "draw_path" => {
                            let mut obj = a.clone();
                            let kind = name.trim_start_matches("draw_");
                            if let Some(m) = obj.as_object_mut() {
                                m.insert("type".to_string(), serde_json::json!(kind));
                            }
                            match parse_annotations_json(&obj.to_string()) {
                                Ok(items) => {
                                    send(AiToMain::DrawAnnotations(items));
                                    "drawn".to_string()
                                }
                                Err(e) => e,
                            }
                        }
                        "mouse_move" if cfg.computer_use_enabled => {
                            let x = a
                                .get("x")
                                .and_then(serde_json::Value::as_f64)
                                .unwrap_or(0.0);
                            let y = a
                                .get("y")
                                .and_then(serde_json::Value::as_f64)
                                .unwrap_or(0.0);
                            send(AiToMain::SetCursor {
                                x: x as f32,
                                y: y as f32,
                                clicking: false,
                                label: "AI".to_string(),
                            });
                            send(AiToMain::PointerMove {
                                x: x.round() as i32,
                                y: y.round() as i32,
                            });
                            match recv_reply(Duration::from_secs(3)) {
                                Some(MainToAi::ActionResult(s)) => s,
                                _ => "timeout".to_string(),
                            }
                        }
                        "mouse_click" | "mouse_double_click" if cfg.computer_use_enabled => {
                            let x = a
                                .get("x")
                                .and_then(serde_json::Value::as_f64)
                                .unwrap_or(0.0);
                            let y = a
                                .get("y")
                                .and_then(serde_json::Value::as_f64)
                                .unwrap_or(0.0);
                            let button = a
                                .get("button")
                                .and_then(serde_json::Value::as_str)
                                .unwrap_or("left")
                                .to_string();
                            send(AiToMain::SetCursor {
                                x: x as f32,
                                y: y as f32,
                                clicking: true,
                                label: "AI".to_string(),
                            });
                            send(AiToMain::PointerClick {
                                x: x.round() as i32,
                                y: y.round() as i32,
                                button,
                                double: name == "mouse_double_click",
                            });
                            match recv_reply(Duration::from_secs(3)) {
                                Some(MainToAi::ActionResult(s)) => s,
                                _ => "timeout".to_string(),
                            }
                        }
                        "mouse_drag" if cfg.computer_use_enabled => {
                            let x1 = a
                                .get("x1")
                                .and_then(serde_json::Value::as_f64)
                                .unwrap_or(0.0) as i32;
                            let y1 = a
                                .get("y1")
                                .and_then(serde_json::Value::as_f64)
                                .unwrap_or(0.0) as i32;
                            let x2 = a
                                .get("x2")
                                .and_then(serde_json::Value::as_f64)
                                .unwrap_or(0.0) as i32;
                            let y2 = a
                                .get("y2")
                                .and_then(serde_json::Value::as_f64)
                                .unwrap_or(0.0) as i32;
                            send(AiToMain::SetCursor {
                                x: x2 as f32,
                                y: y2 as f32,
                                clicking: true,
                                label: "AI".to_string(),
                            });
                            send(AiToMain::PointerDrag { x1, y1, x2, y2 });
                            match recv_reply(Duration::from_secs(5)) {
                                Some(MainToAi::ActionResult(s)) => s,
                                _ => "timeout".to_string(),
                            }
                        }
                        "mouse_scroll" if cfg.computer_use_enabled => {
                            let x = a
                                .get("x")
                                .and_then(serde_json::Value::as_f64)
                                .unwrap_or(0.0) as i32;
                            let y = a
                                .get("y")
                                .and_then(serde_json::Value::as_f64)
                                .unwrap_or(0.0) as i32;
                            let dy = a
                                .get("dy")
                                .and_then(serde_json::Value::as_f64)
                                .unwrap_or(3.0);
                            send(AiToMain::PointerScroll { x, y, dy });
                            match recv_reply(Duration::from_secs(3)) {
                                Some(MainToAi::ActionResult(s)) => s,
                                _ => "timeout".to_string(),
                            }
                        }
                        "type_text" if cfg.computer_use_enabled => {
                            let txt = a
                                .get("text")
                                .and_then(serde_json::Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            send(AiToMain::TypeText(txt));
                            match recv_reply(Duration::from_secs(4)) {
                                Some(MainToAi::ActionResult(s)) => s,
                                _ => "timeout".to_string(),
                            }
                        }
                        "key_press" if cfg.computer_use_enabled => {
                            let combo = a
                                .get("combo")
                                .and_then(serde_json::Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            send(AiToMain::KeyPress(combo));
                            match recv_reply(Duration::from_secs(3)) {
                                Some(MainToAi::ActionResult(s)) => s,
                                _ => "timeout".to_string(),
                            }
                        }
                        "focus_window" if cfg.computer_use_enabled => {
                            let q = a
                                .get("query")
                                .and_then(serde_json::Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            send(AiToMain::FocusWindow(q));
                            match recv_reply(Duration::from_secs(3)) {
                                Some(MainToAi::ActionResult(s)) => s,
                                _ => "timeout".to_string(),
                            }
                        }
                        "launch_app" if cfg.computer_use_enabled => {
                            let n = a
                                .get("name")
                                .and_then(serde_json::Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            send(AiToMain::LaunchApp(n));
                            match recv_reply(Duration::from_secs(3)) {
                                Some(MainToAi::ActionResult(s)) => s,
                                _ => "timeout".to_string(),
                            }
                        }
                        "shell_exec" if cfg.allow_shell_tool => {
                            let cmd_str = a
                                .get("command")
                                .and_then(serde_json::Value::as_str)
                                .unwrap_or("");
                            match Command::new("sh").args(["-c", cmd_str]).output() {
                                Ok(o) => {
                                    let stdout = String::from_utf8_lossy(&o.stdout);
                                    let stderr = String::from_utf8_lossy(&o.stderr);
                                    format!("exit={}\n{}{}", o.status, stdout, stderr)
                                        .chars()
                                        .take(1500)
                                        .collect()
                                }
                                Err(e) => format!("shell error: {e}"),
                            }
                        }
                        other => format!("tool '{other}' disabled or unknown"),
                    };
                    history.push(ChatMessage::tool_result(
                        tc.id,
                        tc.name,
                        result_text,
                        reply_img_b64,
                    ));
                }
            }
            send(AiToMain::HideCursor);
            send(AiToMain::Finished(
                crate::i18n::tr("Лимит шагов достигнут", "Step limit reached").to_string(),
            ));
        });
    }
}
