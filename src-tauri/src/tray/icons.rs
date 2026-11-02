use super::operations::Busy;
use crate::models::{AppSnapshot, StrategyExitView};
use tauri::image::Image;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Disconnected,
    Connected,
    Working,
    Warning,
}
pub fn status(
    s: &AppSnapshot,
    busy: Busy,
    failed: bool,
    route: Option<&StrategyExitView>,
) -> Status {
    if failed
        || s.connection.error.is_some()
        || s.connection.warning.is_some()
        || s.connection.routing_warning.is_some()
        || s.connection.exit_error.is_some()
        || (s.connection.connected && !s.direct_only && route.is_some_and(|r| r.error.is_some()))
    {
        Status::Warning
    } else if busy.any() || s.connection.starting {
        Status::Working
    } else if s.connection.connected {
        Status::Connected
    } else {
        Status::Disconnected
    }
}
pub fn image(status: Status) -> Image<'static> {
    #[cfg(target_os = "macos")]
    let base = tauri::include_image!("./icons/tray-template.png");
    #[cfg(not(target_os = "macos"))]
    let base = tauri::include_image!("./icons/128x128.png");
    let width = base.width();
    let height = base.height();
    let mut rgba = base.rgba().to_vec();
    let color = if cfg!(target_os = "macos") {
        [0, 0, 0]
    } else {
        match status {
            Status::Connected => [20, 150, 85],
            Status::Disconnected => [110, 115, 125],
            Status::Working => [180, 120, 20],
            Status::Warning => [210, 45, 45],
        }
    };
    // A shape and glyph identify each state even in macOS template rendering.
    // Knock out a margin to keep the badge distinct from the original mark.
    for y in 0..height {
        for x in 0..width {
            let px = x as f32 / width as f32;
            let py = y as f32 / height as f32;
            let dx = (px - 0.78) / 0.20;
            let dy = (py - 0.79) / 0.20;
            let d = dx * dx + dy * dy;
            if d > 1.30 {
                continue;
            }
            let index = ((y * width + x) * 4) as usize;
            rgba[index..index + 4].copy_from_slice(&[0, 0, 0, 0]);
            let shape = if status == Status::Warning {
                dy > -1.0 && dy < 0.85 && dx.abs() < (dy + 1.0) * 0.58
            } else {
                d < 1.0
            };
            if !shape {
                continue;
            }
            let cut = match status {
                Status::Disconnected => d < 0.60 && !(dy.abs() < 0.12 && dx.abs() < 0.52),
                Status::Connected => {
                    (dx > -0.55 && dx < -0.12 && (dy - (dx + 0.45)).abs() < 0.13)
                        || (dx >= -0.12 && dx < 0.57 && (dy - (0.33 - (dx + 0.12))).abs() < 0.13)
                }
                Status::Working => [-0.45_f32, 0.0, 0.45]
                    .iter()
                    .any(|cx| (dx - cx).powi(2) + dy.powi(2) < 0.045),
                Status::Warning => {
                    dx.abs() < 0.13 && ((dy > -0.38 && dy < 0.24) || (dy > 0.42 && dy < 0.64))
                }
            };
            if cut && cfg!(target_os = "macos") {
                continue;
            }
            let rgb = if cut { [255, 255, 255] } else { color };
            rgba[index..index + 4].copy_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
        }
    }
    Image::new_owned(rgba, width, height)
}
