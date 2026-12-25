use serde::{Deserialize, Serialize};
use std::time::Instant;
use tiny_skia::Color;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AnnotationItem {
    Text {
        x: f32,
        y: f32,
        text: String,
        #[serde(default)]
        color: Option<String>,
        #[serde(default = "default_font_size")]
        size: f32,
    },
    Highlight {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        #[serde(default)]
        color: Option<String>,
        #[serde(default)]
        label: Option<String>,
    },
    Underline {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        #[serde(default)]
        color: Option<String>,
        #[serde(default = "default_thickness")]
        thickness: f32,
    },
    Arrow {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        #[serde(default)]
        color: Option<String>,
        #[serde(default)]
        label: Option<String>,
    },
    Circle {
        cx: f32,
        cy: f32,
        r: f32,
        #[serde(default)]
        color: Option<String>,
        #[serde(default)]
        label: Option<String>,
    },
    Path {
        points: Vec<(f32, f32)>,
        #[serde(default)]
        color: Option<String>,
        #[serde(default = "default_thickness")]
        thickness: f32,
    },
}

fn default_font_size() -> f32 {
    16.0
}

fn default_thickness() -> f32 {
    3.5
}

pub fn parse_hex_color(raw: Option<&str>, fallback: Color) -> Color {
    let Some(s) = raw.map(str::trim) else {
        return fallback;
    };
    let lower = s.to_ascii_lowercase();
    match lower.as_str() {
        "red" => return Color::from_rgba8(245, 78, 86, 255),
        "green" => return Color::from_rgba8(64, 212, 134, 255),
        "blue" => return Color::from_rgba8(74, 158, 255, 255),
        "yellow" | "amber" => return Color::from_rgba8(255, 204, 62, 255),
        "orange" => return Color::from_rgba8(255, 138, 60, 255),
        "purple" | "violet" => return Color::from_rgba8(178, 120, 255, 255),
        "cyan" | "teal" => return Color::from_rgba8(64, 224, 208, 255),
        "white" => return Color::from_rgba8(246, 248, 252, 255),
        _ => {}
    }
    let hex = s.trim_start_matches('#');
    if hex.len() == 6 {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&hex[0..2], 16),
            u8::from_str_radix(&hex[2..4], 16),
            u8::from_str_radix(&hex[4..6], 16),
        ) {
            return Color::from_rgba8(r, g, b, 255);
        }
    }
    fallback
}

/// Parses either a single `AnnotationItem` JSON object or a JSON array of items.
pub fn parse_annotations_json(raw: &str) -> Result<Vec<AnnotationItem>, String> {
    let trimmed = raw.trim();
    if trimmed.starts_with('[') {
        serde_json::from_str(trimmed).map_err(|e| format!("invalid annotations array: {e}"))
    } else {
        let one: AnnotationItem =
            serde_json::from_str(trimmed).map_err(|e| format!("invalid annotation JSON: {e}"))?;
        Ok(vec![one])
    }
}

#[derive(Debug, Clone)]
pub struct AiCursorVisual {
    pub x: f32,
    pub y: f32,
    pub visible: bool,
    pub clicking: bool,
    pub label: String,
    pub last_click: Option<Instant>,
}

impl Default for AiCursorVisual {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            visible: false,
            clicking: false,
            label: "AI".to_string(),
            last_click: None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct AiHudState {
    pub prompt_open: bool,
    pub prompt_text: String,
    pub prompt_all_selected: bool,
    pub status_line: String,
    pub response_text: String,
    pub busy: bool,
    pub listening: bool,
    pub wake_active: bool,
    pub step_info: String,
    pub annotations: Vec<AnnotationItem>,
    pub ai_cursor: AiCursorVisual,
    pub response_expires_at: Option<Instant>,
    pub caret_visible: bool,
}

impl AiHudState {
    /// Returns true if the click-through full-screen overlay should be mapped.
    /// When false, the daemon destroys `strawhat-ai-overlay` completely (0% overhead, VRR intact).
    pub fn has_overlay_visuals(&self) -> bool {
        !self.annotations.is_empty()
            || self.ai_cursor.visible
            || !self.response_text.trim().is_empty()
            || !self.status_line.trim().is_empty()
            || self.busy
            || self.wake_active
    }

    pub fn clear_visuals(&mut self) {
        self.annotations.clear();
        self.ai_cursor.visible = false;
        self.ai_cursor.clicking = false;
        self.response_text.clear();
        self.status_line.clear();
        self.step_info.clear();
        self.response_expires_at = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_single_and_array_annotations() {
        let arr = r##"[
            {"type":"highlight","x":100,"y":120,"w":240,"h":80,"color":"cyan","label":"Settings"},
            {"type":"arrow","x1":50,"y1":50,"x2":140,"y2":140,"color":"#ff5577","label":"Here"},
            {"type":"underline","x1":200,"y1":300,"x2":400,"y2":300,"color":"yellow"},
            {"type":"text","x":220,"y":280,"text":"Look here"}
        ]"##;
        let items = parse_annotations_json(arr).unwrap();
        assert_eq!(items.len(), 4);

        let single = r#"{"type":"circle","cx":320,"cy":240,"r":48,"color":"green"}"#;
        assert_eq!(parse_annotations_json(single).unwrap().len(), 1);
    }

    #[test]
    fn overlay_idle_state_requests_destroy() {
        let mut hud = AiHudState::default();
        assert!(!hud.has_overlay_visuals());
        hud.annotations.push(AnnotationItem::Text {
            x: 10.0,
            y: 10.0,
            text: "hi".into(),
            color: None,
            size: 16.0,
        });
        assert!(hud.has_overlay_visuals());
        hud.clear_visuals();
        assert!(!hud.has_overlay_visuals());
    }
}
