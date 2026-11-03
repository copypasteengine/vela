use crate::models::ThemePreference;
use anyhow::{Context, Result};
use tauri::{AppHandle, Manager, Theme};

pub(crate) fn apply(app: &AppHandle, preference: ThemePreference) -> Result<()> {
    let theme = match preference {
        ThemePreference::System => None,
        ThemePreference::Dark => Some(Theme::Dark),
        ThemePreference::Light => Some(Theme::Light),
    };
    app.get_webview_window("main")
        .context("无法找到主窗口以设置外观")?
        .set_theme(theme)
        .context("无法设置窗口标题栏外观")
}

impl crate::state::AppInner {
    pub(crate) fn apply_native_theme(&self, preference: ThemePreference) -> Result<()> {
        if let Some(app) = &self.app_handle {
            apply(app, preference)?;
        }
        Ok(())
    }
}
