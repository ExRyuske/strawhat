use super::{is_desktop_env, CompositorBackend, MonitorInfo, WindowInfo, WorkspaceInfo};
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DesktopKind {
    Kde,
    Gnome,
    Generic,
}

pub struct GenericWaylandBackend {
    kind: DesktopKind,
}

impl GenericWaylandBackend {
    pub fn detect() -> Self {
        let kind = if is_desktop_env("kde") || is_desktop_env("plasma") {
            DesktopKind::Kde
        } else if is_desktop_env("gnome") {
            DesktopKind::Gnome
        } else {
            DesktopKind::Generic
        };
        Self { kind }
    }
}

impl CompositorBackend for GenericWaylandBackend {
    fn name(&self) -> &'static str {
        match self.kind {
            DesktopKind::Kde => "kde",
            DesktopKind::Gnome => "gnome",
            DesktopKind::Generic => "wayland",
        }
    }

    fn has_native_titlebars(&self) -> bool {
        matches!(self.kind, DesktopKind::Kde | DesktopKind::Gnome)
    }

    fn monitors(&self) -> Vec<MonitorInfo> {
        Vec::new()
    }

    fn workspaces(&self) -> Vec<WorkspaceInfo> {
        Vec::new()
    }

    fn windows(&self) -> Vec<WindowInfo> {
        Vec::new()
    }

    fn focus_window(&self, _id: &str) -> Result<(), String> {
        Err("handled via Wayland foreign-toplevel protocol".to_string())
    }

    fn close_window(&self, _id: &str) -> Result<(), String> {
        Err("handled via Wayland foreign-toplevel protocol".to_string())
    }

    fn switch_workspace(&self, _id: &str) -> Result<(), String> {
        Err("handled via Wayland ext-workspace protocol".to_string())
    }

    fn get_zoom(&self) -> Option<f64> {
        match self.kind {
            DesktopKind::Gnome => {
                let out = Command::new("gsettings")
                    .args(["get", "org.gnome.desktop.a11y.magnifier", "mag-factor"])
                    .output()
                    .ok()?;
                if !out.status.success() {
                    return None;
                }
                let s = String::from_utf8_lossy(&out.stdout);
                s.trim().parse::<f64>().ok()
            }
            _ => None,
        }
    }

    fn set_zoom(&self, factor: f64) -> Result<bool, String> {
        match self.kind {
            DesktopKind::Gnome => {
                let enable = if factor > 1.01 { "true" } else { "false" };
                let ok1 = Command::new("gsettings")
                    .args([
                        "set",
                        "org.gnome.desktop.a11y.applications",
                        "screen-magnifier-enabled",
                        enable,
                    ])
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false);
                let ok2 = Command::new("gsettings")
                    .args([
                        "set",
                        "org.gnome.desktop.a11y.magnifier",
                        "mag-factor",
                        &format!("{factor:.2}"),
                    ])
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false);
                Ok(ok1 && ok2)
            }
            DesktopKind::Kde | DesktopKind::Generic => Ok(false),
        }
    }
}
