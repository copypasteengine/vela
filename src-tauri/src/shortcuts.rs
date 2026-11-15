#[cfg(any(target_os = "linux", all(test, target_os = "macos")))]
mod wayland;
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

struct ApplyingGuard<'a>(&'a AtomicBool);

impl Drop for ApplyingGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Show,
    Connection,
    Policy,
}
#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Preferences {
    pub show: String,
    pub connection: String,
    pub policy: String,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub preferences: Preferences,
    pub available: bool,
    pub active_count: usize,
    pub error: Option<String>,
    pub backend: String,
    pub assigned: Vec<String>,
}
#[derive(Clone, Copy)]
struct Binding {
    shortcut: Shortcut,
    action: Action,
}
struct Current {
    status: Status,
    bindings: Vec<Binding>,
}
#[derive(Clone)]
struct Recording {
    token: String,
    window: String,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct RecordedShortcut {
    token: String,
    shortcut: Option<String>,
    error: Option<String>,
}
pub struct Shortcuts {
    #[cfg(any(target_os = "linux", all(test, target_os = "macos")))]
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    portal: Mutex<Option<wayland::Active>>,
    operation: tokio::sync::Mutex<()>,
    current: Mutex<Current>,
    pressed: Mutex<HashSet<u32>>,
    applying: AtomicBool,
    recording: Mutex<Option<Recording>>,
}

fn recorded_combination(shortcut: Shortcut) -> String {
    let mut parts = Vec::new();
    for (modifier, name) in [
        (Modifiers::CONTROL, "Ctrl"),
        (Modifiers::ALT, "Alt"),
        (Modifiers::SHIFT, "Shift"),
        (Modifiers::SUPER, "Super"),
    ] {
        if shortcut.mods.contains(modifier) {
            parts.push(name.to_string());
        }
    }
    parts.push(shortcut.key.to_string());
    parts.join("+")
}

// Registered shortcuts can be consumed by the OS before the WebView receives
// keydown. Forward them to the active recorder instead of running their action.
// Keep the OS registrations intact so recording never loses a key to another app.
fn record_registered(app: &AppHandle, shortcut: Option<Shortcut>) -> bool {
    let service = app.state::<Shortcuts>();
    let recording = service.recording.lock().unwrap().clone();
    let Some(recording) = recording else {
        return false;
    };
    let focused = app
        .get_webview_window(&recording.window)
        .is_some_and(|window| window.is_focused().unwrap_or(false));
    if !focused {
        end_recording(&mut service.recording.lock().unwrap(), &recording.token);
        return false;
    }
    let _ = app.emit_to(
        recording.window,
        "vela://shortcut-recorded",
        RecordedShortcut {
            token: recording.token,
            shortcut: shortcut.map(recorded_combination),
            error: shortcut.is_none().then(|| {
                "桌面系统未提供可识别的按键，请换一组组合键；保存时也可在系统授权窗口调整".into()
            }),
        },
    );
    true
}

fn end_recording(recording: &mut Option<Recording>, token: &str) {
    if recording
        .as_ref()
        .is_some_and(|current| current.token == token)
    {
        *recording = None;
    }
}

#[tauri::command]
pub fn begin_shortcut_recording(
    app: AppHandle,
    window: tauri::WebviewWindow,
    token: String,
) -> Result<(), String> {
    if window.label() != "main" || !window.is_focused().unwrap_or(false) {
        return Err("请在 Vela 窗口中录入快捷键".into());
    }
    if token.is_empty() || token.len() > 64 {
        return Err("快捷键录入会话无效".into());
    }
    *app.state::<Shortcuts>().recording.lock().unwrap() = Some(Recording {
        token,
        window: window.label().into(),
    });
    Ok(())
}

#[tauri::command]
pub fn end_shortcut_recording(app: AppHandle, token: String) {
    end_recording(
        &mut app.state::<Shortcuts>().recording.lock().unwrap(),
        &token,
    );
}

pub fn window_event(window: &tauri::Window, event: &tauri::WindowEvent) {
    if matches!(
        event,
        tauri::WindowEvent::Focused(false)
            | tauri::WindowEvent::CloseRequested { .. }
            | tauri::WindowEvent::Destroyed
    ) {
        if let Some(service) = window.app_handle().try_state::<Shortcuts>() {
            let mut recording = service.recording.lock().unwrap();
            if recording
                .as_ref()
                .is_some_and(|current| current.window == window.label())
            {
                *recording = None;
            }
        }
    }
}
fn parse(preferences: &Preferences) -> Result<Vec<Binding>> {
    let mut ids = HashSet::new();
    let mut bindings = Vec::new();
    for (value, action, label) in [
        (&preferences.show, Action::Show, "显示窗口"),
        (&preferences.connection, Action::Connection, "连接 / 断开"),
        (&preferences.policy, Action::Policy, "切换路由模式"),
    ] {
        if value.trim().is_empty() {
            continue;
        }
        ensure!(value.len() < 100, "{label}：快捷键过长");
        let shortcut: Shortcut = value
            .trim()
            .parse()
            .with_context(|| format!("{label}：快捷键格式无效，例如 Ctrl+Shift+V"))?;
        ensure!(
            shortcut
                .mods
                .intersects(Modifiers::CONTROL | Modifiers::ALT | Modifiers::SUPER),
            "{label}：请包含 Ctrl、Alt 或 Command / Super 修饰键"
        );
        ensure!(ids.insert(shortcut.id()), "多个操作不能使用相同快捷键");
        bindings.push(Binding { shortcut, action });
    }
    Ok(bindings)
}
trait Registry {
    fn register(&mut self, shortcut: Shortcut) -> Result<()>;
    fn unregister(&mut self, shortcut: Shortcut) -> Result<()>;
}
struct Native<'a>(&'a AppHandle);
impl Registry for Native<'_> {
    fn register(&mut self, shortcut: Shortcut) -> Result<()> {
        self.0
            .global_shortcut()
            .register(shortcut)
            .context("快捷键被占用或系统拒绝注册")
    }
    fn unregister(&mut self, shortcut: Shortcut) -> Result<()> {
        self.0
            .global_shortcut()
            .unregister(shortcut)
            .context("无法注销原快捷键")
    }
}
// Keep the actual registrations after any failure, including failed rollback.
// No callback mutex is held while the OS runs a registration on the main thread.
fn replace(
    registry: &mut impl Registry,
    active: &mut Vec<Binding>,
    desired: &[Binding],
    persist: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let previous = active.clone();
    let attempt = (|| {
        for binding in &previous {
            registry.unregister(binding.shortcut)?;
            active.retain(|b| b.shortcut.id() != binding.shortcut.id());
        }
        for binding in desired {
            registry.register(binding.shortcut)?;
            active.push(*binding);
        }
        persist()
    })();
    if let Err(error) = attempt {
        let mut failures = Vec::new();
        for binding in active.clone() {
            match registry.unregister(binding.shortcut) {
                Ok(()) => active.retain(|b| b.shortcut.id() != binding.shortcut.id()),
                Err(error) => failures.push(error.to_string()),
            }
        }
        for binding in previous {
            if active
                .iter()
                .any(|b| b.shortcut.id() == binding.shortcut.id())
            {
                continue;
            }
            match registry.register(binding.shortcut) {
                Ok(()) => active.push(binding),
                Err(error) => failures.push(error.to_string()),
            }
        }
        if failures.is_empty() {
            bail!("{error:#}；已恢复原快捷键");
        }
        bail!(
            "{error:#}；部分快捷键未能恢复，请修改后重新保存：{}",
            failures.join("；")
        );
    }
    Ok(())
}
pub fn platform_available() -> bool {
    #[cfg(target_os = "linux")]
    {
        !wayland::is_session() && std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty())
    }
    #[cfg(not(target_os = "linux"))]
    {
        true
    }
}
pub fn plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    tauri_plugin_global_shortcut::Builder::new()
        .with_handler(|app, shortcut, event| {
            let Some(service) = app.try_state::<Shortcuts>() else {
                return;
            };
            let id = shortcut.id();
            #[cfg(feature = "tray-smoke")]
            if let Some(dir) = crate::tray::smoke::directory() {
                let _ = std::fs::write(
                    dir.join("shortcut-event.json"),
                    format!(
                        "{{\"id\":{id},\"pressed\":{}}}",
                        event.state == ShortcutState::Pressed
                    ),
                );
            }
            if event.state == ShortcutState::Released {
                service.pressed.lock().unwrap().remove(&id);
                return;
            }
            if service.applying.load(Ordering::SeqCst)
                || !service.pressed.lock().unwrap().insert(id)
            {
                return;
            }
            let action = service
                .current
                .lock()
                .unwrap()
                .bindings
                .iter()
                .find(|b| b.shortcut.id() == id)
                .map(|b| b.action);
            if let Some(action) = action {
                if record_registered(app, Some(*shortcut)) {
                    return;
                }
                crate::tray::handle_shortcut(app, action);
            }
        })
        .build()
}
pub fn setup(app: &AppHandle) {
    let path = app
        .state::<crate::state::AppState>()
        .inner
        .data_dir
        .join("shortcuts.json");
    let loaded = match std::fs::read(&path) {
        Ok(bytes) if bytes.len() <= 4096 => {
            serde_json::from_slice::<Preferences>(&bytes).context("快捷键配置损坏，请重新保存")
        }
        Ok(_) => Err(anyhow::anyhow!("快捷键配置过大，请重新保存")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Preferences::default()),
        Err(error) => Err(error.into()),
    };
    let (preferences, error) = match loaded {
        Ok(p) => (p, None),
        Err(e) => (Preferences::default(), Some(e.to_string())),
    };
    let available = app
        .try_state::<tauri_plugin_global_shortcut::GlobalShortcut<tauri::Wry>>()
        .is_some();
    #[cfg(target_os = "linux")]
    let available = available || wayland::is_session();
    app.manage(Shortcuts {
        #[cfg(any(target_os = "linux", all(test, target_os = "macos")))]
        portal: Default::default(),
        operation: Default::default(),
        pressed: Default::default(),
        applying: AtomicBool::new(false),
        recording: Default::default(),
        current: Mutex::new(Current {
            status: Status {
                preferences: preferences.clone(),
                available,
                active_count: 0,
                backend: if cfg!(target_os = "linux") && !platform_available() {
                    "desktop-portal".into()
                } else {
                    "native".into()
                },
                assigned: Vec::new(),
                error,
            },
            bindings: Vec::new(),
        }),
    });
    // OS APIs dispatch to main: never block app setup waiting for this worker.
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let _ = apply(app, preferences, false).await;
    });
}
#[tauri::command]
pub fn get_shortcuts(app: AppHandle) -> Status {
    app.state::<Shortcuts>()
        .current
        .lock()
        .unwrap()
        .status
        .clone()
}
#[tauri::command]
pub async fn set_shortcuts(app: AppHandle, preferences: Preferences) -> Result<Status, String> {
    apply(app, preferences, true)
        .await
        .map_err(|e| format!("{e:#}"))
}
async fn apply(app: AppHandle, preferences: Preferences, save: bool) -> Result<Status> {
    let service = app.state::<Shortcuts>();
    let _operation = service.operation.lock().await;
    let desired = parse(&preferences)?;
    #[cfg(target_os = "linux")]
    if wayland::is_session() {
        return wayland::apply(&app, preferences, desired, save).await;
    }
    if !service.current.lock().unwrap().status.available {
        if !save {
            return Ok(service.current.lock().unwrap().status.clone());
        }
        ensure!(
            desired.is_empty(),
            "当前桌面会话不支持全局快捷键；Linux 需要 X11 / XWayland DISPLAY"
        );
    }
    service.applying.store(true, Ordering::SeqCst);
    // Reset the flag even if this future is cancelled while the blocking task
    // still runs; otherwise every later shortcut event would be ignored.
    let _applying = ApplyingGuard(&service.applying);
    service.pressed.lock().unwrap().clear();
    let worker_app = app.clone();
    let result = tokio::task::spawn_blocking(move || -> Result<()> {
        let service = worker_app.state::<Shortcuts>();
        let mut active = service.current.lock().unwrap().bindings.clone();
        let result = replace(&mut Native(&worker_app), &mut active, &desired, || {
            if save {
                let path = worker_app
                    .state::<crate::state::AppState>()
                    .inner
                    .data_dir
                    .join("shortcuts.json");
                tauri::async_runtime::block_on(crate::storage::atomic_write(
                    &path,
                    &serde_json::to_vec(&preferences)?,
                ))
                .context("保存快捷键失败")?;
            }
            Ok(())
        });
        let mut current = service.current.lock().unwrap();
        current.bindings = active;
        current.status.active_count = current.bindings.len();
        if result.is_ok() {
            current.status.preferences = preferences;
            if save {
                current.status.error = None;
            }
        } else {
            current.status.error = result.as_ref().err().map(|e| format!("{e:#}"));
        }
        result
    })
    .await;
    result??;
    Ok(service.current.lock().unwrap().status.clone())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Fake {
        ids: HashSet<u32>,
        conflict: Option<u32>,
    }
    impl Registry for Fake {
        fn register(&mut self, key: Shortcut) -> Result<()> {
            ensure!(
                self.conflict != Some(key.id()) && self.ids.insert(key.id()),
                "占用"
            );
            Ok(())
        }
        fn unregister(&mut self, key: Shortcut) -> Result<()> {
            ensure!(self.ids.remove(&key.id()), "未注册");
            Ok(())
        }
    }
    fn bindings(value: &str) -> Vec<Binding> {
        parse(&Preferences {
            show: value.into(),
            ..Default::default()
        })
        .unwrap()
    }
    #[test]
    fn recording_emits_combinations_that_preserve_registered_keys() {
        for value in [
            "Ctrl+Shift+KeyK",
            "Super+Alt+ArrowUp",
            "Alt+Digit7",
            "Ctrl+Backquote",
            "Ctrl+Alt+Shift+Super+F24",
        ] {
            let shortcut = bindings(value)[0].shortcut;
            let recorded = recorded_combination(shortcut);
            let parsed = bindings(&recorded)[0].shortcut;
            assert_eq!(parsed.id(), shortcut.id(), "{value} became {recorded}");
        }
    }
    #[test]
    fn late_recorder_cleanup_cannot_end_the_new_capture() {
        let mut recording = Some(Recording {
            token: "new".into(),
            window: "main".into(),
        });
        end_recording(&mut recording, "old");
        assert_eq!(recording.as_ref().unwrap().token, "new");
        end_recording(&mut recording, "new");
        assert!(recording.is_none());
    }
    #[test]
    fn rejects_bare_keys_and_equivalent_duplicates() {
        assert!(
            parse(&Preferences {
                show: "V".into(),
                ..Default::default()
            })
            .is_err()
        );
        assert!(
            parse(&Preferences {
                show: "Shift+V".into(),
                ..Default::default()
            })
            .is_err()
        );
        assert!(
            parse(&Preferences {
                show: "Ctrl+Shift+V".into(),
                connection: "Shift+Control+KeyV".into(),
                ..Default::default()
            })
            .is_err()
        );
    }
    #[test]
    fn conflict_and_disk_failure_restore_actual_registrations() {
        let old = bindings("Ctrl+Shift+V");
        let new = bindings("Ctrl+Shift+B");
        let mut active = old.clone();
        let mut registry = Fake::default();
        registry.register(old[0].shortcut).unwrap();
        registry.conflict = Some(new[0].shortcut.id());
        assert!(replace(&mut registry, &mut active, &new, || panic!("must not save")).is_err());
        assert_eq!(registry.ids, HashSet::from([old[0].shortcut.id()]));
        registry.conflict = None;
        assert!(replace(&mut registry, &mut active, &new, || bail!("disk full")).is_err());
        assert_eq!(registry.ids, HashSet::from([old[0].shortcut.id()]));
        replace(&mut registry, &mut active, &[], || Ok(())).unwrap();
        assert!(registry.ids.is_empty());
    }
}
