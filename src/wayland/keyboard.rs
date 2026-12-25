use crate::config::SwitcherHoldMod;
use kbvm::lookup::LookupTable;
use kbvm::xkb::diagnostic::{Diagnostic, DiagnosticHandler};
use kbvm::xkb::Context as XkbContext;
use kbvm::{syms, Components, GroupIndex, Keycode, ModifierMask};
use memmap2::MmapOptions;
use std::os::unix::io::OwnedFd;
use std::time::{Duration, Instant};

struct IgnoreDiag;

impl DiagnosticHandler for IgnoreDiag {
    fn handle(&mut self, _diag: Diagnostic) {}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyAction {
    Escape,
    Enter,
    Backspace,
    DeleteWord,
    ClearLine,
    SelectAll,
    Paste,
    Undo,
    Tab,
    ShiftTab,
    Grave,
    ShiftGrave,
    Left,
    Right,
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
    SuperTap,
    SuperReleased,
    AltReleased,
    CtrlReleased,
    ScreenshotRegion,
    ScreenshotOcr,
    CloseSelected,
    Char(String),
}

pub struct KeyboardState {
    context: XkbContext,
    lookup: Option<LookupTable>,
    components: Components,
    repeat_rate: i32,
    repeat_delay_ms: i32,
    held_repeat: Option<(u32, KeyAction, Instant)>,
    super_down_alone: bool,
}

impl KeyboardState {
    pub fn new() -> Self {
        Self {
            context: XkbContext::default(),
            lookup: None,
            components: Components::default(),
            repeat_rate: 25,
            repeat_delay_ms: 400,
            held_repeat: None,
            super_down_alone: false,
        }
    }

    pub fn on_keymap(&mut self, fd: OwnedFd, size: u32) {
        if size == 0 {
            return;
        }
        let len = size as usize;
        let Ok(mmap) = (unsafe { MmapOptions::new().len(len).map(&fd) }) else {
            return;
        };
        let mut bytes = &mmap[..];
        while let Some(&last) = bytes.last() {
            if last == 0 {
                bytes = &bytes[..bytes.len() - 1];
            } else {
                break;
            }
        }
        if let Ok(keymap) = self.context.keymap_from_bytes(IgnoreDiag, None, bytes) {
            self.lookup = Some(keymap.to_builder().build_lookup_table());
        }
    }

    pub fn on_modifiers(&mut self, depressed: u32, latched: u32, locked: u32, group: u32) {
        self.components.mods_pressed = ModifierMask(depressed);
        self.components.mods_latched = ModifierMask(latched);
        self.components.mods_locked = ModifierMask(locked);
        self.components.group_locked = GroupIndex(group);
        self.components.update_effective();
    }

    pub fn on_repeat_info(&mut self, rate: i32, delay_ms: i32) {
        self.repeat_rate = rate.max(0);
        self.repeat_delay_ms = delay_ms.max(50);
    }

    pub fn clear_held(&mut self) {
        self.held_repeat = None;
        self.super_down_alone = false;
    }

    pub fn is_hold_mod_down(&self, m: SwitcherHoldMod) -> bool {
        match m {
            SwitcherHoldMod::Alt => self.components.mods.contains(ModifierMask::ALT),
            SwitcherHoldMod::Super => self.components.mods.contains(ModifierMask::SUPER),
            SwitcherHoldMod::Ctrl => self.components.mods.contains(ModifierMask::CONTROL),
        }
    }

    pub fn record_shortcut(
        &mut self,
        evdev_code: u32,
        pressed: bool,
    ) -> Option<Result<String, ()>> {
        // Standalone Super tap
        if evdev_code == 125 || evdev_code == 126 {
            if pressed {
                self.super_down_alone = true;
                return None;
            } else if self.super_down_alone {
                self.super_down_alone = false;
                return Some(Ok("SUPER + Super_L".to_string()));
            }
            return None;
        }
        // Ignore other modifier keys pressed/released alone
        if matches!(evdev_code, 29 | 97 | 42 | 54 | 56 | 100) {
            if pressed {
                self.super_down_alone = false;
            }
            return None;
        }
        if !pressed {
            return None;
        }
        self.super_down_alone = false;
        if evdev_code == 1 {
            return Some(Err(()));
        }
        let key_name = evdev_to_shortcut_name(evdev_code).or_else(|| {
            let table = self.lookup.as_ref()?;
            let kc = Keycode::from_evdev(evdev_code);
            let mut lookup = table.lookup(self.components.group, ModifierMask(0), kc);
            lookup.set_ctrl_transform(false);
            for props in lookup {
                if let Some(ch) = props.char().or_else(|| props.keysym().char()) {
                    if ch.is_ascii_alphanumeric() {
                        return Some(ch.to_ascii_uppercase().to_string());
                    }
                }
            }
            None
        })?;
        let mut parts: Vec<&str> = Vec::new();
        if self.components.mods.contains(ModifierMask::SUPER) {
            parts.push("SUPER");
        }
        if self.components.mods.contains(ModifierMask::ALT) {
            parts.push("ALT");
        }
        if self.components.mods.contains(ModifierMask::CONTROL) {
            parts.push("CTRL");
        }
        if self.components.mods.contains(ModifierMask::SHIFT) {
            parts.push("SHIFT");
        }
        parts.push(&key_name);
        Some(Ok(parts.join(" + ")))
    }

    pub fn on_key(&mut self, evdev_code: u32, pressed: bool) -> Option<KeyAction> {
        // Track standalone Super (Meta) tap or release: 125 = KEY_LEFTMETA, 126 = KEY_RIGHTMETA
        if evdev_code == 125 || evdev_code == 126 {
            if pressed {
                self.super_down_alone = true;
                return None;
            } else if self.super_down_alone {
                self.super_down_alone = false;
                return Some(KeyAction::SuperTap);
            } else {
                return Some(KeyAction::SuperReleased);
            }
        }
        if !pressed && (evdev_code == 56 || evdev_code == 100) {
            return Some(KeyAction::AltReleased);
        }
        if !pressed && (evdev_code == 29 || evdev_code == 97) {
            return Some(KeyAction::CtrlReleased);
        }

        if !pressed {
            if let Some((held_code, _, _)) = &self.held_repeat {
                if *held_code == evdev_code {
                    self.held_repeat = None;
                }
            }
            return None;
        }

        // Another key was pressed while Super was held — cancel SuperTap
        self.super_down_alone = false;

        let action = self.translate_key(evdev_code)?;
        if self.repeat_rate > 0 && is_repeatable(&action) {
            let next = Instant::now() + Duration::from_millis(self.repeat_delay_ms as u64);
            self.held_repeat = Some((evdev_code, action.clone(), next));
        }
        Some(action)
    }

    pub fn next_repeat_deadline(&self) -> Option<Instant> {
        self.held_repeat.as_ref().map(|(_, _, t)| *t)
    }

    pub fn poll_repeat(&mut self) -> Option<KeyAction> {
        let now = Instant::now();
        let (_, action, deadline) = self.held_repeat.as_mut()?;
        if now >= *deadline {
            let interval_ms = (1000 / self.repeat_rate.max(1)).max(15) as u64;
            *deadline = now + Duration::from_millis(interval_ms);
            Some(action.clone())
        } else {
            None
        }
    }

    fn translate_key(&self, evdev_code: u32) -> Option<KeyAction> {
        let ctrl = self.components.mods.contains(ModifierMask::CONTROL);
        let alt = self.components.mods.contains(ModifierMask::ALT);
        let shift = self.components.mods.contains(ModifierMask::SHIFT);
        let logo = self.components.mods.contains(ModifierMask::SUPER);

        // Layout-independent close selected window (Super+Q / Alt+Q)
        if evdev_code == 16 && (logo || alt) && !ctrl {
            return Some(KeyAction::CloseSelected);
        }

        // Layout-independent same-app switcher (Super+~ / Alt+~ / Ё)
        if evdev_code == 41 && (logo || alt) && !ctrl {
            return Some(if shift {
                KeyAction::ShiftGrave
            } else {
                KeyAction::Grave
            });
        }

        // Layout-independent global screenshot hotkeys (Super+Shift+S / Super+Shift+T)
        if logo && shift && !ctrl {
            if evdev_code == 31 {
                return Some(KeyAction::ScreenshotRegion);
            }
            if evdev_code == 20 {
                return Some(KeyAction::ScreenshotOcr);
            }
        }

        // Layout-independent Ctrl+A/V/Z/U/W/C shortcuts (work identically in EN & RU layouts)
        if ctrl && !logo {
            match evdev_code {
                30 => return Some(KeyAction::SelectAll),
                47 => return Some(KeyAction::Paste),
                44 => return Some(KeyAction::Undo),
                22 => return Some(KeyAction::ClearLine),
                17 => return Some(KeyAction::DeleteWord),
                46 => return Some(KeyAction::Escape),
                _ => {}
            }
        }

        if let Some(table) = &self.lookup {
            let kc = Keycode::from_evdev(evdev_code);
            let mut lookup = table.lookup(self.components.group, self.components.mods, kc);
            lookup.set_ctrl_transform(false);
            for props in lookup {
                let sym = props.keysym();
                if sym == syms::Escape {
                    return Some(KeyAction::Escape);
                }
                if sym == syms::Return || sym == syms::KP_Enter {
                    return Some(KeyAction::Enter);
                }
                if sym == syms::BackSpace {
                    return Some(if ctrl {
                        KeyAction::DeleteWord
                    } else {
                        KeyAction::Backspace
                    });
                }
                if sym == syms::Tab {
                    return Some(if shift {
                        KeyAction::ShiftTab
                    } else {
                        KeyAction::Tab
                    });
                }
                if sym == syms::ISO_Left_Tab {
                    return Some(KeyAction::ShiftTab);
                }
                if sym == syms::Left {
                    return Some(KeyAction::Left);
                }
                if sym == syms::Right {
                    return Some(KeyAction::Right);
                }
                if sym == syms::Up {
                    return Some(KeyAction::Up);
                }
                if sym == syms::Down {
                    return Some(KeyAction::Down);
                }
                if sym == syms::Page_Up {
                    return Some(KeyAction::PageUp);
                }
                if sym == syms::Page_Down {
                    return Some(KeyAction::PageDown);
                }
                if sym == syms::Home {
                    return Some(KeyAction::Home);
                }
                if sym == syms::End {
                    return Some(KeyAction::End);
                }
                if ctrl {
                    if let Some(ch) = props.char().or_else(|| sym.char()) {
                        let lower = ch.to_ascii_lowercase();
                        if lower == 'a' {
                            return Some(KeyAction::SelectAll);
                        }
                        if lower == 'u' {
                            return Some(KeyAction::ClearLine);
                        }
                        if lower == 'w' {
                            return Some(KeyAction::DeleteWord);
                        }
                        if lower == 'z' {
                            return Some(KeyAction::Undo);
                        }
                        if lower == 'c' {
                            return Some(KeyAction::Escape);
                        }
                    }
                    return None;
                }
                if let Some(ch) = props.char().or_else(|| sym.char()) {
                    if !ch.is_control() {
                        return Some(KeyAction::Char(ch.to_string()));
                    }
                }
            }
            return None;
        }

        // Minimal fallback if compositor never delivered a keymap.
        match evdev_code {
            1 => Some(KeyAction::Escape),
            28 | 96 => Some(KeyAction::Enter),
            14 => Some(KeyAction::Backspace),
            15 => Some(if shift {
                KeyAction::ShiftTab
            } else {
                KeyAction::Tab
            }),
            105 => Some(KeyAction::Left),
            106 => Some(KeyAction::Right),
            103 => Some(KeyAction::Up),
            108 => Some(KeyAction::Down),
            _ => None,
        }
    }
}

fn evdev_to_shortcut_name(code: u32) -> Option<String> {
    let s = match code {
        2 => "1",
        3 => "2",
        4 => "3",
        5 => "4",
        6 => "5",
        7 => "6",
        8 => "7",
        9 => "8",
        10 => "9",
        11 => "0",
        12 => "Minus",
        13 => "Equal",
        14 => "BackSpace",
        15 => "Tab",
        16 => "Q",
        17 => "W",
        18 => "E",
        19 => "R",
        20 => "T",
        21 => "Y",
        22 => "U",
        23 => "I",
        24 => "O",
        25 => "P",
        26 => "BracketLeft",
        27 => "BracketRight",
        28 | 96 => "Return",
        30 => "A",
        31 => "S",
        32 => "D",
        33 => "F",
        34 => "G",
        35 => "H",
        36 => "J",
        37 => "K",
        38 => "L",
        39 => "Semicolon",
        40 => "Apostrophe",
        41 => "Grave",
        43 => "Backslash",
        44 => "Z",
        45 => "X",
        46 => "C",
        47 => "V",
        48 => "B",
        49 => "N",
        50 => "M",
        51 => "Comma",
        52 => "Period",
        53 => "Slash",
        57 => "Space",
        59 => "F1",
        60 => "F2",
        61 => "F3",
        62 => "F4",
        63 => "F5",
        64 => "F6",
        65 => "F7",
        66 => "F8",
        67 => "F9",
        68 => "F10",
        87 => "F11",
        88 => "F12",
        102 => "Home",
        103 => "Up",
        104 => "Page_Up",
        105 => "Left",
        106 => "Right",
        107 => "End",
        108 => "Down",
        109 => "Page_Down",
        111 => "Delete",
        _ => return None,
    };
    Some(s.to_string())
}

fn is_repeatable(action: &KeyAction) -> bool {
    matches!(
        action,
        KeyAction::Backspace
            | KeyAction::DeleteWord
            | KeyAction::Left
            | KeyAction::Right
            | KeyAction::Up
            | KeyAction::Down
            | KeyAction::PageUp
            | KeyAction::PageDown
            | KeyAction::Char(_)
    )
}
