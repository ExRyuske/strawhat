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
    Undo,
    Tab,
    ShiftTab,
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
    ScreenshotRegion,
    ScreenshotOcr,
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

    pub fn is_super_down(&self) -> bool {
        self.components.mods.contains(ModifierMask::SUPER)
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
        let shift = self.components.mods.contains(ModifierMask::SHIFT);
        let logo = self.components.mods.contains(ModifierMask::SUPER);

        // Layout-independent global screenshot hotkeys (Super+Shift+S / Super+Shift+T)
        if logo && shift && !ctrl {
            if evdev_code == 31 {
                return Some(KeyAction::ScreenshotRegion);
            }
            if evdev_code == 20 {
                return Some(KeyAction::ScreenshotOcr);
            }
        }

        // Layout-independent Ctrl+A/Z/U/W/C shortcuts (work identically in EN & RU layouts)
        if ctrl && !logo {
            match evdev_code {
                30 => return Some(KeyAction::SelectAll),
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
