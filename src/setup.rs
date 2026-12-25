use crate::config::{home_dir, Config, ShortcutsConfig};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetCompositor {
    HyprlandLua,
    HyprlandConf,
    Sway,
    Niri,
    Kde,
    Gnome,
}

impl TargetCompositor {
    pub fn parse(s: &str) -> Result<Option<Self>, String> {
        match s.to_lowercase().as_str() {
            "auto" => Ok(None),
            "hyprland-lua" | "hypr-lua" => Ok(Some(Self::HyprlandLua)),
            "hyprland-conf" | "hyprland" | "hypr" => Ok(Some(Self::HyprlandConf)),
            "sway" => Ok(Some(Self::Sway)),
            "niri" => Ok(Some(Self::Niri)),
            "kde" | "plasma" => Ok(Some(Self::Kde)),
            "gnome" => Ok(Some(Self::Gnome)),
            other => Err(format!(
                "unknown compositor '{other}' (expected: auto, hyprland-lua, hyprland-conf, sway, niri, kde, gnome)"
            )),
        }
    }

    pub fn detect() -> Self {
        let cfg = config_home();
        if cfg.join("hypr/hyprland.lua").is_file() {
            return Self::HyprlandLua;
        }
        if cfg.join("hypr/hyprland.conf").is_file()
            || env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some()
        {
            return Self::HyprlandConf;
        }
        if env::var_os("SWAYSOCK").is_some() || cfg.join("sway/config").is_file() {
            return Self::Sway;
        }
        if env::var_os("NIRI_SOCKET").is_some() || cfg.join("niri/config.kdl").is_file() {
            return Self::Niri;
        }
        let desktop = env::var("XDG_CURRENT_DESKTOP")
            .unwrap_or_default()
            .to_lowercase();
        if desktop.contains("kde") || desktop.contains("plasma") {
            return Self::Kde;
        }
        if desktop.contains("gnome") {
            return Self::Gnome;
        }
        Self::HyprlandLua
    }
}

fn config_home() -> PathBuf {
    env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".config"))
}

pub fn resolved_bin_path() -> String {
    if let Ok(exe) = env::current_exe() {
        let canon = fs::canonicalize(&exe).unwrap_or(exe);
        let s = canon.to_string_lossy().to_string();
        if s == "/usr/bin/strawhat" || s == "/usr/local/bin/strawhat" {
            return "strawhat".to_string();
        }
        return s;
    }
    "strawhat".to_string()
}

pub fn render_hyprland_lua(bin: &str, floating_mode: bool, config: &Config) -> String {
    let shortcuts = &config.shortcuts;
    let bin_esc = bin.replace('\\', "\\\\").replace('"', "\\\"");
    let pal = crate::ui::theme::detect_palette(config.follow_system_theme);
    let hb_bar = crate::ui::theme::rgb_hex(pal.surface);
    let hb_text = crate::ui::theme::rgb_hex(pal.text);
    let hb_btn = crate::ui::theme::rgb_hex(pal.surface_hover);
    let hb_danger = crate::ui::theme::rgb_hex(pal.danger);
    let hb_danger_fg = crate::ui::theme::rgb_hex(pal.danger_fg);

    let sc_overview = ShortcutsConfig::format_hypr_lua(&shortcuts.overview);
    let (_, ov_key) = ShortcutsConfig::split_mods_key(&shortcuts.overview);
    let ov_opts = if ov_key == "Super_L" || ov_key == "Super_R" {
        ", { release = true }"
    } else {
        ""
    };
    let sc_sw_next = ShortcutsConfig::format_hypr_lua(&shortcuts.switcher_next);
    let sc_sw_prev = ShortcutsConfig::format_hypr_lua(&shortcuts.switcher_prev);
    let sc_app_sw_next = ShortcutsConfig::format_hypr_lua(&shortcuts.app_switcher_next);
    let sc_app_sw_prev = ShortcutsConfig::format_hypr_lua(&shortcuts.app_switcher_prev);
    let sc_ai = ShortcutsConfig::format_hypr_lua(&shortcuts.ai_assistant);
    let sc_ss = ShortcutsConfig::format_hypr_lua(&shortcuts.screenshot_region);
    let sc_ocr = ShortcutsConfig::format_hypr_lua(&shortcuts.screenshot_ocr);
    let sc_close = ShortcutsConfig::format_hypr_lua(&shortcuts.close_window);
    let sc_left = ShortcutsConfig::format_hypr_lua(&shortcuts.snap_left);
    let sc_right = ShortcutsConfig::format_hypr_lua(&shortcuts.snap_right);
    let sc_max = ShortcutsConfig::format_hypr_lua(&shortcuts.maximize);
    let sc_min = ShortcutsConfig::format_hypr_lua(&shortcuts.minimize_or_restore);

    let custom_skip: Vec<String> = config
        .csd_skip_classes
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .map(|s| escape_lua_regex(&s))
        .collect();
    let skip_rule = if custom_skip.is_empty() {
        String::new()
    } else {
        let pat = format!("^({})$", custom_skip.join("|"));
        format!(
            "\n    hl.window_rule({{\n        name = \"strawhat-hyprbars-skip-csd\",\n        match = {{ class = \"{pat}\" }},\n        [\"hyprbars:no_bar\"] = true,\n    }})"
        )
    };

    let hyprbars_block = if config.window_titlebar {
        format!(
            r#"-- 6. Native compositor titlebars (hyprbars) embedded inside non-CSD windows
local hyprbars_so = os.getenv("HOME") .. "/.local/lib/strawhat/hyprbars.so"
local f_hb = io.open(hyprbars_so, "r")
if f_hb then
    f_hb:close()
    pcall(hl.plugin.load, hyprbars_so)
end
if hl.plugin and hl.plugin.hyprbars then
    hl.config({{
        plugin = {{
            hyprbars = {{
                enabled = true,
                bar_height = 28,
                bar_color = "rgb({hb_bar})",
                col = {{ text = "rgb({hb_text})" }},
                bar_text_size = 11,
                bar_text_font = "DejaVu Sans",
                bar_text_align = "left",
                bar_part_of_window = true,
                bar_precedence_over_border = true,
                bar_buttons_alignment = "right",
                bar_padding = 10,
                bar_button_padding = 6,
                on_double_click = strawhat_bin .. " window maximize-id %WIN%",
            }},
        }},
    }})
    hl.plugin.hyprbars.add_button({{
        bg_color = "rgb({hb_danger})",
        fg_color = "rgb({hb_danger_fg})",
        size = 18,
        icon = "×",
        action = strawhat_bin .. " window close-id %WIN%",
    }})
    hl.plugin.hyprbars.add_button({{
        bg_color = "rgb({hb_btn})",
        fg_color = "rgb({hb_text})",
        size = 18,
        icon = "□",
        action = strawhat_bin .. " window maximize-id %WIN%",
    }})
    hl.plugin.hyprbars.add_button({{
        bg_color = "rgb({hb_btn})",
        fg_color = "rgb({hb_text})",
        size = 18,
        icon = "−",
        action = strawhat_bin .. " window minimize-id %WIN%",
    }}){skip_rule}
end"#
        )
    } else {
        r#"if hl.plugin and hl.plugin.hyprbars then
    hl.config({
        plugin = {
            hyprbars = {
                enabled = false,
            },
        },
    })
end"#
            .to_string()
    };

    let window_mgmt = if floating_mode {
        format!(
            r#"
-- 5. Windows-style non-tiling floating window management
hl.unbind("SUPER + Left")
hl.unbind("SUPER + Right")
hl.unbind("SUPER + Up")
hl.unbind("SUPER + Down")
hl.unbind("{sc_left}")
hl.unbind("{sc_right}")
hl.unbind("{sc_max}")
hl.unbind("{sc_min}")

hl.config({{
    general = {{
        resize_on_border = true,
        extend_border_grab_area = 12,
        snap = {{
            enabled = true,
            window_gap = 10,
            monitor_gap = 10,
            border_overlap = false,
            respect_gaps = true,
        }},
    }},
    input = {{
        follow_mouse = 2,
        float_switch_override_focus = 1,
        mouse_refocus = true,
    }},
    misc = {{
        new_float_force_onscreen = true,
        on_focus_under_fullscreen = 2,
    }},
}})

hl.window_rule({{
    name = "strawhat-float-default",
    match = {{ class = "^.+$" }},
    float = true,
}})

-- Windows Aero Snap, Maximize / Restore / Minimize
hl.bind("{sc_left}",  hl.dsp.exec_cmd(strawhat_bin .. " window snap-left"))
hl.bind("{sc_right}", hl.dsp.exec_cmd(strawhat_bin .. " window snap-right"))
hl.bind("{sc_max}",   hl.dsp.exec_cmd(strawhat_bin .. " window maximize"))
hl.bind("{sc_min}",   hl.dsp.exec_cmd(strawhat_bin .. " window restore-or-minimize"))

-- Snap floating window to screen edge/corner when finishing SUPER + LMB drag
hl.bind("SUPER + mouse:272", hl.dsp.exec_cmd(strawhat_bin .. " window snap-at-cursor"), {{ release = true, non_consuming = true }})

-- Native minimize button hook (GTK/Firefox/Brave/Qt CSD)
hl.on("window.minimize", function(win)
    if win and win.address then
        hl.exec_cmd(strawhat_bin .. " window minimize-id " .. win.address)
    end
end)

{hyprbars_block}
"#
        )
    } else {
        r#"hl.config({
    input = {
        follow_mouse = 1,
        float_switch_override_focus = 1,
        mouse_refocus = true,
    },
})
hl.bind("SUPER + mouse:272", hl.dsp.exec_cmd(strawhat_bin .. " switcher click"), { release = true, non_consuming = true })
if hl.plugin and hl.plugin.hyprbars then
    hl.config({
        plugin = {
            hyprbars = {
                enabled = false,
            },
        },
    })
end
"#
        .to_string()
    };

    let decoration_block = if config.opaque_windows {
        r#"    decoration = {
        active_opacity = 1.0,
        inactive_opacity = 1.0,
        fullscreen_opacity = 1.0,
    },
"#
    } else {
        ""
    };
    let misc_focus_block = if config.focus_on_activate {
        r#"    misc = {
        focus_on_activate = true,
    },
"#
    } else {
        ""
    };
    format!(
        r#"-- Generated by `strawhat setup`
-- Universal desktop UX: GNOME-like multi-workspace Overview/App Grid, Windows-style floating windows, KDE drag/resize, cursor zoom, screenshot.

local strawhat_bin = "{bin_esc}"

-- Remove conflicting default bindings if present
hl.unbind("SUPER + mouse:272")
hl.unbind("SUPER + mouse:273")
hl.unbind("SUPER + mouse_down")
hl.unbind("SUPER + mouse_up")
hl.unbind("SUPER + SHIFT + S")
hl.unbind("SUPER + SHIFT + T")
hl.unbind("SUPER + Tab")
hl.unbind("SUPER + SHIFT + Tab")
hl.unbind("ALT + Tab")
hl.unbind("ALT + SHIFT + Tab")
hl.unbind("SUPER + Q")
hl.unbind("{sc_overview}")
hl.unbind("{sc_sw_next}")
hl.unbind("{sc_sw_prev}")
hl.unbind("{sc_app_sw_next}")
hl.unbind("{sc_app_sw_prev}")
hl.unbind("{sc_ai}")
hl.unbind("{sc_ss}")
hl.unbind("{sc_ocr}")
hl.unbind("{sc_close}")

-- 1. Overview (workspaces + windows + search); double-tap SUPER -> App Grid
hl.bind("{sc_overview}", hl.dsp.exec_cmd(strawhat_bin .. " super"){ov_opts})
-- Windows-style visual switcher (Alt+Tab / Alt+Shift+Tab by default, configurable in Settings)
hl.bind("{sc_sw_next}", hl.dsp.exec_cmd(strawhat_bin .. " switcher next --hold"))
hl.bind("{sc_sw_prev}", hl.dsp.exec_cmd(strawhat_bin .. " switcher prev --hold"))
-- Same-app window switcher (SUPER + ~ / code:49 layout-independent)
hl.bind("{sc_app_sw_next}", hl.dsp.exec_cmd(strawhat_bin .. " switcher next --hold --same-app"))
hl.bind("{sc_app_sw_prev}", hl.dsp.exec_cmd(strawhat_bin .. " switcher prev --hold --same-app"))
-- SkyDive-style AI Assistant prompt & HUD
hl.bind("{sc_ai}", hl.dsp.exec_cmd(strawhat_bin .. " ai toggle"))
-- Close selected window (in Switcher/Overview) or active window
hl.bind("{sc_close}", hl.dsp.exec_cmd(strawhat_bin .. " window close"))

-- 2. KDE-style SUPER + LMB move, SUPER + RMB resize (native compositor path)
hl.bind("SUPER + mouse:272", hl.dsp.window.drag())
hl.bind("SUPER + mouse:273", hl.dsp.window.resize())

-- 3. Smooth cursor zoom with SUPER + Mouse Wheel (middle click resets zoom)
hl.curve("strawhatZoom", {{ type = "bezier", points = {{ {{0.23, 1}}, {{0.32, 1}} }} }})
hl.config({{
    binds = {{ scroll_event_delay = 0 }},
    cursor = {{ zoom_rigid = false, zoom_detached_camera = true }},
    layers = {{
        allow_new_top_layers_over_existing_fullscreen = true,
    }},
{decoration_block}{misc_focus_block}}})
hl.animation({{ leaf = "zoomFactor", enabled = true, speed = 3, bezier = "strawhatZoom" }})
local function strawhat_zoom(mult)
    local cur = tonumber(hl.get_config("cursor:zoom_factor")) or 1.0
    local next_z = (mult == 0) and 1.0 or (cur * mult)
    if next_z < 1.04 then next_z = 1.0 end
    if next_z > 6.0 then next_z = 6.0 end
    hl.config({{ cursor = {{ zoom_factor = next_z }} }})
end
hl.bind("SUPER + mouse_up",   function() strawhat_zoom(1.22) end)
hl.bind("SUPER + mouse_down", function() strawhat_zoom(1 / 1.22) end)
hl.bind("SUPER + mouse:274",  function() strawhat_zoom(0) end)

-- 4. Windows-style region screenshot (with drawing & OCR) -> clipboard + Pictures/Screenshots
hl.bind("{sc_ss}",  hl.dsp.exec_cmd(strawhat_bin .. " screenshot"))
hl.bind("{sc_ocr}", hl.dsp.exec_cmd(strawhat_bin .. " screenshot ocr"))
{window_mgmt}
-- Steam Wallpaper Engine UI helper windows float cleanly
hl.window_rule({{
    name = "strawhat-wpe-ui",
    match = {{ class = "^(wallpaper32\\.exe|wallpaper64\\.exe|ui32\\.exe)$" }},
    float = true,
}})

-- Keep strawhat overlay animations instant and crisp
hl.layer_rule({{
    name = "strawhat-overlay",
    match = {{ namespace = "^strawhat-" }},
    no_anim = true,
}})
hl.layer_rule({{
    name = "strawhat-ai",
    match = {{ namespace = "^strawhat-ai-" }},
    no_anim = true,
    blur = false,
}})
hl.layer_rule({{
    name = "strawhat-wallpaper",
    match = {{ namespace = "^strawhat-wallpaper$" }},
    no_anim = true,
    blur = false,
}})

-- Start strawhat daemon with Hyprland
hl.on("hyprland.start", function()
    hl.exec_cmd(strawhat_bin .. " daemon")
end)
"#
    )
}

pub fn render_hyprland_conf(bin: &str, floating_mode: bool, config: &Config) -> String {
    let shortcuts = &config.shortcuts;
    let (ov_m, ov_k) = ShortcutsConfig::format_hypr_conf(&shortcuts.overview);
    let ov_bind = if ov_k == "Super_L" || ov_k == "Super_R" {
        "bindr"
    } else {
        "bind"
    };
    let (sn_m, sn_k) = ShortcutsConfig::format_hypr_conf(&shortcuts.switcher_next);
    let (sp_m, sp_k) = ShortcutsConfig::format_hypr_conf(&shortcuts.switcher_prev);
    let (an_m, an_k) = ShortcutsConfig::format_hypr_conf(&shortcuts.app_switcher_next);
    let (ap_m, ap_k) = ShortcutsConfig::format_hypr_conf(&shortcuts.app_switcher_prev);
    let (ai_m, ai_k) = ShortcutsConfig::format_hypr_conf(&shortcuts.ai_assistant);
    let (ss_m, ss_k) = ShortcutsConfig::format_hypr_conf(&shortcuts.screenshot_region);
    let (oc_m, oc_k) = ShortcutsConfig::format_hypr_conf(&shortcuts.screenshot_ocr);
    let (cl_m, cl_k) = ShortcutsConfig::format_hypr_conf(&shortcuts.close_window);
    let (sl_m, sl_k) = ShortcutsConfig::format_hypr_conf(&shortcuts.snap_left);
    let (sr_m, sr_k) = ShortcutsConfig::format_hypr_conf(&shortcuts.snap_right);
    let (mx_m, mx_k) = ShortcutsConfig::format_hypr_conf(&shortcuts.maximize);
    let (mn_m, mn_k) = ShortcutsConfig::format_hypr_conf(&shortcuts.minimize_or_restore);

    let window_mgmt = if floating_mode {
        format!(
            r#"
# 5. Windows-style non-tiling floating window management
unbind = SUPER, Left
unbind = SUPER, Right
unbind = SUPER, Up
unbind = SUPER, Down

general {{
    resize_on_border = true
    extend_border_grab_area = 12
    snap {{
        enabled = true
        window_gap = 10
        monitor_gap = 10
        border_overlap = false
        respect_gaps = true
    }}
}}
input {{
    follow_mouse = 2
    float_switch_override_focus = 1
    mouse_refocus = true
}}
misc {{
    new_float_force_onscreen = true
    on_focus_under_fullscreen = 2
}}

windowrulev2 = float, class:^.+$

bind = {sl_m}, {sl_k}, exec, $strawhat window snap-left
bind = {sr_m}, {sr_k}, exec, $strawhat window snap-right
bind = {mx_m}, {mx_k}, exec, $strawhat window maximize
bind = {mn_m}, {mn_k}, exec, $strawhat window restore-or-minimize
bindrn = SUPER, mouse:272, exec, $strawhat window snap-at-cursor
"#
        )
    } else {
        "input {\n    follow_mouse = 1\n    float_switch_override_focus = 1\n    mouse_refocus = true\n}\nbindrn = SUPER, mouse:272, exec, $strawhat switcher click\n".to_string()
    };
    let decoration_conf = if config.opaque_windows {
        r#"decoration {
    active_opacity = 1.0
    inactive_opacity = 1.0
    fullscreen_opacity = 1.0
}
"#
    } else {
        ""
    };
    let misc_focus_conf = if config.focus_on_activate {
        r#"misc {
    focus_on_activate = true
}
"#
    } else {
        ""
    };
    format!(
        r#"# Generated by `strawhat setup`

$strawhat = {bin}

# Remove conflicting defaults if present
unbind = SUPER, mouse:272
unbind = SUPER, mouse:273
unbind = SUPER, mouse_down
unbind = SUPER, mouse_up
unbind = SUPER SHIFT, S
unbind = SUPER SHIFT, T
unbind = SUPER, Tab
unbind = SUPER SHIFT, Tab
unbind = ALT, Tab
unbind = ALT SHIFT, Tab
unbind = SUPER, Q

# 1. Overview; double-tap SUPER -> App Grid
{ov_bind} = {ov_m}, {ov_k}, exec, $strawhat super
# Windows-style visual switcher (Alt+Tab / Alt+Shift+Tab by default)
bind = {sn_m}, {sn_k}, exec, $strawhat switcher next --hold
bind = {sp_m}, {sp_k}, exec, $strawhat switcher prev --hold
bind = {an_m}, {an_k}, exec, $strawhat switcher next --hold --same-app
bind = {ap_m}, {ap_k}, exec, $strawhat switcher prev --hold --same-app
bind = {ai_m}, {ai_k}, exec, $strawhat ai toggle
bind = {cl_m}, {cl_k}, exec, $strawhat window close

# 2. KDE-style move/resize (native compositor path)
bindm = SUPER, mouse:272, movewindow
bindm = SUPER, mouse:273, resizewindow

# 3. Smooth cursor zoom with SUPER + Mouse Wheel
binds {{
    scroll_event_delay = 0
}}
cursor {{
    zoom_rigid = false
    zoom_detached_camera = true
}}
{decoration_conf}{misc_focus_conf}animation = zoomFactor, 1, 2, default
bind = SUPER, mouse_up, exec, $strawhat zoom in
bind = SUPER, mouse_down, exec, $strawhat zoom out
bind = SUPER, mouse:274, exec, $strawhat zoom reset

# 4. Windows-style region screenshot -> clipboard + Pictures/Screenshots
bind = {ss_m}, {ss_k}, exec, $strawhat screenshot
bind = {oc_m}, {oc_k}, exec, $strawhat screenshot ocr
{window_mgmt}
# Instant overlay without compositor fade/slide artifacts & above fullscreen windows
layers {{
    allow_new_top_layers_over_existing_fullscreen = true
}}
layerrule = noanim, ^strawhat-

# Start daemon
exec-once = $strawhat daemon
"#
    )
}

pub fn render_sway_conf(bin: &str, floating_mode: bool, shortcuts: &ShortcutsConfig) -> String {
    let sc_ov = ShortcutsConfig::format_sway(&shortcuts.overview);
    let sc_sn = ShortcutsConfig::format_sway(&shortcuts.switcher_next);
    let sc_sp = ShortcutsConfig::format_sway(&shortcuts.switcher_prev);
    let sc_an = ShortcutsConfig::format_sway(&shortcuts.app_switcher_next);
    let sc_ap = ShortcutsConfig::format_sway(&shortcuts.app_switcher_prev);
    let sc_ai = ShortcutsConfig::format_sway(&shortcuts.ai_assistant);
    let sc_ss = ShortcutsConfig::format_sway(&shortcuts.screenshot_region);
    let sc_oc = ShortcutsConfig::format_sway(&shortcuts.screenshot_ocr);
    let sc_cl = ShortcutsConfig::format_sway(&shortcuts.close_window);
    let sc_sl = ShortcutsConfig::format_sway(&shortcuts.snap_left);
    let sc_sr = ShortcutsConfig::format_sway(&shortcuts.snap_right);
    let sc_mx = ShortcutsConfig::format_sway(&shortcuts.maximize);
    let sc_mn = ShortcutsConfig::format_sway(&shortcuts.minimize_or_restore);
    let ov_flag = if sc_ov.ends_with("Super_L") || sc_ov.ends_with("Super_R") {
        "--release "
    } else {
        ""
    };
    let window_mgmt = if floating_mode {
        format!(
            r#"
# 5. Windows-style non-tiling floating window management
default_border normal 2
for_window [app_id=".*"] floating enable
for_window [class=".*"] floating enable
focus_follows_mouse no

bindsym {sc_sl} exec {bin} window snap-left
bindsym {sc_sr} exec {bin} window snap-right
bindsym {sc_mx} exec {bin} window maximize
bindsym {sc_mn} exec {bin} window restore-or-minimize
"#
        )
    } else {
        String::new()
    };
    format!(
        r#"# Generated by `strawhat setup`
# Include in ~/.config/sway/config via: include ~/.config/sway/strawhat.conf

# 1. Overview; double-tap SUPER -> App Grid
bindsym {ov_flag}{sc_ov} exec {bin} super
bindsym {sc_sn} exec {bin} switcher next --hold
bindsym {sc_sp} exec {bin} switcher prev --hold
bindsym {sc_an} exec {bin} switcher next --hold --same-app
bindsym {sc_ap} exec {bin} switcher prev --hold --same-app
bindsym {sc_ai} exec {bin} ai toggle
bindsym {sc_cl} exec {bin} window close

# 2. KDE-style move/resize (native Sway)
floating_modifier Mod4 normal

# 3. Zoom with SUPER + Mouse Wheel (uses strawhat magnifier fallback on Sway)
bindsym Mod4+button4 exec {bin} zoom in
bindsym Mod4+button5 exec {bin} zoom out
bindsym Mod4+button2 exec {bin} zoom reset

# 4. Windows-style region screenshot -> clipboard + Pictures/Screenshots
bindsym {sc_ss} exec {bin} screenshot
bindsym {sc_oc} exec {bin} screenshot ocr
{window_mgmt}
# Start daemon
exec {bin} daemon
"#
    )
}

pub fn render_niri_kdl(bin: &str, shortcuts: &ShortcutsConfig) -> String {
    let sc_sn = ShortcutsConfig::format_niri(&shortcuts.switcher_next);
    let sc_sp = ShortcutsConfig::format_niri(&shortcuts.switcher_prev);
    let sc_an = ShortcutsConfig::format_niri(&shortcuts.app_switcher_next);
    let sc_ap = ShortcutsConfig::format_niri(&shortcuts.app_switcher_prev);
    let sc_ai = ShortcutsConfig::format_niri(&shortcuts.ai_assistant);
    let sc_ss = ShortcutsConfig::format_niri(&shortcuts.screenshot_region);
    let sc_oc = ShortcutsConfig::format_niri(&shortcuts.screenshot_ocr);
    let sc_cl = ShortcutsConfig::format_niri(&shortcuts.close_window);
    format!(
        r#"// Generated by `strawhat setup`
// Include or paste into ~/.config/niri/config.kdl

spawn-at-startup "{bin}" "daemon"

binds {{
    {sc_ss} {{ spawn "{bin}" "screenshot"; }}
    {sc_oc} {{ spawn "{bin}" "screenshot" "ocr"; }}
    {sc_cl} {{ spawn "{bin}" "window" "close"; }}
    Mod+Space   {{ spawn "{bin}" "super"; }}
    {sc_sn} {{ spawn "{bin}" "switcher" "next" "--hold"; }}
    {sc_sp} {{ spawn "{bin}" "switcher" "prev" "--hold"; }}
    {sc_an} {{ spawn "{bin}" "switcher" "next" "--hold" "--same-app"; }}
    {sc_ap} {{ spawn "{bin}" "switcher" "prev" "--hold" "--same-app"; }}
    {sc_ai} {{ spawn "{bin}" "ai" "toggle"; }}
    Mod+WheelScrollUp   cooldown-ms=0 {{ spawn "{bin}" "zoom" "in"; }}
    Mod+WheelScrollDown cooldown-ms=0 {{ spawn "{bin}" "zoom" "out"; }}
    Mod+MouseMiddle     {{ spawn "{bin}" "zoom" "reset"; }}
}}
"#
    )
}

pub fn render_desktop_instructions(target: TargetCompositor, bin: &str) -> String {
    match target {
        TargetCompositor::Kde => format!(
            r#"# KDE Plasma setup for strawhat
# Autostart daemon via ~/.config/autostart/strawhat.desktop:
#   Exec={bin} daemon
#
# Recommended shortcuts (System Settings -> Shortcuts -> Custom Commands):
#   Overview / App Grid: {bin} super
#   Region Screenshot:   {bin} screenshot  (Meta+Shift+S)
#   Zoom In / Out:       KDE native Meta+= / Meta+- (or bind {bin} zoom in/out)
#   Move / Resize:       KDE native Meta+LMB / Meta+RMB (already built-in!)
"#
        ),
        TargetCompositor::Gnome => format!(
            r#"# GNOME setup for strawhat
# Autostart daemon via ~/.config/autostart/strawhat.desktop:
#   Exec={bin} daemon
#
# Notes:
#   - Overview / App Grid: GNOME native Super (or bind {bin} super to a custom key)
#   - Move / Resize:       gsettings set org.gnome.desktop.wm.preferences mouse-button-modifier '<Super>'
#   - Zoom:                {bin} zoom in / out (uses org.gnome.desktop.a11y.magnifier)
#   - Region Screenshot:   bind Super+Shift+S -> {bin} screenshot
"#
        ),
        _ => String::new(),
    }
}

pub fn run_setup(compositor_arg: &str, mode_arg: &str, apply: bool) -> Result<(), String> {
    let config = Config::load();
    run_setup_with_config(compositor_arg, mode_arg, apply, &config)
}

pub fn apply_and_reload_config(config: &Config) -> Result<(), String> {
    run_setup_with_config("auto", &config.window_mode, true, config)?;
    if env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
        let _ = std::process::Command::new("hyprctl").arg("reload").status();
    } else if env::var_os("SWAYSOCK").is_some() {
        let _ = std::process::Command::new("swaymsg").arg("reload").status();
    }
    Ok(())
}

pub fn run_setup_with_config(
    compositor_arg: &str,
    mode_arg: &str,
    apply: bool,
    config: &Config,
) -> Result<(), String> {
    let floating_mode = match mode_arg.to_lowercase().as_str() {
        "floating" | "windows" => true,
        "tiling" => false,
        other => {
            return Err(format!(
                "unknown mode '{other}' (expected: floating, tiling)"
            ));
        }
    };
    let target = TargetCompositor::parse(compositor_arg)?.unwrap_or_else(TargetCompositor::detect);
    let bin = resolved_bin_path();
    let cfg = config_home();
    let shortcuts = &config.shortcuts;

    match target {
        TargetCompositor::HyprlandLua => {
            let content = render_hyprland_lua(&bin, floating_mode, config);
            if !apply {
                print!("{content}");
                return Ok(());
            }
            let dest = cfg.join("hypr/config/strawhat.lua");
            write_file_parent(&dest, &content)?;
            let main_lua = cfg.join("hypr/hyprland.lua");
            ensure_line_in_file(
                &main_lua,
                "config.strawhat",
                "\n-- Strawhat desktop UX\nrequire(\"config.strawhat\")\n",
                "hyprland.lua.bak.strawhat",
            )?;
            println!("Installed Hyprland Lua config: {}", dest.display());
            println!("Updated: {}", main_lua.display());
            if floating_mode {
                enable_csd_window_buttons();
                set_suppress_maximize_disabled(&cfg.join("hypr/config/windowrules.lua"), true);
            } else {
                set_suppress_maximize_disabled(&cfg.join("hypr/config/windowrules.lua"), false);
            }
            println!("Run `hyprctl reload` to activate keybinds.");
        }
        TargetCompositor::HyprlandConf => {
            let content = render_hyprland_conf(&bin, floating_mode, config);
            if !apply {
                print!("{content}");
                return Ok(());
            }
            let dest = cfg.join("hypr/strawhat.conf");
            write_file_parent(&dest, &content)?;
            let main_conf = cfg.join("hypr/hyprland.conf");
            ensure_line_in_file(
                &main_conf,
                "strawhat.conf",
                &format!("\n# Strawhat desktop UX\nsource = {}\n", dest.display()),
                "hyprland.conf.bak.strawhat",
            )?;
            println!("Installed Hyprland config: {}", dest.display());
            println!("Updated: {}", main_conf.display());
            if floating_mode {
                enable_csd_window_buttons();
            }
            println!("Run `hyprctl reload` to activate keybinds.");
        }
        TargetCompositor::Sway => {
            let content = render_sway_conf(&bin, floating_mode, shortcuts);
            if !apply {
                print!("{content}");
                return Ok(());
            }
            let dest = cfg.join("sway/strawhat.conf");
            write_file_parent(&dest, &content)?;
            let main_conf = cfg.join("sway/config");
            ensure_line_in_file(
                &main_conf,
                "strawhat.conf",
                &format!("\ninclude {}\n", dest.display()),
                "config.bak.strawhat",
            )?;
            if floating_mode {
                enable_csd_window_buttons();
            }
            println!("Installed Sway config: {}", dest.display());
        }
        TargetCompositor::Niri => {
            let content = render_niri_kdl(&bin, shortcuts);
            if !apply {
                print!("{content}");
                return Ok(());
            }
            let dest = cfg.join("niri/strawhat.kdl");
            write_file_parent(&dest, &content)?;
            if floating_mode {
                enable_csd_window_buttons();
            }
            println!("Installed Niri snippet: {}", dest.display());
            println!("Add its contents or include it from ~/.config/niri/config.kdl.");
        }
        TargetCompositor::Kde | TargetCompositor::Gnome => {
            let content = render_desktop_instructions(target, &bin);
            if !apply {
                print!("{content}");
                return Ok(());
            }
            let desktop_path = cfg.join("autostart/strawhat.desktop");
            let entry = format!(
                "[Desktop Entry]\nType=Application\nName=Strawhat\nExec={bin} daemon\nX-GNOME-Autostart-enabled=true\n"
            );
            write_file_parent(&desktop_path, &entry)?;
            if floating_mode && target == TargetCompositor::Gnome {
                enable_csd_window_buttons();
            }
            println!("Installed autostart entry: {}", desktop_path.display());
            print!("{content}");
        }
    }
    Ok(())
}

fn escape_lua_regex(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for ch in s.chars() {
        if matches!(
            ch,
            '.' | '^' | '$' | '*' | '+' | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '|' | '\\'
        ) {
            out.push_str("\\\\");
        }
        out.push(ch);
    }
    out
}

fn write_file_parent(path: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create dir {}: {e}", parent.display()))?;
    }
    fs::write(path, content).map_err(|e| format!("failed to write {}: {e}", path.display()))
}

fn ensure_line_in_file(
    main_path: &Path,
    marker: &str,
    snippet: &str,
    backup_name: &str,
) -> Result<(), String> {
    if !main_path.is_file() {
        return Ok(());
    }
    let existing = fs::read_to_string(main_path)
        .map_err(|e| format!("failed to read {}: {e}", main_path.display()))?;
    if existing.contains(marker) {
        return Ok(());
    }
    let backup = main_path.with_file_name(backup_name);
    if !backup.exists() {
        let _ = fs::copy(main_path, &backup);
    }
    let updated = format!("{existing}{snippet}");
    fs::write(main_path, updated)
        .map_err(|e| format!("failed to update {}: {e}", main_path.display()))
}

fn set_suppress_maximize_disabled(path: &Path, disable: bool) {
    let backup = path.with_file_name("windowrules.lua.bak.strawhat");
    if !disable {
        if backup.is_file() {
            let _ = fs::copy(&backup, path);
        }
        return;
    }
    let Ok(content) = fs::read_to_string(path) else {
        return;
    };
    if !content.contains("suppress-maximize-events")
        || !content.contains("suppress_event = \"maximize\"")
    {
        return;
    }
    let mut out = String::with_capacity(content.len() + 32);
    let mut in_rule = false;
    let mut changed = false;
    let mut already_disabled = false;
    for line in content.lines() {
        if line.contains("suppress-maximize-events") {
            in_rule = true;
            already_disabled = false;
            out.push_str(line);
            out.push('\n');
            continue;
        }
        if in_rule {
            if line.contains("enabled = false") {
                already_disabled = true;
            }
            if line.trim().starts_with("})") {
                if !already_disabled {
                    out.push_str("    enabled = false,\n");
                    changed = true;
                }
                in_rule = false;
            }
        }
        out.push_str(line);
        out.push('\n');
    }
    if changed {
        if !backup.exists() {
            let _ = fs::copy(path, &backup);
        }
        let _ = fs::write(path, out);
        println!(
            "Disabled suppress-maximize-events in {} (backup saved)",
            path.display()
        );
    }
}

fn enable_csd_window_buttons() {
    let _ = std::process::Command::new("gsettings")
        .args([
            "set",
            "org.gnome.desktop.wm.preferences",
            "button-layout",
            ":minimize,maximize,close",
        ])
        .status();
    let cfg = config_home();
    for rel in ["gtk-3.0/settings.ini", "gtk-4.0/settings.ini"] {
        let path = cfg.join(rel);
        let Ok(content) = fs::read_to_string(&path) else {
            continue;
        };
        let mut lines: Vec<String> = Vec::new();
        let mut updated = false;
        for line in content.lines() {
            if line.trim_start().starts_with("gtk-decoration-layout=") {
                lines.push("gtk-decoration-layout=:minimize,maximize,close".to_string());
                updated = true;
            } else {
                lines.push(line.to_string());
            }
        }
        if !updated {
            lines.push("gtk-decoration-layout=:minimize,maximize,close".to_string());
        }
        let _ = fs::write(&path, format!("{}\n", lines.join("\n")));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_expected_configs() {
        let cfg = Config::default();
        let sc = &cfg.shortcuts;
        let lua = render_hyprland_lua("/home/u/.local/bin/strawhat", true, &cfg);
        assert!(lua.contains("hl.unbind(\"SUPER + mouse_down\")"));
        assert!(lua.contains("hl.unbind(\"SUPER + SHIFT + S\")"));
        assert!(lua.contains("release = true"));
        assert!(lua.contains("hl.dsp.window.drag()"));
        assert!(lua.contains("hl.dsp.window.resize()"));
        assert!(lua.contains("strawhatZoom"));
        assert!(lua.contains("strawhat-float-default"));
        assert!(lua.contains("follow_mouse = 2"));
        assert!(lua.contains("window snap-left"));
        assert!(lua.contains("hl.plugin.hyprbars.add_button"));
        assert!(!lua.contains("strawhat-hyprbars-skip-csd"));
        assert!(lua.contains("window close-id %WIN%"));
        assert!(lua.contains("window maximize-id %WIN%"));
        assert!(lua.contains("window minimize-id %WIN%"));
        assert!(lua.contains("allow_new_top_layers_over_existing_fullscreen = true"));
        assert!(lua.contains("float_switch_override_focus = 1"));
        assert!(lua.contains("mouse_refocus = true"));
        assert!(lua.contains("match = { class = \"^.+$\" }"));
        assert!(lua.contains("zoom_detached_camera = true"));
        assert!(lua.contains("active_opacity = 1.0"));
        assert!(lua.contains("inactive_opacity = 1.0"));
        assert!(lua.contains("focus_on_activate = true"));
        assert!(lua.contains("strawhat_zoom(1.22)"));
        assert!(!lua.contains("|gtk.*|"));
        let cfg_custom_skip = Config {
            csd_skip_classes: vec!["my.custom.App".to_string()],
            ..Default::default()
        };
        let lua_custom = render_hyprland_lua("strawhat", true, &cfg_custom_skip);
        assert!(lua_custom.contains("strawhat-hyprbars-skip-csd"));
        assert!(lua_custom.contains(r#"^(my\\.custom\\.app)$"#));
        assert!(lua.contains("ALT + Tab"));
        assert!(lua.contains("switcher next --hold"));
        assert!(lua.contains("ALT + SHIFT + Tab"));
        assert!(lua.contains("switcher prev --hold"));
        assert!(lua.contains("SUPER + code:49"));
        assert!(lua.contains("switcher next --hold --same-app"));
        assert!(lua.contains("CTRL + Space"));
        assert!(lua.contains("ai toggle"));
        assert!(lua.contains("strawhat-ai"));
        assert!(lua.contains("strawhat-wallpaper"));
        assert!(lua.contains("SUPER + Q"));
        assert!(lua.contains("window close"));
        assert!(!lua.contains("SUPER + Comma"));

        let cfg_off = Config {
            opaque_windows: false,
            focus_on_activate: false,
            window_titlebar: false,
            ..Default::default()
        };
        let lua_off = render_hyprland_lua("strawhat", true, &cfg_off);
        assert!(!lua_off.contains("active_opacity = 1.0"));
        assert!(!lua_off.contains("focus_on_activate = true"));
        assert!(lua_off.contains("enabled = false"));

        let lua_tile = render_hyprland_lua("strawhat", false, &cfg);
        assert!(!lua_tile.contains("strawhat-float-default"));
        assert!(lua_tile.contains("allow_new_top_layers_over_existing_fullscreen = true"));
        assert!(lua_tile.contains("follow_mouse = 1"));
        assert!(lua_tile.contains("enabled = false"));
        assert!(lua_tile.contains("ALT + Tab"));

        let conf = render_hyprland_conf("strawhat", true, &cfg);
        assert!(conf.contains("bindr = SUPER, Super_L"));
        assert!(conf.contains("bindm = SUPER, mouse:272, movewindow"));
        assert!(conf.contains("windowrulev2 = float, class:^.+$"));
        assert!(conf.contains("active_opacity = 1.0"));
        assert!(conf.contains("focus_on_activate = true"));
        assert!(conf.contains("switcher next --hold"));
        assert!(conf.contains("ALT, Tab"));
        assert!(conf.contains("ALT SHIFT, Tab"));
        assert!(conf.contains("SUPER, code:49"));
        assert!(conf.contains("CTRL, Space"));

        let conf_off = render_hyprland_conf("strawhat", true, &cfg_off);
        assert!(!conf_off.contains("active_opacity = 1.0"));
        assert!(!conf_off.contains("focus_on_activate = true"));

        let sway = render_sway_conf("strawhat", true, sc);
        assert!(sway.contains("floating_modifier Mod4 normal"));
        assert!(sway.contains("floating enable"));
        assert!(sway.contains("default_border normal 2"));
        assert!(sway.contains("Mod1+Tab"));
        assert!(sway.contains("Mod4+grave"));

        let niri = render_niri_kdl("strawhat", sc);
        assert!(niri.contains("spawn-at-startup"));
        assert!(niri.contains("Alt+Tab"));
        assert!(niri.contains("Mod+Grave"));
    }
}
