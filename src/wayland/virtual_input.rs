use std::fs::File;
use std::io::Write;
use std::os::fd::AsFd;
use std::time::{SystemTime, UNIX_EPOCH};
use wayland_client::protocol::wl_pointer::ButtonState;
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::QueueHandle;
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1, zwp_virtual_keyboard_v1,
};
use wayland_protocols_wlr::virtual_pointer::v1::client::{
    zwlr_virtual_pointer_manager_v1, zwlr_virtual_pointer_v1,
};

// Linux evdev button codes
pub const BTN_LEFT: u32 = 272;
pub const BTN_RIGHT: u32 = 273;
pub const BTN_MIDDLE: u32 = 274;

// Minimal standard US XKB keymap uploaded once to zwp_virtual_keyboard_v1.
const MINIMAL_US_KEYMAP: &str = r#"xkb_keymap {
xkb_keycodes "evdev_minimal" {
    minimum = 8;
    maximum = 255;
    <ESC>  = 9;
    <AE01> = 10; <AE02> = 11; <AE03> = 12; <AE04> = 13; <AE05> = 14;
    <AE06> = 15; <AE07> = 16; <AE08> = 17; <AE09> = 18; <AE10> = 19;
    <AE11> = 20; <AE12> = 21; <BKSP> = 22;
    <TAB>  = 23;
    <AD01> = 24; <AD02> = 25; <AD03> = 26; <AD04> = 27; <AD05> = 28;
    <AD06> = 29; <AD07> = 30; <AD08> = 31; <AD09> = 32; <AD10> = 33;
    <AD11> = 34; <AD12> = 35; <RTRN> = 36;
    <LCTL> = 37;
    <AC01> = 38; <AC02> = 39; <AC03> = 40; <AC04> = 41; <AC05> = 42;
    <AC06> = 43; <AC07> = 44; <AC08> = 45; <AC09> = 46; <AC10> = 47;
    <AC11> = 48; <TLDE> = 49; <LFSH> = 50; <BKSL> = 51;
    <AB01> = 52; <AB02> = 53; <AB03> = 54; <AB04> = 55; <AB05> = 56;
    <AB06> = 57; <AB07> = 58; <AB08> = 59; <AB09> = 60; <AB10> = 61;
    <RTSH> = 62; <LALT> = 64; <SPCE> = 65; <CAPS> = 66;
    <FK01> = 67; <FK02> = 68; <FK03> = 69; <FK04> = 70; <FK05> = 71;
    <FK06> = 72; <FK07> = 73; <FK08> = 74; <FK09> = 75; <FK10> = 76;
    <FK11> = 95; <FK12> = 96;
    <RCTL> = 105; <RALT> = 108;
    <HOME> = 110; <UP> = 111; <PGUP> = 112; <LEFT> = 113; <RGHT> = 114;
    <END> = 115; <DOWN> = 116; <PGDN> = 117; <INS> = 118; <DELE> = 119;
    <LWIN> = 133; <RWIN> = 134;
};
xkb_types "complete" {
    virtual_modifiers NumLock,Alt,LevelThree,Super;
    type "ONE_LEVEL" { modifiers = none; level_name[Level1] = "Any"; };
    type "TWO_LEVEL" { modifiers = Shift; map[Shift] = Level2; level_name[Level1] = "Base"; level_name[Level2] = "Shift"; };
    type "ALPHABETIC" { modifiers = Shift+Lock; map[Shift] = Level2; map[Lock] = Level2; level_name[Level1] = "Base"; level_name[Level2] = "Caps"; };
};
xkb_compatibility "complete" {
    interpret Shift_L+AnyOf(all) { action = SetMods(modifiers=Shift,clearLocks); };
    interpret Shift_R+AnyOf(all) { action = SetMods(modifiers=Shift,clearLocks); };
    interpret Control_L+AnyOf(all) { action = SetMods(modifiers=Control,clearLocks); };
    interpret Control_R+AnyOf(all) { action = SetMods(modifiers=Control,clearLocks); };
    interpret Alt_L+AnyOf(all) { action = SetMods(modifiers=Mod1,clearLocks); };
    interpret Alt_R+AnyOf(all) { action = SetMods(modifiers=Mod1,clearLocks); };
    interpret Super_L+AnyOf(all) { action = SetMods(modifiers=Mod4,clearLocks); };
    interpret Super_R+AnyOf(all) { action = SetMods(modifiers=Mod4,clearLocks); };
    interpret Caps_Lock { action = LockMods(modifiers=Lock); };
    interpret Any { action = NoAction(); };
};
xkb_symbols "pc_us" {
    key <ESC>  { [ Escape ] };
    key <AE01> { [ 1, exclam ] };       key <AE02> { [ 2, at ] };
    key <AE03> { [ 3, numbersign ] };   key <AE04> { [ 4, dollar ] };
    key <AE05> { [ 5, percent ] };      key <AE06> { [ 6, asciicircum ] };
    key <AE07> { [ 7, ampersand ] };    key <AE08> { [ 8, asterisk ] };
    key <AE09> { [ 9, parenleft ] };    key <AE10> { [ 0, parenright ] };
    key <AE11> { [ minus, underscore ] }; key <AE12> { [ equal, plus ] };
    key <BKSP> { [ BackSpace ] };       key <TAB>  { [ Tab ] };
    key <AD01> { [ q, Q ] }; key <AD02> { [ w, W ] }; key <AD03> { [ e, E ] };
    key <AD04> { [ r, R ] }; key <AD05> { [ t, T ] }; key <AD06> { [ y, Y ] };
    key <AD07> { [ u, U ] }; key <AD08> { [ i, I ] }; key <AD09> { [ o, O ] };
    key <AD10> { [ p, P ] };
    key <AD11> { [ bracketleft, braceleft ] }; key <AD12> { [ bracketright, braceright ] };
    key <RTRN> { [ Return ] };
    key <LCTL> { [ Control_L ] };
    key <AC01> { [ a, A ] }; key <AC02> { [ s, S ] }; key <AC03> { [ d, D ] };
    key <AC04> { [ f, F ] }; key <AC05> { [ g, G ] }; key <AC06> { [ h, H ] };
    key <AC07> { [ j, J ] }; key <AC08> { [ k, K ] }; key <AC09> { [ l, L ] };
    key <AC10> { [ semicolon, colon ] }; key <AC11> { [ apostrophe, quotedbl ] };
    key <TLDE> { [ grave, asciitilde ] };
    key <LFSH> { [ Shift_L ] }; key <BKSL> { [ backslash, bar ] };
    key <AB01> { [ z, Z ] }; key <AB02> { [ x, X ] }; key <AB03> { [ c, C ] };
    key <AB04> { [ v, V ] }; key <AB05> { [ b, B ] }; key <AB06> { [ n, N ] };
    key <AB07> { [ m, M ] };
    key <AB08> { [ comma, less ] }; key <AB09> { [ period, greater ] };
    key <AB10> { [ slash, question ] };
    key <RTSH> { [ Shift_R ] }; key <LALT> { [ Alt_L ] }; key <SPCE> { [ space ] };
    key <CAPS> { [ Caps_Lock ] };
    key <FK01> { [ F1 ] }; key <FK02> { [ F2 ] }; key <FK03> { [ F3 ] };
    key <FK04> { [ F4 ] }; key <FK05> { [ F5 ] }; key <FK06> { [ F6 ] };
    key <FK07> { [ F7 ] }; key <FK08> { [ F8 ] }; key <FK09> { [ F9 ] };
    key <FK10> { [ F10 ] }; key <FK11> { [ F11 ] }; key <FK12> { [ F12 ] };
    key <RCTL> { [ Control_R ] }; key <RALT> { [ Alt_R ] };
    key <HOME> { [ Home ] }; key <UP> { [ Up ] }; key <PGUP> { [ Prior ] };
    key <LEFT> { [ Left ] }; key <RGHT> { [ Right ] }; key <END> { [ End ] };
    key <DOWN> { [ Down ] }; key <PGDN> { [ Next ] }; key <INS> { [ Insert ] };
    key <DELE> { [ Delete ] };
    key <LWIN> { [ Super_L ] }; key <RWIN> { [ Super_R ] };
    modifier_map Shift { <LFSH>, <RTSH> };
    modifier_map Lock { <CAPS> };
    modifier_map Control { <LCTL>, <RCTL> };
    modifier_map Mod1 { <LALT>, <RALT> };
    modifier_map Mod4 { <LWIN>, <RWIN> };
};
};
"#;

pub fn now_ms() -> u32 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| (d.as_millis() & 0xFFFF_FFFF) as u32)
        .unwrap_or(0)
}

pub struct VirtualInput {
    pub pointer: Option<zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1>,
    pub keyboard: Option<zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1>,
    keymap_uploaded: bool,
}

impl VirtualInput {
    pub fn new() -> Self {
        Self {
            pointer: None,
            keyboard: None,
            keymap_uploaded: false,
        }
    }

    pub fn ensure_wayland<D>(
        &mut self,
        vp_mgr: Option<&zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1>,
        vk_mgr: Option<&zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1>,
        seat: Option<&WlSeat>,
        qh: &QueueHandle<D>,
    ) where
        D: wayland_client::Dispatch<zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1, ()>
            + wayland_client::Dispatch<zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1, ()>
            + 'static,
    {
        if self.pointer.is_none() {
            if let Some(mgr) = vp_mgr {
                self.pointer = Some(mgr.create_virtual_pointer(seat, qh, ()));
            }
        }
        if self.keyboard.is_none() {
            if let (Some(mgr), Some(s)) = (vk_mgr, seat) {
                let kb = mgr.create_virtual_keyboard(s, qh, ());
                self.keyboard = Some(kb);
                self.keymap_uploaded = false;
            }
        }
        if let Some(kb) = &self.keyboard {
            if !self.keymap_uploaded {
                let bytes = MINIMAL_US_KEYMAP.as_bytes();
                let size = bytes.len() + 1;
                if let Ok(fd) =
                    rustix::fs::memfd_create(c"strawhat-vk-keymap", rustix::fs::MemfdFlags::CLOEXEC)
                {
                    if rustix::fs::ftruncate(&fd, size as u64).is_ok() {
                        let mut file = File::from(fd);
                        if file.write_all(bytes).is_ok() && file.write_all(&[0]).is_ok() {
                            kb.keymap(
                                wayland_client::protocol::wl_keyboard::KeymapFormat::XkbV1.into(),
                                file.as_fd(),
                                size as u32,
                            );
                            self.keymap_uploaded = true;
                        }
                    }
                }
            }
        }
    }

    pub fn backend_name(&self) -> &'static str {
        match (self.pointer.is_some(), self.keyboard.is_some()) {
            (true, true) => "wlr-virtual-input",
            (true, false) => "wlr-virtual-pointer",
            (false, true) => "zwp-virtual-keyboard",
            (false, false) => "unavailable",
        }
    }

    pub fn move_abs(&self, x: i32, y: i32, extent_w: u32, extent_h: u32) -> Result<(), String> {
        let ptr = self
            .pointer
            .as_ref()
            .ok_or("virtual pointer protocol unavailable")?;
        let ew = extent_w.max(1);
        let eh = extent_h.max(1);
        let cx = x.clamp(0, ew.saturating_sub(1) as i32) as u32;
        let cy = y.clamp(0, eh.saturating_sub(1) as i32) as u32;
        ptr.motion_absolute(now_ms(), cx, cy, ew, eh);
        ptr.frame();
        Ok(())
    }

    pub fn pointer_button(&self, button: u32, pressed: bool) -> Result<(), String> {
        let ptr = self
            .pointer
            .as_ref()
            .ok_or("virtual pointer protocol unavailable")?;
        let state = if pressed {
            ButtonState::Pressed
        } else {
            ButtonState::Released
        };
        ptr.button(now_ms(), button, state);
        ptr.frame();
        Ok(())
    }

    pub fn click_at(
        &self,
        x: i32,
        y: i32,
        extent_w: u32,
        extent_h: u32,
        button: u32,
        restore_to: Option<(i32, i32)>,
    ) -> Result<(), String> {
        self.move_abs(x, y, extent_w, extent_h)?;
        std::thread::sleep(std::time::Duration::from_millis(12));
        self.pointer_button(button, true)?;
        std::thread::sleep(std::time::Duration::from_millis(18));
        self.pointer_button(button, false)?;
        if let Some((rx, ry)) = restore_to {
            std::thread::sleep(std::time::Duration::from_millis(10));
            let _ = self.move_abs(rx, ry, extent_w, extent_h);
        }
        Ok(())
    }

    pub fn double_click_at(
        &self,
        x: i32,
        y: i32,
        extent_w: u32,
        extent_h: u32,
        restore_to: Option<(i32, i32)>,
    ) -> Result<(), String> {
        self.move_abs(x, y, extent_w, extent_h)?;
        for _ in 0..2 {
            self.pointer_button(BTN_LEFT, true)?;
            std::thread::sleep(std::time::Duration::from_millis(14));
            self.pointer_button(BTN_LEFT, false)?;
            std::thread::sleep(std::time::Duration::from_millis(45));
        }
        if let Some((rx, ry)) = restore_to {
            let _ = self.move_abs(rx, ry, extent_w, extent_h);
        }
        Ok(())
    }

    pub fn scroll_at(
        &self,
        x: i32,
        y: i32,
        extent_w: u32,
        extent_h: u32,
        dy: f64,
        restore_to: Option<(i32, i32)>,
    ) -> Result<(), String> {
        let ptr = self
            .pointer
            .as_ref()
            .ok_or("virtual pointer protocol unavailable")?;
        self.move_abs(x, y, extent_w, extent_h)?;
        let steps = (dy.abs().ceil() as i32).clamp(1, 20);
        let sign = if dy >= 0.0 { 1.0 } else { -1.0 };
        for _ in 0..steps {
            ptr.axis(
                now_ms(),
                wayland_client::protocol::wl_pointer::Axis::VerticalScroll,
                sign * 15.0,
            );
            ptr.frame();
        }
        if let Some((rx, ry)) = restore_to {
            let _ = self.move_abs(rx, ry, extent_w, extent_h);
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn drag(
        &self,
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        extent_w: u32,
        extent_h: u32,
        restore_to: Option<(i32, i32)>,
    ) -> Result<(), String> {
        self.move_abs(x1, y1, extent_w, extent_h)?;
        std::thread::sleep(std::time::Duration::from_millis(16));
        self.pointer_button(BTN_LEFT, true)?;
        let steps = 12;
        for i in 1..=steps {
            let t = i as f32 / steps as f32;
            let ix = (x1 as f32 + (x2 - x1) as f32 * t).round() as i32;
            let iy = (y1 as f32 + (y2 - y1) as f32 * t).round() as i32;
            self.move_abs(ix, iy, extent_w, extent_h)?;
            std::thread::sleep(std::time::Duration::from_millis(8));
        }
        self.pointer_button(BTN_LEFT, false)?;
        if let Some((rx, ry)) = restore_to {
            let _ = self.move_abs(rx, ry, extent_w, extent_h);
        }
        Ok(())
    }

    pub fn key_combo(&self, combo: &str) -> Result<(), String> {
        let kb = self
            .keyboard
            .as_ref()
            .ok_or("virtual keyboard protocol unavailable")?;
        let (mods, key_code) = parse_key_combo(combo)?;
        // XKB modifier bits: Shift=1, Ctrl=4, Alt=8, Super=64
        if mods != 0 {
            kb.modifiers(mods, 0, 0, 0);
        }
        kb.key(now_ms(), key_code, 1);
        std::thread::sleep(std::time::Duration::from_millis(14));
        kb.key(now_ms(), key_code, 0);
        if mods != 0 {
            kb.modifiers(0, 0, 0, 0);
        }
        Ok(())
    }

    pub fn type_ascii(&self, text: &str) -> Result<(), String> {
        let kb = self
            .keyboard
            .as_ref()
            .ok_or("virtual keyboard protocol unavailable")?;
        for ch in text.chars() {
            let Some((shift, code)) = ascii_to_evdev(ch) else {
                continue;
            };
            if shift {
                kb.modifiers(1, 0, 0, 0);
            }
            kb.key(now_ms(), code, 1);
            kb.key(now_ms(), code, 0);
            if shift {
                kb.modifiers(0, 0, 0, 0);
            }
            std::thread::sleep(std::time::Duration::from_millis(4));
        }
        Ok(())
    }

    #[allow(dead_code)]
    pub fn destroy(&mut self) {
        if let Some(p) = self.pointer.take() {
            p.destroy();
        }
        if let Some(k) = self.keyboard.take() {
            k.destroy();
        }
        self.keymap_uploaded = false;
    }
}

pub fn parse_button(name: &str) -> u32 {
    match name.trim().to_ascii_lowercase().as_str() {
        "right" | "rmb" | "2" => BTN_RIGHT,
        "middle" | "mmb" | "3" => BTN_MIDDLE,
        _ => BTN_LEFT,
    }
}

pub fn parse_key_combo(combo: &str) -> Result<(u32, u32), String> {
    let mut mods = 0u32;
    let mut key: Option<u32> = None;
    for raw in combo.split('+') {
        let tok = raw.trim();
        if tok.is_empty() {
            continue;
        }
        match tok.to_ascii_uppercase().as_str() {
            "SHIFT" => mods |= 1,
            "CTRL" | "CONTROL" => mods |= 4,
            "ALT" | "META" | "MOD1" => mods |= 8,
            "SUPER" | "WIN" | "MOD4" => mods |= 64,
            other => {
                key = Some(name_to_evdev(other).ok_or_else(|| format!("unknown key '{tok}'"))?);
            }
        }
    }
    let code = key.ok_or_else(|| format!("no key found in combo '{combo}'"))?;
    Ok((mods, code))
}

fn name_to_evdev(upper: &str) -> Option<u32> {
    if upper.len() == 1 {
        let c = upper.chars().next()?.to_ascii_lowercase();
        return ascii_to_evdev(c).map(|(_, code)| code);
    }
    let code = match upper {
        "ESC" | "ESCAPE" => 1,
        "BKSP" | "BACKSPACE" => 14,
        "TAB" => 15,
        "ENTER" | "RETURN" => 28,
        "SPACE" => 57,
        "GRAVE" | "TILDE" => 41,
        "MINUS" => 12,
        "EQUAL" | "PLUS" => 13,
        "COMMA" => 51,
        "PERIOD" | "DOT" => 52,
        "SLASH" => 53,
        "BACKSLASH" => 43,
        "SEMICOLON" => 39,
        "APOSTROPHE" => 40,
        "F1" => 59,
        "F2" => 60,
        "F3" => 61,
        "F4" => 62,
        "F5" => 63,
        "F6" => 64,
        "F7" => 65,
        "F8" => 66,
        "F9" => 67,
        "F10" => 68,
        "F11" => 87,
        "F12" => 88,
        "HOME" => 102,
        "UP" => 103,
        "PAGEUP" | "PAGE_UP" | "PGUP" => 104,
        "LEFT" => 105,
        "RIGHT" => 106,
        "END" => 107,
        "DOWN" => 108,
        "PAGEDOWN" | "PAGE_DOWN" | "PGDN" => 109,
        "INSERT" | "INS" => 110,
        "DELETE" | "DEL" => 111,
        _ => return None,
    };
    Some(code)
}

fn ascii_to_evdev(ch: char) -> Option<(bool, u32)> {
    let shift = ch.is_ascii_uppercase();
    let pair = match ch.to_ascii_lowercase() {
        '1' => (false, 2),
        '!' => (true, 2),
        '2' => (false, 3),
        '@' => (true, 3),
        '3' => (false, 4),
        '#' => (true, 4),
        '4' => (false, 5),
        '$' => (true, 5),
        '5' => (false, 6),
        '%' => (true, 6),
        '6' => (false, 7),
        '^' => (true, 7),
        '7' => (false, 8),
        '&' => (true, 8),
        '8' => (false, 9),
        '*' => (true, 9),
        '9' => (false, 10),
        '(' => (true, 10),
        '0' => (false, 11),
        ')' => (true, 11),
        '-' => (false, 12),
        '_' => (true, 12),
        '=' => (false, 13),
        '+' => (true, 13),
        '\n' | '\r' => (false, 28),
        '\t' => (false, 15),
        ' ' => (false, 57),
        'q' => (shift, 16),
        'w' => (shift, 17),
        'e' => (shift, 18),
        'r' => (shift, 19),
        't' => (shift, 20),
        'y' => (shift, 21),
        'u' => (shift, 22),
        'i' => (shift, 23),
        'o' => (shift, 24),
        'p' => (shift, 25),
        '[' => (false, 26),
        '{' => (true, 26),
        ']' => (false, 27),
        '}' => (true, 27),
        'a' => (shift, 30),
        's' => (shift, 31),
        'd' => (shift, 32),
        'f' => (shift, 33),
        'g' => (shift, 34),
        'h' => (shift, 35),
        'j' => (shift, 36),
        'k' => (shift, 37),
        'l' => (shift, 38),
        ';' => (false, 39),
        ':' => (true, 39),
        '\'' => (false, 40),
        '"' => (true, 40),
        '`' => (false, 41),
        '~' => (true, 41),
        '\\' => (false, 43),
        '|' => (true, 43),
        'z' => (shift, 44),
        'x' => (shift, 45),
        'c' => (shift, 46),
        'v' => (shift, 47),
        'b' => (shift, 48),
        'n' => (shift, 49),
        'm' => (shift, 50),
        ',' => (false, 51),
        '<' => (true, 51),
        '.' => (false, 52),
        '>' => (true, 52),
        '/' => (false, 53),
        '?' => (true, 53),
        _ => return None,
    };
    Some(pair)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_key_combos_and_ascii_codes() {
        assert_eq!(parse_key_combo("Ctrl+Shift+V").unwrap(), (5, 47));
        assert_eq!(parse_key_combo("Super+Enter").unwrap(), (64, 28));
        assert_eq!(parse_key_combo("Alt+Tab").unwrap(), (8, 15));
        assert_eq!(ascii_to_evdev('A'), Some((true, 30)));
        assert_eq!(ascii_to_evdev('a'), Some((false, 30)));
    }
}
