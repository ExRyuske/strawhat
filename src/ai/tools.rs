use serde_json::{json, Value};

pub fn tool_definitions(computer_use: bool, allow_shell: bool) -> Vec<Value> {
    let mut tools = vec![
        json!({
            "name": "take_screenshot",
            "description": "Capture a fresh screenshot of the current desktop screen.",
            "parameters": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "wait_ms",
            "description": "Wait briefly for animations or apps to respond.",
            "parameters": {
                "type": "object",
                "properties": { "ms": { "type": "integer", "description": "Milliseconds (50..3000)" } },
                "required": ["ms"]
            }
        }),
        json!({
            "name": "draw_text",
            "description": "Write a floating glass text note directly on the user's screen (replaces TTS).",
            "parameters": {
                "type": "object",
                "properties": {
                    "x": { "type": "number" },
                    "y": { "type": "number" },
                    "text": { "type": "string" },
                    "color": { "type": "string" },
                    "size": { "type": "number" }
                },
                "required": ["x", "y", "text"]
            }
        }),
        json!({
            "name": "draw_highlight",
            "description": "Draw a glowing translucent highlight rectangle around a UI element.",
            "parameters": {
                "type": "object",
                "properties": {
                    "x": { "type": "number" },
                    "y": { "type": "number" },
                    "w": { "type": "number" },
                    "h": { "type": "number" },
                    "color": { "type": "string" },
                    "label": { "type": "string" }
                },
                "required": ["x", "y", "w", "h"]
            }
        }),
        json!({
            "name": "draw_underline",
            "description": "Underline text or a UI element on the user's screen.",
            "parameters": {
                "type": "object",
                "properties": {
                    "x1": { "type": "number" },
                    "y1": { "type": "number" },
                    "x2": { "type": "number" },
                    "y2": { "type": "number" },
                    "color": { "type": "string" }
                },
                "required": ["x1", "y1", "x2", "y2"]
            }
        }),
        json!({
            "name": "draw_arrow",
            "description": "Draw an arrow pointing to an item on screen.",
            "parameters": {
                "type": "object",
                "properties": {
                    "x1": { "type": "number" },
                    "y1": { "type": "number" },
                    "x2": { "type": "number" },
                    "y2": { "type": "number" },
                    "color": { "type": "string" },
                    "label": { "type": "string" }
                },
                "required": ["x1", "y1", "x2", "y2"]
            }
        }),
        json!({
            "name": "draw_circle",
            "description": "Circle an area on screen.",
            "parameters": {
                "type": "object",
                "properties": {
                    "cx": { "type": "number" },
                    "cy": { "type": "number" },
                    "r": { "type": "number" },
                    "color": { "type": "string" },
                    "label": { "type": "string" }
                },
                "required": ["cx", "cy", "r"]
            }
        }),
        json!({
            "name": "draw_path",
            "description": "Draw a freehand stroke on screen.",
            "parameters": {
                "type": "object",
                "properties": {
                    "points": {
                        "type": "array",
                        "items": { "type": "array", "items": { "type": "number" } }
                    },
                    "color": { "type": "string" },
                    "thickness": { "type": "number" }
                },
                "required": ["points"]
            }
        }),
        json!({
            "name": "clear_annotations",
            "description": "Clear all drawings currently shown on screen.",
            "parameters": { "type": "object", "properties": {} }
        }),
        json!({
            "name": "show_message",
            "description": "Show a short status or reply message in the floating HUD card.",
            "parameters": {
                "type": "object",
                "properties": { "text": { "type": "string" } },
                "required": ["text"]
            }
        }),
        json!({
            "name": "finish",
            "description": "Finish the task and show the final answer to the user.",
            "parameters": {
                "type": "object",
                "properties": { "message": { "type": "string" } },
                "required": ["message"]
            }
        }),
    ];

    if computer_use {
        tools.extend([
            json!({
                "name": "mouse_move",
                "description": "Move the AI cursor indicator and virtual pointer to (x, y).",
                "parameters": {
                    "type": "object",
                    "properties": { "x": { "type": "number" }, "y": { "type": "number" } },
                    "required": ["x", "y"]
                }
            }),
            json!({
                "name": "mouse_click",
                "description": "Click using virtual pointer at (x, y) without stealing the user's cursor.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "x": { "type": "number" },
                        "y": { "type": "number" },
                        "button": { "type": "string", "enum": ["left", "right", "middle"] }
                    },
                    "required": ["x", "y"]
                }
            }),
            json!({
                "name": "mouse_double_click",
                "description": "Double-click at (x, y).",
                "parameters": {
                    "type": "object",
                    "properties": { "x": { "type": "number" }, "y": { "type": "number" } },
                    "required": ["x", "y"]
                }
            }),
            json!({
                "name": "mouse_drag",
                "description": "Drag with left button from (x1, y1) to (x2, y2).",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "x1": { "type": "number" },
                        "y1": { "type": "number" },
                        "x2": { "type": "number" },
                        "y2": { "type": "number" }
                    },
                    "required": ["x1", "y1", "x2", "y2"]
                }
            }),
            json!({
                "name": "mouse_scroll",
                "description": "Scroll vertically at (x, y). Positive dy scrolls down, negative scrolls up.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "x": { "type": "number" },
                        "y": { "type": "number" },
                        "dy": { "type": "number" }
                    },
                    "required": ["x", "y", "dy"]
                }
            }),
            json!({
                "name": "type_text",
                "description": "Type Unicode text (supports Russian and English) into the focused widget.",
                "parameters": {
                    "type": "object",
                    "properties": { "text": { "type": "string" } },
                    "required": ["text"]
                }
            }),
            json!({
                "name": "key_press",
                "description": "Press a key combo such as 'Enter', 'Ctrl+L', 'Alt+Tab', 'Super+Left'.",
                "parameters": {
                    "type": "object",
                    "properties": { "combo": { "type": "string" } },
                    "required": ["combo"]
                }
            }),
            json!({
                "name": "focus_window",
                "description": "Focus a window by ID or substring of title/app_id.",
                "parameters": {
                    "type": "object",
                    "properties": { "query": { "type": "string" } },
                    "required": ["query"]
                }
            }),
            json!({
                "name": "launch_app",
                "description": "Launch an installed desktop application by name or desktop ID.",
                "parameters": {
                    "type": "object",
                    "properties": { "name": { "type": "string" } },
                    "required": ["name"]
                }
            }),
        ]);
    }

    if allow_shell {
        tools.push(json!({
            "name": "shell_exec",
            "description": "Execute a shell command (only enabled explicitly by user).",
            "parameters": {
                "type": "object",
                "properties": { "command": { "type": "string" } },
                "required": ["command"]
            }
        }));
    }

    tools
}

pub fn build_system_prompt(
    screen_w: u32,
    screen_h: u32,
    extra_prompt: &str,
    cli_json_mode: bool,
) -> String {
    let lang_hint = match crate::i18n::current() {
        crate::i18n::Lang::Ru => "Отвечай пользователю кратко на русском языке.",
        crate::i18n::Lang::En => "Respond concisely in English.",
    };
    let mut base = format!(
        "You are Strawhat AI, a SkyDive-style desktop computer-use assistant running natively on Linux/Wayland.\n\
         Current screen coordinate space: {screen_w}x{screen_h} pixels (origin 0,0 at top-left).\n\
         You can see the screen, draw highlights/arrows/underlines/text directly on the overlay, show text messages on screen instead of TTS, and operate the virtual pointer/keyboard when requested.\n\
         Always prefer drawing concise visual indicators when explaining where something is, and finish every request by calling the `finish` tool with a brief summary.\n\
         {lang_hint}"
    );
    if !extra_prompt.trim().is_empty() {
        base.push_str("\n\nUser instructions:\n");
        base.push_str(extra_prompt.trim());
    }
    if cli_json_mode {
        base.push_str(
            "\n\nIMPORTANT: Respond ONLY with valid JSON matching:\n\
             {\"message\":\"optional brief status\",\"tool_calls\":[{\"name\":\"tool_name\",\"args\":{...}}]}\n\
             Use `finish` inside tool_calls when done.",
        );
    }
    base
}
