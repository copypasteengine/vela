#![cfg_attr(not(target_os = "linux"), allow(dead_code))]
use super::*;
use crate::sync_util::MutexExt;
use ashpd::desktop::global_shortcuts::{GlobalShortcuts, NewShortcut};
use futures_util::StreamExt;
use std::{collections::HashMap, time::Duration};
pub(super) struct Active {
    id: String,
    stop: tokio::sync::oneshot::Sender<()>,
}
pub(super) fn is_session() -> bool {
    std::env::var("XDG_SESSION_TYPE").is_ok_and(|v| v.eq_ignore_ascii_case("wayland"))
        || std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
}
fn action_id(action: Action) -> &'static str {
    match action {
        Action::Show => "show",
        Action::Connection => "connection",
        Action::Policy => "policy",
    }
}
fn label(action: Action) -> &'static str {
    match action {
        Action::Show => "显示 Vela",
        Action::Connection => "连接 / 断开 Vela",
        Action::Policy => "切换 Vela 路由模式",
    }
}
fn trigger(binding: &Binding) -> Result<String> {
    let key = binding.shortcut.key.to_string();
    let symbol = if let Some(v) = key.strip_prefix("Key") {
        v.to_ascii_lowercase()
    } else if let Some(v) = key.strip_prefix("Digit") {
        v.into()
    } else if key.starts_with('F') && key[1..].parse::<u8>().is_ok() {
        key
    } else {
        match key.as_str() {
            "Space" => "space",
            "Enter" => "Return",
            "Escape" => "Escape",
            "Tab" => "Tab",
            "Backspace" => "BackSpace",
            "Delete" => "Delete",
            "Insert" => "Insert",
            "Home" => "Home",
            "End" => "End",
            "PageUp" => "Prior",
            "PageDown" => "Next",
            "ArrowUp" => "Up",
            "ArrowDown" => "Down",
            "ArrowLeft" => "Left",
            "ArrowRight" => "Right",
            "Minus" => "minus",
            "Equal" => "equal",
            "Comma" => "comma",
            "Period" => "period",
            "Slash" => "slash",
            "Backslash" => "backslash",
            "Semicolon" => "semicolon",
            "Quote" => "apostrophe",
            "BracketLeft" => "bracketleft",
            "BracketRight" => "bracketright",
            "Backquote" => "grave",
            _ => bail!("Wayland 暂不支持此按键，请使用字母、数字、方向键或 F1–F24"),
        }
        .into()
    };
    let mut result = String::new();
    for (flag, text) in [
        (Modifiers::CONTROL, "CTRL+"),
        (Modifiers::ALT, "ALT+"),
        (Modifiers::SHIFT, "SHIFT+"),
        (Modifiers::SUPER, "LOGO+"),
    ] {
        if binding.shortcut.mods.contains(flag) {
            result.push_str(text);
        }
    }
    result.push_str(&symbol);
    Ok(result)
}
fn update_assigned(
    status: &mut Status,
    assigned: &[ashpd::desktop::global_shortcuts::Shortcut],
    desired: &[Binding],
) {
    status.assigned = assigned
        .iter()
        .filter_map(|s| {
            desired
                .iter()
                .find(|b| action_id(b.action) == s.id())
                .filter(|_| !s.trigger_description().is_empty())
                .map(|b| format!("{}：{}", label(b.action), s.trigger_description()))
        })
        .collect();
    status.active_count = status.assigned.len();
}
fn assigned_keys(
    shortcuts: &[ashpd::desktop::global_shortcuts::Shortcut],
) -> HashMap<String, Option<Shortcut>> {
    shortcuts
        .iter()
        .map(|shortcut| {
            // The portal may replace the preferred trigger. Never record the old
            // preference as if it were the physical combination the user pressed.
            let description = shortcut.trigger_description();
            let parsed = description
                .parse()
                .ok()
                .or_else(|| portal_trigger(description));
            (shortcut.id().to_string(), parsed)
        })
        .collect()
}

/// The portal describes triggers in XDG/XKB syntax (CTRL+SHIFT+v, LOGO+Up,
/// Prior). Convert the common forms to the accelerator syntax used by the
/// recording UI so an already-registered shortcut can be re-recorded.
fn portal_trigger(description: &str) -> Option<Shortcut> {
    let mut parts = Vec::new();
    for part in description
        .split('+')
        .map(str::trim)
        .filter(|part| !part.is_empty())
    {
        let upper = part.to_ascii_uppercase();
        let key = match upper.as_str() {
            "CTRL" | "CONTROL" => "Ctrl",
            "SHIFT" => "Shift",
            "ALT" | "MOD1" => "Alt",
            "LOGO" | "SUPER" | "WIN" => "Super",
            "RETURN" => "Enter",
            "ESCAPE" => "Escape",
            "BACKSPACE" => "Backspace",
            "DELETE" => "Delete",
            "INSERT" => "Insert",
            "HOME" => "Home",
            "END" => "End",
            "PRIOR" => "PageUp",
            "NEXT" => "PageDown",
            "UP" => "ArrowUp",
            "DOWN" => "ArrowDown",
            "LEFT" => "ArrowLeft",
            "RIGHT" => "ArrowRight",
            "SPACE" => "Space",
            "GRAVE" => "Backquote",
            "MINUS" => "Minus",
            "EQUAL" => "Equal",
            "BRACKETLEFT" => "BracketLeft",
            "BRACKETRIGHT" => "BracketRight",
            "BACKSLASH" => "Backslash",
            "SEMICOLON" => "Semicolon",
            "APOSTROPHE" => "Quote",
            "COMMA" => "Comma",
            "PERIOD" => "Period",
            "SLASH" => "Slash",
            other => other,
        };
        let key = if key.len() == 1 {
            key.to_ascii_uppercase()
        } else {
            key.to_string()
        };
        parts.push(key);
    }
    if parts.is_empty() {
        None
    } else {
        parts.join("+").parse().ok()
    }
}
async fn persist(app: &AppHandle, preferences: &Preferences) -> Result<()> {
    let path = app
        .state::<crate::state::AppState>()
        .inner
        .data_dir
        .join("shortcuts.json");
    crate::storage::atomic_write(&path, &serde_json::to_vec(preferences)?).await
}
pub(super) async fn apply(
    app: &AppHandle,
    preferences: Preferences,
    desired: Vec<Binding>,
    save: bool,
) -> Result<Status> {
    let service = app.state::<Shortcuts>();
    if desired.is_empty() {
        if save {
            persist(app, &preferences).await?;
        }
        if let Some(old) = service.portal.lock_recover().take() {
            let _ = old.stop.send(());
        }
        let mut current = service.current.lock_recover();
        current.bindings.clear();
        current.status.preferences = preferences;
        current.status.active_count = 0;
        current.status.assigned.clear();
        current.status.error = None;
        return Ok(current.status.clone());
    }
    let result = prepare(app, preferences, desired, save).await;
    if let Err(e) = &result {
        service.current.lock_recover().status.error =
            Some(format!("{e:#}；原快捷键设置保留，可通过托盘操作"));
    }
    result
}
async fn prepare(
    app: &AppHandle,
    preferences: Preferences,
    desired: Vec<Binding>,
    save: bool,
) -> Result<Status> {
    let portal = tokio::time::timeout(Duration::from_secs(15), GlobalShortcuts::new())
        .await
        .context("桌面门户无响应")?
        .context(
            "桌面未提供 GlobalShortcuts 门户，请安装/升级匹配桌面的 xdg-desktop-portal 后重试",
        )?;
    ensure!(
        tokio::time::timeout(
            Duration::from_secs(15),
            portal.get_property::<u32>("version")
        )
        .await
        .context("桌面门户无响应")??
            >= 1,
        "桌面门户版本不支持全局快捷键"
    );
    let shortcuts = desired
        .iter()
        .map(|b| {
            Ok(NewShortcut::new(action_id(b.action), label(b.action))
                .preferred_trigger(Some(trigger(b)?.as_str())))
        })
        .collect::<Result<Vec<_>>>()?;
    let session = tokio::time::timeout(Duration::from_secs(30), portal.create_session())
        .await
        .context("创建快捷键会话超时")??;
    let path = serde_json::to_value(&session)?
        .as_str()
        .context("门户会话路径无效")?
        .to_string();
    let prepared = async {
        let activated = portal.receive_activated().await?;
        let deactivated = portal.receive_deactivated().await?;
        let changed = portal.receive_shortcuts_changed().await?;
        let closed = session.receive_closed().await?;
        let bound = tokio::time::timeout(
            Duration::from_secs(120),
            portal.bind_shortcuts(&session, &shortcuts, None),
        )
        .await
        .context("快捷键授权超时，请重试并完成桌面确认")??
        .response()
        .context("快捷键授权已取消或桌面拒绝绑定")?;
        ensure!(
            bound
                .shortcuts()
                .iter()
                .all(|s| desired.iter().any(|b| action_id(b.action) == s.id())),
            "门户返回未知快捷键"
        );
        if save {
            persist(app, &preferences).await?;
        }
        Ok::<_, anyhow::Error>((activated, deactivated, changed, closed, bound))
    }
    .await;
    let (mut activated, mut deactivated, mut changed, mut closed, bound) = match prepared {
        Ok(v) => v,
        Err(e) => {
            let _ = tokio::time::timeout(Duration::from_secs(5), session.close()).await;
            return Err(e);
        }
    };
    let id = uuid::Uuid::new_v4().to_string();
    let (stop, mut stopped) = tokio::sync::oneshot::channel();
    let service = app.state::<Shortcuts>();
    if let Some(old) = service.portal.lock_recover().replace(Active {
        id: id.clone(),
        stop,
    }) {
        let _ = old.stop.send(());
    }
    let status = {
        let mut current = service.current.lock_recover();
        current.status.preferences = preferences;
        current.status.available = true;
        current.status.error = None;
        current.bindings = desired.clone();
        update_assigned(&mut current.status, bound.shortcuts(), &desired);
        current.status.clone()
    };
    let mut assigned = assigned_keys(bound.shortcuts());
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut pressed = HashSet::new();
        loop {
            let current = || {
                app.state::<Shortcuts>()
                    .portal
                    .lock_recover()
                    .as_ref()
                    .is_some_and(|a| a.id == id)
            };
            tokio::select! {
                _=&mut stopped=>break,
                _=closed.next()=>break,
                event=activated.next()=>{
                    let Some(event)=event else {break;};
                    if event.session_handle().as_str()==path && current() && pressed.insert(event.shortcut_id().to_string()) {
                        if let Some(binding)=desired.iter().find(|b| action_id(b.action)==event.shortcut_id()) {
                            if !super::record_registered(&app, assigned.get(event.shortcut_id()).copied().flatten()) { crate::tray::handle_shortcut(&app,binding.action); }
                        }
                    }
                }
                event=deactivated.next()=>{
                    let Some(event)=event else {break;};
                    if event.session_handle().as_str()==path {pressed.remove(event.shortcut_id());}
                }
                event=changed.next()=>{
                    let Some(event)=event else {break;};
                    if event.session_handle().as_str()==path && current() {update_assigned(&mut app.state::<Shortcuts>().current.lock_recover().status,event.shortcuts(),&desired); assigned = assigned_keys(event.shortcuts()); pressed.clear();}
                }
            }
        }
        let _ = tokio::time::timeout(Duration::from_secs(5), session.close()).await;
        let service = app.state::<Shortcuts>();
        let mut active = service.portal.lock_recover();
        if active.as_ref().is_some_and(|a| a.id == id) {
            *active = None;
            let mut current = service.current.lock_recover();
            current.status.active_count = 0;
            current.status.assigned.clear();
            current.status.error = Some("桌面快捷键会话已关闭，请重新保存授权".into());
        }
    });
    Ok(status)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preferred_trigger_uses_portal_keysyms() {
        let b = super::super::parse(&Preferences {
            show: "Ctrl+Shift+V".into(),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(trigger(&b[0]).unwrap(), "CTRL+SHIFT+v");
        let b = super::super::parse(&Preferences {
            show: "Super+ArrowUp".into(),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(trigger(&b[0]).unwrap(), "LOGO+Up");
    }
}
