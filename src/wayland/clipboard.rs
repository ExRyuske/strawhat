use std::fs::File;
use std::io::Write;
use std::os::unix::io::OwnedFd;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::thread;

#[derive(Clone)]
pub enum ClipboardPayload {
    Png(Arc<Vec<u8>>),
    Text(Arc<Vec<u8>>),
}

#[derive(Default)]
pub struct ClipboardData {
    current: Option<ClipboardPayload>,
}

impl ClipboardData {
    pub fn store_png(&mut self, bytes: Vec<u8>) -> Arc<Vec<u8>> {
        let arc = Arc::new(bytes);
        self.current = Some(ClipboardPayload::Png(Arc::clone(&arc)));
        arc
    }

    pub fn store_text(&mut self, text: String) -> Arc<Vec<u8>> {
        let arc = Arc::new(text.into_bytes());
        self.current = Some(ClipboardPayload::Text(Arc::clone(&arc)));
        arc
    }

    pub fn send_to_fd(&self, mime_type: &str, fd: OwnedFd) {
        let data = match &self.current {
            Some(ClipboardPayload::Png(bytes)) if mime_type == "image/png" => Arc::clone(bytes),
            Some(ClipboardPayload::Text(bytes))
                if matches!(
                    mime_type,
                    "text/plain;charset=utf-8" | "text/plain" | "UTF8_STRING" | "STRING"
                ) =>
            {
                Arc::clone(bytes)
            }
            _ => {
                drop(fd);
                return;
            }
        };
        thread::spawn(move || {
            let mut file = File::from(fd);
            let _ = file.write_all(&data);
            let _ = file.flush();
        });
    }

    pub fn clear(&mut self) {
        self.current = None;
    }
}

pub fn fallback_wl_copy(bytes: &[u8]) -> Result<(), String> {
    fallback_wl_copy_mime("image/png", bytes)
}

pub fn fallback_wl_copy_text(text: &str) -> Result<(), String> {
    fallback_wl_copy_mime("text/plain;charset=utf-8", text.as_bytes())
}

pub fn read_clipboard_text() -> Option<String> {
    use std::io::Read;
    use std::time::{Duration, Instant};

    for args in [
        &["--no-newline", "--type", "text/plain;charset=utf-8"][..],
        &["--no-newline", "--type", "text/plain"][..],
        &["--no-newline"][..],
    ] {
        let Ok(mut child) = Command::new("wl-paste")
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            return None;
        };
        let deadline = Instant::now() + Duration::from_millis(250);
        let status = loop {
            match child.try_wait() {
                Ok(Some(st)) => break Some(st),
                Ok(None) if Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(8));
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
            }
        };
        let Some(st) = status else {
            continue;
        };
        if !st.success() {
            continue;
        }
        let mut buf = Vec::new();
        if let Some(mut stdout) = child.stdout.take() {
            let _ = stdout.read_to_end(&mut buf);
        }
        let raw = String::from_utf8_lossy(&buf);
        let cleaned = raw
            .replace("\r\n", " ")
            .replace(['\n', '\r'], " ")
            .trim()
            .to_string();
        if !cleaned.is_empty() {
            return Some(cleaned);
        }
    }
    None
}

fn fallback_wl_copy_mime(mime: &str, bytes: &[u8]) -> Result<(), String> {
    let mut child = Command::new("wl-copy")
        .args(["--type", mime])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("wl-copy fallback failed: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let owned = bytes.to_vec();
        thread::spawn(move || {
            let _ = stdin.write_all(&owned);
            let _ = stdin.flush();
            drop(stdin);
            let _ = child.wait();
        });
    }
    Ok(())
}
