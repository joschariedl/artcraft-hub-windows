//! Remembered window geometry.
//!
//! The hub saves where its main window and the floating Log window were last
//! placed and how large they were, so the next launch opens exactly there.
//! The data lives in `window.json` inside the hub state directory, separate
//! from `config.toml` (which holds secrets and is mode 0600).
//!
//! Where the geometry comes from differs by platform:
//! - **Windows / X11**: eframe exposes the native window rectangle.
//! - **Linux Wayland**: Wayland deliberately hides window positions from
//!   clients. On Hyprland (Omarchy) the hub therefore keeps its window
//!   floating and uses `hyprctl` to observe the rectangle and restore it on
//!   the next launch. On other Wayland compositors only the size is saved,
//!   because the compositor decides where the window goes.

use std::fs;

use serde::{Deserialize, Serialize};

use artcraft_core::paths::Paths;

pub const MIN_WIDTH: f32 = 900.0;
pub const MIN_HEIGHT: f32 = 620.0;
pub const DEFAULT_WIDTH: f32 = 1120.0;
pub const DEFAULT_HEIGHT: f32 = 780.0;

pub const LOG_MIN_WIDTH: f32 = 360.0;
pub const LOG_MIN_HEIGHT: f32 = 200.0;
pub const LOG_DEFAULT_WIDTH: f32 = 640.0;
pub const LOG_DEFAULT_HEIGHT: f32 = 360.0;

const MAX_DIMENSION: f32 = 10_000.0;
const MAX_POSITION: f32 = 32_000.0;

/// A window rectangle in egui points (logical pixels).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn position(self) -> [f32; 2] {
        [self.x, self.y]
    }

    pub fn size(self) -> [f32; 2] {
        [self.width, self.height]
    }

    fn finite(self) -> bool {
        [self.x, self.y, self.width, self.height]
            .iter()
            .all(|v| v.is_finite())
    }

    fn clamped(self, min_width: f32, min_height: f32, default_width: f32, default_height: f32) -> Self {
        let width = if self.width > 0.0 { self.width } else { default_width };
        let height = if self.height > 0.0 { self.height } else { default_height };
        Self {
            x: self.x.clamp(-MAX_POSITION, MAX_POSITION),
            y: self.y.clamp(-MAX_POSITION, MAX_POSITION),
            width: width.clamp(min_width, MAX_DIMENSION),
            height: height.clamp(min_height, MAX_DIMENSION),
        }
    }
}

/// Everything that survives a restart.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Geometry {
    /// Normal (non-maximized) rectangle of the main window.
    pub main: Option<Rect>,
    /// The main window was maximized when it was last closed.
    pub main_maximized: bool,
    /// Rectangle of the floating Log window.
    pub log: Option<Rect>,
    /// Last selected app id in the sidebar.
    pub selected_app: Option<String>,
    /// Last sidebar filter (`all`, `updates`, `installed`, `not_installed`).
    pub filter: Option<String>,
}

impl Geometry {
    pub fn load(paths: &Paths) -> Self {
        let Ok(text) = fs::read_to_string(paths.window_file()) else {
            return Self::default();
        };
        let mut geometry: Self = serde_json::from_str(&text).unwrap_or_default();
        geometry.sanitize();
        geometry
    }

    pub fn save(&self, paths: &Paths) {
        let mut clean = self.clone();
        clean.sanitize();
        let Ok(json) = serde_json::to_vec_pretty(&clean) else {
            return;
        };
        if fs::create_dir_all(&paths.state_dir).is_err() {
            return;
        }
        let path = paths.window_file();
        let tmp = path.with_extension("json.tmp");
        if fs::write(&tmp, &json).is_ok() {
            let _ = fs::rename(&tmp, &path);
        }
    }

    fn sanitize(&mut self) {
        self.main = self
            .main
            .filter(|r| r.finite())
            .map(|r| r.clamped(MIN_WIDTH, MIN_HEIGHT, DEFAULT_WIDTH, DEFAULT_HEIGHT));
        self.log = self
            .log
            .filter(|r| r.finite())
            .map(|r| r.clamped(LOG_MIN_WIDTH, LOG_MIN_HEIGHT, LOG_DEFAULT_WIDTH, LOG_DEFAULT_HEIGHT));
        self.selected_app = self
            .selected_app
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        self.filter = self
            .filter
            .as_deref()
            .filter(|f| matches!(*f, "all" | "updates" | "installed" | "not_installed"))
            .map(str::to_string);
    }

    /// Main window rectangle for the initial viewport.
    pub fn main_rect(&self) -> Rect {
        self.main
            .unwrap_or(Rect::new(0.0, 0.0, DEFAULT_WIDTH, DEFAULT_HEIGHT))
    }
}

/// A geometry update reported by a window-system helper.
#[derive(Clone, Debug, PartialEq)]
pub struct WindowState {
    /// Normal (floating, non-maximized) rectangle, when available.
    pub rect: Option<Rect>,
    pub maximized: bool,
}

/// True when the hub is running under Hyprland/Wayland and can therefore use
/// `hyprctl` for window placement.
pub fn hyprland_active() -> bool {
    #[cfg(target_os = "linux")]
    {
        hyprland::active()
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

/// Starts the Hyprland geometry helper on Linux Wayland. The helper first
/// restores the saved rectangle (floating the window if needed), then keeps
/// watching the window and reports changes over the returned channel.
pub fn spawn_monitor(
    geometry: &Geometry,
    ctx: &egui::Context,
) -> Option<std::sync::mpsc::Receiver<WindowState>> {
    #[cfg(target_os = "linux")]
    {
        hyprland::spawn_monitor(geometry.main, geometry.main_maximized, ctx.clone())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (geometry, ctx);
        None
    }
}

/// One-shot synchronous snapshot, used while shutting down so the last drag
/// is not lost even if the periodic observer has not run yet.
pub fn snapshot() -> Option<WindowState> {
    #[cfg(target_os = "linux")]
    {
        hyprland::snapshot()
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

#[cfg(target_os = "linux")]
mod hyprland {
    use super::*;
    use serde_json::Value;
    use std::process::Command;
    use std::sync::mpsc::{self, Receiver};
    use std::time::{Duration, Instant};

    /// A window as reported by `hyprctl clients -j`.
    struct HyprWindow {
        address: String,
        at: [f64; 2],
        size: [f64; 2],
        floating: bool,
        /// 0 = normal, 1 = maximized, 2 = fullscreen.
        fullscreen: i64,
    }

    pub(super) fn active() -> bool {
        if std::env::var_os("WINIT_UNIX_BACKEND").is_some_and(|v| v == "x11") {
            return false;
        }
        let on_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
        let on_hyprland = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")
            .is_some_and(|v| !v.is_empty());
        on_wayland && on_hyprland && command(&["version"]).is_some()
    }

    fn command(args: &[&str]) -> Option<std::process::Output> {
        Command::new("hyprctl")
            .args(args)
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())
    }

    fn json(args: &[&str]) -> Option<Value> {
        let out = command(args)?;
        serde_json::from_slice(&out.stdout).ok()
    }

    /// Runs a dispatcher in the modern Lua syntax, falling back to the legacy
    /// keyword syntax on older Hyprland releases.
    fn dispatch(lua: &str, legacy: &[String]) -> bool {
        let ok = command(&["dispatch", lua])
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().starts_with("ok"))
            .unwrap_or(false);
        if ok {
            return true;
        }
        if legacy.is_empty() {
            return false;
        }
        let mut args = vec!["dispatch"];
        args.extend(legacy.iter().map(String::as_str));
        command(&args)
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().starts_with("ok"))
            .unwrap_or(false)
    }

    fn fullscreen_of(value: &Value) -> i64 {
        match value.get("fullscreen") {
            Some(Value::Bool(true)) => 1,
            Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
            _ => value
                .get("fullscreenClient")
                .and_then(Value::as_i64)
                .unwrap_or(0),
        }
    }

    fn parse_window(entry: &Value) -> Option<HyprWindow> {
        let address = entry.get("address")?.as_str()?.to_string();
        let at = entry.get("at")?.as_array()?;
        let size = entry.get("size")?.as_array()?;
        let at_x = at.first()?.as_f64()?;
        let at_y = at.get(1)?.as_f64()?;
        let size_w = size.first()?.as_f64()?;
        let size_h = size.get(1)?.as_f64()?;
        Some(HyprWindow {
            address,
            at: [at_x, at_y],
            size: [size_w, size_h],
            floating: entry.get("floating").and_then(Value::as_bool).unwrap_or(false),
            fullscreen: fullscreen_of(entry),
        })
    }

    /// Finds our hub window among all Hyprland clients.
    fn current_window() -> Option<HyprWindow> {
        let clients = json(&["clients", "-j"])?;
        let list = clients.as_array()?;
        let me = std::process::id() as i64;
        let mut fallback = None;
        for entry in list {
            if entry.get("pid").and_then(Value::as_i64) != Some(me) {
                continue;
            }
            let class = entry.get("class").and_then(Value::as_str).unwrap_or("");
            let initial = entry
                .get("initialClass")
                .and_then(Value::as_str)
                .unwrap_or("");
            let title = entry.get("title").and_then(Value::as_str).unwrap_or("");
            if class == "artcraft-hub"
                || initial == "artcraft-hub"
                || title.starts_with("ArtCraft Hub")
            {
                return parse_window(entry);
            }
            if fallback.is_none() {
                fallback = Some(entry);
            }
        }
        fallback.and_then(parse_window)
    }

    /// Floating, non-maximized geometry as a `WindowState`.
    fn observe() -> Option<WindowState> {
        let win = current_window()?;
        if !win.floating {
            // Tiled geometry belongs to the layout, not the user.
            return None;
        }
        match win.fullscreen {
            0 => Some(WindowState {
                rect: Some(Rect::new(
                    win.at[0] as f32,
                    win.at[1] as f32,
                    win.size[0] as f32,
                    win.size[1] as f32,
                )),
                maximized: false,
            }),
            1 => Some(WindowState {
                rect: None,
                maximized: true,
            }),
            _ => None,
        }
    }

    fn float(address: &str) -> bool {
        dispatch(
            &format!("hl.dsp.window.float({{ window = 'address:{address}', action = 'on' }})"),
            &["togglefloating".to_string(), format!("address:{address}")],
        )
    }

    fn resize_to(address: &str, width: f32, height: f32) -> bool {
        let w = width.round().max(1.0) as i32;
        let h = height.round().max(1.0) as i32;
        dispatch(
            &format!(
                "hl.dsp.window.resize({{ window = 'address:{address}', x = {w}, y = {h}, relative = false }})"
            ),
            &[
                "resizewindowpixel".to_string(),
                "exact".to_string(),
                format!("{w} {h},address:{address}"),
            ],
        )
    }

    fn move_to(address: &str, x: f32, y: f32) -> bool {
        let x = x.round() as i32;
        let y = y.round() as i32;
        dispatch(
            &format!(
                "hl.dsp.window.move({{ window = 'address:{address}', x = {x}, y = {y}, relative = false }})"
            ),
            &[
                "movewindowpixel".to_string(),
                "exact".to_string(),
                format!("{x} {y},address:{address}"),
            ],
        )
    }

    fn center(address: &str) -> bool {
        dispatch(
            &format!("hl.dsp.window.center({{ window = 'address:{address}' }})"),
            &["centerwindow".to_string(), format!("address:{address}")],
        )
    }

    fn maximize(address: &str) -> bool {
        dispatch(
            &format!(
                "hl.dsp.window.fullscreen({{ window = 'address:{address}', action = 'set', mode = 'maximized' }})"
            ),
            &[
                "fullscreenstate".to_string(),
                format!("1 1,address:{address}"),
            ],
        )
    }

    fn pause(ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }

    /// Applies the saved geometry to a freshly mapped window. Without saved
    /// geometry the hub starts floating, at the default size, centered so the
    /// first placement is immediately sensible and draggable.
    fn restore(win: &HyprWindow, saved: Option<Rect>, maximized: bool) {
        let address = &win.address;
        if !win.floating && !float(address) {
            return;
        }
        pause(140);
        let rect = saved.unwrap_or(Rect::new(0.0, 0.0, DEFAULT_WIDTH, DEFAULT_HEIGHT));
        resize_to(address, rect.width, rect.height);
        pause(120);
        if saved.is_some() {
            move_to(address, rect.x, rect.y);
        } else {
            center(address);
        }
        if maximized {
            pause(140);
            maximize(address);
        }
    }

    pub(super) fn spawn_monitor(
        saved: Option<Rect>,
        maximized: bool,
        ctx: egui::Context,
    ) -> Option<Receiver<WindowState>> {
        if !active() {
            return None;
        }
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("artcraft-window".into())
            .spawn(move || {
                // Wait for the window to map after eframe creates it.
                let deadline = Instant::now() + Duration::from_secs(12);
                let Some(win) = (|| {
                    while Instant::now() < deadline {
                        if let Some(win) = current_window() {
                            return Some(win);
                        }
                        pause(120);
                    }
                    None
                })() else {
                    return;
                };

                restore(&win, saved, maximized);
                // Let the compositor settle before observing, so a transient
                // pre-restore rectangle is never reported as the new position.
                pause(350);

                let mut last: Option<WindowState> = None;
                loop {
                    if let Some(state) = observe() {
                        if last.as_ref() != Some(&state) {
                            if tx.send(state.clone()).is_err() {
                                break;
                            }
                            ctx.request_repaint();
                            last = Some(state);
                        }
                    }
                    pause(750);
                }
            })
            .ok()?;
        Some(rx)
    }

    pub(super) fn snapshot() -> Option<WindowState> {
        if !active() {
            return None;
        }
        observe()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_drops_invalid_and_clamps_sizes() {
        let mut geometry = Geometry {
            main: Some(Rect::new(f32::NAN, 0.0, 100.0, 100.0)),
            log: Some(Rect::new(10.0, 20.0, 5.0, 5.0)),
            selected_app: Some("  ".into()),
            filter: Some("bogus".into()),
            ..Default::default()
        };
        geometry.sanitize();
        assert!(geometry.main.is_none());
        assert_eq!(
            geometry.log,
            Some(Rect::new(10.0, 20.0, LOG_MIN_WIDTH, LOG_MIN_HEIGHT))
        );
        assert!(geometry.selected_app.is_none());
        assert!(geometry.filter.is_none());
    }

    #[test]
    fn parses_partial_window_json() {
        let geometry: Geometry = serde_json::from_str(r#"{"main":{"x":10,"y":20,"width":1200,"height":800}}"#).unwrap();
        assert_eq!(geometry.main_rect(), Rect::new(10.0, 20.0, 1200.0, 800.0));
        assert!(!geometry.main_maximized);
        assert!(geometry.log.is_none());
    }
}
