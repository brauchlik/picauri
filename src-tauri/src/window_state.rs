use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use tauri::{PhysicalPosition, PhysicalSize, WebviewWindow};

#[derive(Serialize, Deserialize, Default, Clone)]
struct WindowState {
    width: u32,
    height: u32,
    x: i32,
    y: i32,
    maximized: bool,
}

fn load(path: &Path) -> Option<WindowState> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

/// Remembers the normal (not maximized) geometry; a minimized window reports a bogus position and is ignored.
pub fn save(win: &WebviewWindow, path: &Path) {
    if win.is_minimized().unwrap_or(false) {
        return;
    }
    let maximized = win.is_maximized().unwrap_or(false);
    let mut state = load(path).unwrap_or_default();
    state.maximized = maximized;
    if !maximized {
        let (Ok(size), Ok(pos)) = (win.outer_size(), win.outer_position()) else {
            return;
        };
        state.width = size.width;
        state.height = size.height;
        state.x = pos.x;
        state.y = pos.y;
    }
    if let Ok(json) = serde_json::to_vec(&state) {
        let _ = fs::write(path, json);
    }
}

pub fn restore(win: &WebviewWindow, path: &Path) {
    let Some(state) = load(path) else {
        return;
    };
    if state.width >= 400 && state.height >= 300 {
        let _ = win.set_size(PhysicalSize::new(state.width, state.height));
        // Only reuse the position when the title bar is still on a connected monitor.
        let on_screen = win.available_monitors().unwrap_or_default().iter().any(|m| {
            let (p, s) = (m.position(), m.size());
            state.x + 100 > p.x
                && state.x < p.x + s.width as i32 - 100
                && state.y >= p.y - 10
                && state.y < p.y + s.height as i32 - 60
        });
        if on_screen {
            let _ = win.set_position(PhysicalPosition::new(state.x, state.y));
        }
    }
    if state.maximized {
        let _ = win.maximize();
    }
}
