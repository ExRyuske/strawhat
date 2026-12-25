use crate::config::{home_dir, AiConfig};
use std::env;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const HF_GIGAAM_V4_BASE: &str = "https://huggingface.co/istupakov/gigaam-v4-onnx/resolve/main";
const GIGAAM_FILES: &[(&str, u64)] = &[
    ("v4_ctc.int8.onnx", 10 * 1024 * 1024),
    ("v4_ctc_e2e_vocab.txt", 100),
    ("config.json", 40),
];

static TMP_WAV_SEQ: AtomicU64 = AtomicU64::new(1);

pub fn asr_dir() -> PathBuf {
    let base = env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".local/share"));
    base.join("strawhat").join("asr")
}

pub fn gigaam_model_dir() -> PathBuf {
    asr_dir().join("gigaam-v4")
}

pub fn gigaam_venv_python() -> PathBuf {
    asr_dir().join("venv").join("bin").join("python3")
}

pub fn gigaam_worker_script() -> PathBuf {
    asr_dir().join("gigaam_worker.py")
}

pub fn is_gigaam_installed() -> bool {
    let model = gigaam_model_dir().join("v4_ctc.int8.onnx");
    let worker = gigaam_worker_script();
    model.is_file() && worker.is_file()
}

fn write_worker_script() -> Result<(), String> {
    let script = r#"#!/usr/bin/env python3
import json, os, sys
from pathlib import Path

MODEL_DIR = Path(os.environ.get("STRAWHAT_GIGAAM_DIR", ""))
model = None

def load_model():
    global model
    if model is not None:
        return model
    import onnx_asr
    try:
        model = onnx_asr.load_model("gigaam-v4-e2e-ctc", path=str(MODEL_DIR), quantization="int8")
    except Exception:
        model = onnx_asr.load_model("gigaam-v4-e2e-ctc", quantization="int8")
    return model

def main():
    for line in sys.stdin:
        wav_path = line.strip()
        if not wav_path:
            continue
        try:
            m = load_model()
            res = m.recognize(wav_path)
            text = res if isinstance(res, str) else str(res)
            sys.stdout.write(json.dumps({"text": text.strip()}, ensure_ascii=False) + "\n")
            sys.stdout.flush()
        except Exception as e:
            sys.stdout.write(json.dumps({"error": str(e)}, ensure_ascii=False) + "\n")
            sys.stdout.flush()

if __name__ == "__main__":
    main()
"#;
    let p = gigaam_worker_script();
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create asr dir: {e}"))?;
    }
    fs::write(&p, script).map_err(|e| format!("write gigaam_worker.py: {e}"))?;
    Ok(())
}

pub fn install_gigaam_v4() -> Result<(), String> {
    let dir = gigaam_model_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;

    for (name, min_bytes) in GIGAAM_FILES {
        let dest = dir.join(name);
        if fs::metadata(&dest)
            .map(|m| m.is_file() && m.len() >= *min_bytes)
            .unwrap_or(false)
        {
            println!("Already present: {}", dest.display());
            continue;
        }
        let url = format!("{HF_GIGAAM_V4_BASE}/{name}");
        let tmp = dest.with_extension("part");
        println!("Downloading {url} -> {}", dest.display());
        let status = Command::new("curl")
            .args(["-fL", "--retry", "3", "-o"])
            .arg(&tmp)
            .arg(&url)
            .status()
            .map_err(|e| format!("curl failed: {e}"))?;
        if !status.success() {
            let _ = fs::remove_file(&tmp);
            return Err(format!("curl failed downloading {url}"));
        }
        fs::rename(&tmp, &dest).map_err(|e| format!("rename {}: {e}", dest.display()))?;
    }

    write_worker_script()?;

    // Prepare isolated venv with onnx-asr[cpu] (keeps main daemon pure Rust & tiny)
    let venv_dir = asr_dir().join("venv");
    if !gigaam_venv_python().is_file() {
        println!("Creating Python venv in {}", venv_dir.display());
        let status = Command::new("python3")
            .args(["-m", "venv"])
            .arg(&venv_dir)
            .status()
            .map_err(|e| format!("python3 -m venv failed: {e}"))?;
        if !status.success() {
            return Err("failed to create Python venv (install python3-venv / python)".to_string());
        }
    }
    let pip = venv_dir.join("bin").join("pip");
    if pip.is_file() {
        println!("Installing onnx-asr[cpu] into venv...");
        let status = Command::new(&pip)
            .args(["install", "-q", "--upgrade", "onnx-asr[cpu]"])
            .status()
            .map_err(|e| format!("pip install failed: {e}"))?;
        if !status.success() {
            return Err("pip install onnx-asr[cpu] failed".to_string());
        }
    } else {
        return Err(
            "pip missing in venv; install python-pip or configure stt_backend='whisper-api'"
                .to_string(),
        );
    }

    println!("GigaAM v4 ready in {}", dir.display());
    Ok(())
}

pub fn write_wav_pcm16_mono(path: &Path, samples: &[i16], sample_rate: u32) -> Result<(), String> {
    let data_len = (samples.len() * 2) as u32;
    let byte_rate = sample_rate * 2;
    let mut f = File::create(path).map_err(|e| format!("create wav: {e}"))?;
    f.write_all(b"RIFF")
        .and_then(|_| f.write_all(&(36 + data_len).to_le_bytes()))
        .and_then(|_| f.write_all(b"WAVE"))
        .and_then(|_| f.write_all(b"fmt "))
        .and_then(|_| f.write_all(&16u32.to_le_bytes()))
        .and_then(|_| f.write_all(&1u16.to_le_bytes()))
        .and_then(|_| f.write_all(&1u16.to_le_bytes()))
        .and_then(|_| f.write_all(&sample_rate.to_le_bytes()))
        .and_then(|_| f.write_all(&byte_rate.to_le_bytes()))
        .and_then(|_| f.write_all(&2u16.to_le_bytes()))
        .and_then(|_| f.write_all(&16u16.to_le_bytes()))
        .and_then(|_| f.write_all(b"data"))
        .and_then(|_| f.write_all(&data_len.to_le_bytes()))
        .map_err(|e| format!("write wav header: {e}"))?;
    let mut bytes = Vec::with_capacity(samples.len() * 2);
    for &s in samples {
        bytes.extend_from_slice(&s.to_le_bytes());
    }
    f.write_all(&bytes)
        .map_err(|e| format!("write wav data: {e}"))?;
    Ok(())
}

pub fn frame_rms(samples: &[i16]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f64 = samples
        .iter()
        .map(|&s| {
            let v = s as f64 / 32768.0;
            v * v
        })
        .sum();
    (sum_sq / samples.len() as f64).sqrt() as f32
}

/// Simple adaptive energy VAD segmenter operating on 30ms frames at 16 kHz.
pub struct VadSegmenter {
    noise_floor: f32,
    speaking: bool,
    silence_frames: usize,
    pre_roll: Vec<Vec<i16>>,
    utterance: Vec<i16>,
    max_frames: usize,
    silence_limit: usize,
    pre_roll_cap: usize,
}

impl VadSegmenter {
    pub fn new() -> Self {
        Self {
            noise_floor: 0.008,
            speaking: false,
            silence_frames: 0,
            pre_roll: Vec::new(),
            utterance: Vec::new(),
            max_frames: 500,   // 15s @ 30ms
            silence_limit: 25, // 750ms
            pre_roll_cap: 8,   // 240ms
        }
    }

    pub fn push_frame(&mut self, frame: &[i16]) -> Option<Vec<i16>> {
        let rms = frame_rms(frame);
        let threshold = (self.noise_floor * 3.0).clamp(0.015, 0.12);
        let is_speech = rms > threshold;

        if !self.speaking {
            if is_speech {
                self.speaking = true;
                self.silence_frames = 0;
                self.utterance.clear();
                for pr in self.pre_roll.drain(..) {
                    self.utterance.extend_from_slice(&pr);
                }
                self.utterance.extend_from_slice(frame);
            } else {
                // Slow exponential noise-floor update during silence
                self.noise_floor = (self.noise_floor * 0.96 + rms * 0.04).clamp(0.002, 0.05);
                if self.pre_roll.len() >= self.pre_roll_cap {
                    self.pre_roll.remove(0);
                }
                self.pre_roll.push(frame.to_vec());
            }
            return None;
        }

        self.utterance.extend_from_slice(frame);
        if is_speech {
            self.silence_frames = 0;
        } else {
            self.silence_frames += 1;
        }

        let frames_so_far = self.utterance.len() / frame.len().max(1);
        if self.silence_frames >= self.silence_limit || frames_so_far >= self.max_frames {
            self.speaking = false;
            self.silence_frames = 0;
            let done = std::mem::take(&mut self.utterance);
            // Require at least ~360ms of audio to avoid tiny clicks/pops
            if done.len() >= 16_000 * 36 / 100 {
                return Some(done);
            }
        }
        None
    }
}

fn normalize_word(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

pub fn levenshtein(a: &str, b: &str) -> usize {
    let av: Vec<char> = a.chars().collect();
    let bv: Vec<char> = b.chars().collect();
    let m = av.len();
    let n = bv.len();
    if m == 0 {
        return n;
    }
    if n == 0 {
        return m;
    }
    let mut prev: Vec<usize> = (0..=n).collect();
    let mut cur = vec![0usize; n + 1];
    for (i, &ac) in av.iter().enumerate() {
        cur[0] = i + 1;
        for (j, &bc) in bv.iter().enumerate() {
            let cost = usize::from(ac != bc);
            cur[j + 1] = (prev[j + 1] + 1).min(cur[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[n]
}

/// Checks whether a transcript begins with any configured wake word (with fuzzy typo tolerance).
/// Returns `Some(remainder_command)` when matched (`""` if only the wake word was spoken).
pub fn match_wake_word(transcript: &str, wake_words: &[String]) -> Option<String> {
    let raw_words: Vec<&str> = transcript.split_whitespace().collect();
    if raw_words.is_empty() {
        return None;
    }
    let norm_words: Vec<String> = raw_words.iter().map(|w| normalize_word(w)).collect();

    // Sort longest phrase first so "эй ассистент" matches before "ассистент".
    let mut cands: Vec<Vec<String>> = wake_words
        .iter()
        .map(|w| {
            w.split_whitespace()
                .map(normalize_word)
                .filter(|t| !t.is_empty())
                .collect::<Vec<_>>()
        })
        .filter(|v| !v.is_empty())
        .collect();
    cands.sort_by_key(|v| std::cmp::Reverse(v.len()));

    for phrase in cands {
        if phrase.len() > norm_words.len() {
            continue;
        }
        let ok = phrase.iter().zip(norm_words.iter()).all(|(pw, nw)| {
            let max_d = if pw.chars().count() >= 6 { 2 } else { 1 };
            levenshtein(pw, nw) <= max_d
        });
        if ok {
            let rest = raw_words[phrase.len()..].join(" ");
            let cleaned = rest
                .trim_start_matches([',', '.', '!', '?', ':', ';', '-', '—', ' '])
                .trim()
                .to_string();
            return Some(cleaned);
        }
    }
    None
}

struct GigaAmWorker {
    _child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl GigaAmWorker {
    fn spawn() -> Result<Self, String> {
        let py = if gigaam_venv_python().is_file() {
            gigaam_venv_python()
        } else {
            PathBuf::from("python3")
        };
        let script = gigaam_worker_script();
        if !script.is_file() {
            return Err("GigaAM worker missing; run `strawhat voice install`".to_string());
        }
        let mut child = Command::new(py)
            .arg(&script)
            .env("STRAWHAT_GIGAAM_DIR", gigaam_model_dir())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("failed to launch GigaAM worker: {e}"))?;
        let stdin = child.stdin.take().ok_or("gigaam stdin unavailable")?;
        let stdout = BufReader::new(child.stdout.take().ok_or("gigaam stdout unavailable")?);
        Ok(Self {
            _child: child,
            stdin,
            stdout,
        })
    }

    fn transcribe(&mut self, wav_path: &Path) -> Result<String, String> {
        writeln!(self.stdin, "{}", wav_path.display()).map_err(|e| format!("gigaam write: {e}"))?;
        self.stdin
            .flush()
            .map_err(|e| format!("gigaam flush: {e}"))?;
        let mut line = String::new();
        let n = self
            .stdout
            .read_line(&mut line)
            .map_err(|e| format!("gigaam read: {e}"))?;
        if n == 0 {
            return Err("gigaam worker exited".to_string());
        }
        let v: serde_json::Value =
            serde_json::from_str(line.trim()).map_err(|e| format!("gigaam json: {e}"))?;
        if let Some(err) = v.get("error").and_then(serde_json::Value::as_str) {
            return Err(err.to_string());
        }
        Ok(v.get("text")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string())
    }
}

pub fn transcribe_whisper_api(wav_path: &Path, cfg: &AiConfig) -> Result<String, String> {
    let url = if cfg.stt_api_url.trim().is_empty() {
        "https://api.openai.com/v1/audio/transcriptions"
    } else {
        cfg.stt_api_url.trim()
    };
    let key = if !cfg.stt_api_key.trim().is_empty() {
        cfg.stt_api_key.trim().to_string()
    } else if !cfg.api_key.trim().is_empty() {
        cfg.api_key.trim().to_string()
    } else {
        env::var("OPENAI_API_KEY").unwrap_or_default()
    };
    let model = if cfg.stt_model.trim().is_empty() {
        "whisper-1"
    } else {
        cfg.stt_model.trim()
    };
    let mut cmd = Command::new("curl");
    cmd.args(["-sS", "--max-time", "30", "-X", "POST", url]);
    if !key.is_empty() {
        cmd.args(["-H", &format!("Authorization: Bearer {key}")]);
    }
    cmd.args(["-F", &format!("file=@{}", wav_path.display())])
        .args(["-F", &format!("model={model}")]);
    let out = cmd
        .output()
        .map_err(|e| format!("whisper-api curl failed: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let v: serde_json::Value =
        serde_json::from_slice(&out.stdout).map_err(|e| format!("whisper-api json: {e}"))?;
    Ok(v.get("text")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string())
}

pub fn transcribe_file_once(wav_path: &Path, cfg: &AiConfig) -> Result<String, String> {
    if cfg.stt_backend.eq_ignore_ascii_case("whisper-api") {
        return transcribe_whisper_api(wav_path, cfg);
    }
    let mut worker = GigaAmWorker::spawn()?;
    worker.transcribe(wav_path)
}

fn spawn_audio_capture() -> Result<Child, String> {
    let candidates: &[(&str, &[&str])] = &[
        (
            "pw-record",
            &["--format", "s16", "--rate", "16000", "--channels", "1", "-"],
        ),
        (
            "parecord",
            &["--raw", "--format=s16le", "--rate=16000", "--channels=1"],
        ),
        (
            "arecord",
            &[
                "-q", "-f", "S16_LE", "-r", "16000", "-c", "1", "-t", "raw", "-",
            ],
        ),
    ];
    for (bin, args) in candidates {
        if let Ok(child) = Command::new(bin)
            .args(*args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        {
            return Ok(child);
        }
    }
    Err("no audio capture utility found (need pw-record, parecord, or arecord)".to_string())
}

pub enum VoiceEvent {
    WakeDetected,
    Command(String),
    Status(String),
}

pub fn run_voice_loop(
    cfg: AiConfig,
    stop: Arc<AtomicBool>,
    on_event: impl Fn(VoiceEvent) + Send + 'static,
) -> Result<(), String> {
    let mut cap = spawn_audio_capture()?;
    let mut stdout = cap.stdout.take().ok_or("audio capture stdout missing")?;
    let mut vad = VadSegmenter::new();
    let mut gigaam: Option<GigaAmWorker> = None;
    let mut gigaam_err_reported = false;
    let mut wake_until: Option<Instant> = None;

    let frame_samples = 480usize; // 30ms @ 16kHz
    let mut byte_buf = vec![0u8; frame_samples * 2];
    let mut samples = vec![0i16; frame_samples];

    on_event(VoiceEvent::Status(
        crate::i18n::tr("Микрофон активен", "Mic listening").to_string(),
    ));

    let res: Result<(), String> = {
        while !stop.load(Ordering::Relaxed) {
            if stdout.read_exact(&mut byte_buf).is_err() {
                break;
            }
            for (i, chunk) in byte_buf.as_chunks::<2>().0.iter().enumerate() {
                samples[i] = i16::from_le_bytes(*chunk);
            }
            let Some(utt) = vad.push_frame(&samples) else {
                continue;
            };
            let seq = TMP_WAV_SEQ.fetch_add(1, Ordering::Relaxed);
            let run_dir = env::var_os("XDG_RUNTIME_DIR")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("/tmp"));
            let wav_path = run_dir.join(format!("strawhat-voice-{}-{seq}.wav", std::process::id()));
            if write_wav_pcm16_mono(&wav_path, &utt, 16_000).is_err() {
                continue;
            }
            let text_res = if cfg.stt_backend.eq_ignore_ascii_case("whisper-api") {
                transcribe_whisper_api(&wav_path, &cfg)
            } else {
                if gigaam.is_none() {
                    match GigaAmWorker::spawn() {
                        Ok(w) => {
                            gigaam = Some(w);
                            gigaam_err_reported = false;
                        }
                        Err(_) => {
                            if !gigaam_err_reported {
                                gigaam_err_reported = true;
                                on_event(VoiceEvent::Status(
                                    crate::i18n::tr(
                                        "GigaAM v4 не установлен (strawhat voice install)",
                                        "GigaAM v4 missing (strawhat voice install)",
                                    )
                                    .to_string(),
                                ));
                            }
                        }
                    }
                }
                if let Some(w) = gigaam.as_mut() {
                    let r = w.transcribe(&wav_path);
                    if r.is_err() {
                        gigaam = None;
                    }
                    r
                } else {
                    Err("GigaAM v4 not installed".to_string())
                }
            };
            let _ = fs::remove_file(&wav_path);

            let Ok(text) = text_res else {
                continue;
            };
            let trimmed = text.trim();
            if trimmed.is_empty() {
                continue;
            }
            let in_wake_window = wake_until.map(|t| Instant::now() < t).unwrap_or(false);
            if in_wake_window || !cfg.wake_word_enabled {
                wake_until = None;
                on_event(VoiceEvent::Command(trimmed.to_string()));
            } else if let Some(rest) = match_wake_word(trimmed, &cfg.wake_words) {
                if rest.is_empty() {
                    wake_until = Some(Instant::now() + Duration::from_secs(15));
                    on_event(VoiceEvent::WakeDetected);
                } else {
                    on_event(VoiceEvent::Command(rest));
                }
            }
        }
        Ok(())
    };

    let _ = cap.kill();
    let _ = cap.wait();
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_wake_words_with_fuzzy_russian_and_english() {
        let words = vec![
            "strawhat".to_string(),
            "страухат".to_string(),
            "ассистент".to_string(),
            "эй ассистент".to_string(),
        ];
        assert_eq!(
            match_wake_word("Ассистент, обведи иконку настроек", &words),
            Some("обведи иконку настроек".to_string())
        );
        assert_eq!(
            match_wake_word("Эй ассистент!", &words),
            Some(String::new())
        );
        assert_eq!(
            match_wake_word("Строухат открой терминал", &words),
            Some("открой терминал".to_string())
        );
        assert_eq!(
            match_wake_word("Strawht click the button", &words),
            Some("click the button".to_string())
        );
        assert_eq!(
            match_wake_word("обычный разговор без активации", &words),
            None
        );
    }

    #[test]
    fn vad_segments_speech_and_ignores_silence() {
        let mut vad = VadSegmenter::new();
        let silence = vec![10i16; 480];
        let speech = vec![6000i16; 480];
        for _ in 0..10 {
            assert!(vad.push_frame(&silence).is_none());
        }
        for _ in 0..15 {
            assert!(vad.push_frame(&speech).is_none());
        }
        let mut emitted = None;
        for _ in 0..30 {
            if let Some(u) = vad.push_frame(&silence) {
                emitted = Some(u);
                break;
            }
        }
        assert!(emitted.is_some());
        assert!(emitted.unwrap().len() >= 16_000 * 36 / 100);
    }
}
