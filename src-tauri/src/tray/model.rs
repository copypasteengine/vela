use super::operations::Busy;
use crate::models::StrategyExitView;
use crate::models::{AppSnapshot, ConnectionMode, DefaultExitMode, RoutingPolicy};
use chrono::{DateTime, Utc};
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Page {
    Overview,
    Nodes,
    Subscriptions,
    Settings,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Connect,
    Disconnect,
    CancelConnect,
    Region(String),
    AutoExit,
    Pin(String, Option<String>),
    Policy(RoutingPolicy),
    ConnectionMode(ConnectionMode),
    ClearDefaultOutboundInterface,
    CopyTerminalProxy,
    Show(Page),
    Quit,
}

pub fn terminal_proxy_command(s: &AppSnapshot) -> String {
    let port = s.connection.proxy_port.unwrap_or(s.proxy_port);
    let endpoint = format!("127.0.0.1:{port}");
    if s.platform.to_ascii_lowercase().starts_with("windows") {
        format!(
            "$env:http_proxy=\"http://{endpoint}\"; $env:https_proxy=\"http://{endpoint}\"; $env:all_proxy=\"socks5h://{endpoint}\""
        )
    } else {
        format!(
            "export http_proxy=\"http://{endpoint}\" https_proxy=\"http://{endpoint}\" all_proxy=\"socks5h://{endpoint}\" HTTP_PROXY=\"http://{endpoint}\" HTTPS_PROXY=\"http://{endpoint}\" ALL_PROXY=\"socks5h://{endpoint}\""
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub text: String,
    pub enabled: bool,
    pub checked: Option<bool>,
    pub action: Option<Action>,
    pub children: Option<Vec<Entry>>,
}
impl Entry {
    fn item(
        id: impl Into<String>,
        text: impl Into<String>,
        enabled: bool,
        action: Option<Action>,
    ) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            enabled,
            checked: None,
            action,
            children: None,
        }
    }
    fn check(
        id: impl Into<String>,
        text: impl Into<String>,
        enabled: bool,
        checked: bool,
        action: Action,
    ) -> Self {
        Self {
            checked: Some(checked),
            ..Self::item(id, text, enabled, Some(action))
        }
    }
    fn group(id: &str, text: impl Into<String>, children: Vec<Entry>) -> Self {
        Self {
            children: Some(children),
            ..Self::item(id, text, true, None)
        }
    }
    fn info(id: &str, text: impl Into<String>) -> Self {
        Self::item(id, text, false, None)
    }
    fn separator(id: &str) -> Self {
        Self::info(id, "")
    }
    fn show(id: &str, text: &str, page: Page) -> Self {
        Self::item(id, text, true, Some(Action::Show(page)))
    }
}

// Native menus use '&' as a mnemonic on Windows/Linux. Keep external names on
// one line, strip control/bidi formatting, and truncate before escaping '&'.
pub fn label(value: &str, limit: usize) -> String {
    let clean: String = value
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') {
                ' '
            } else {
                c
            }
        })
        .collect();
    let text = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut shortened: String = text.chars().take(limit).collect();
    if text.chars().count() > limit {
        shortened.push('…');
    }
    shortened.replace('&', "&&")
}
fn age(at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let minutes = (now - at).num_minutes().max(0);
    if minutes == 0 {
        "刚刚".into()
    } else if minutes < 60 {
        format!("{minutes} 分钟前")
    } else if minutes < 1440 {
        format!("{} 小时前", minutes / 60)
    } else {
        format!("{} 天前", minutes / 1440)
    }
}
fn latency(value: Option<u32>) -> String {
    value
        .map(|v| format!("{v} ms"))
        .unwrap_or_else(|| "延迟未知".into())
}

fn live_entries(
    s: &AppSnapshot,
    busy: impl Into<Busy>,
    feedback: Option<&str>,
    _now: DateTime<Utc>,
) -> Vec<Entry> {
    let busy = busy.into();
    let c = &s.connection;
    let foreground_scan = s.scan.running && !s.scan.background;
    let state = if c.starting {
        "正在连接"
    } else if c.connected {
        if c.error.is_some() {
            "连接异常"
        } else {
            "已连接"
        }
    } else {
        "未连接"
    };
    let toggle_text = if c.starting && !busy.disconnecting {
        "取消连接"
    } else if c.connected && busy.can_disconnect() {
        "断开连接"
    } else if busy.any() {
        "正在处理…"
    } else if c.starting {
        "正在连接…"
    } else if c.connected {
        "断开连接"
    } else if foreground_scan {
        "节点核验中，暂不能连接"
    } else if !s.core_available {
        "内核不可用，请打开设置"
    } else if s.scan.running {
        "连接（暂停后台核验）"
    } else {
        "连接"
    };
    let toggle_enabled = if c.starting { !busy.disconnecting }
        else if c.connected {
            busy.can_disconnect()
        } else {
            !busy.any() && !foreground_scan && s.core_available
        };
    let attention = feedback.is_some()
        || c.error.is_some()
        || c.routing_warning.is_some()
        || c.warning.is_some()
        || c.exit_error.is_some();
    let mut entries = vec![
        Entry::show(
            "status",
            &format!("Vela · {}", if attention { "需要关注" } else { state }),
            Page::Overview,
        ),
        Entry::item(
            "toggle",
            toggle_text,
            toggle_enabled,
            Some(if c.starting {
                Action::CancelConnect
            } else if c.connected {
                Action::Disconnect
            } else {
                Action::Connect
            }),
        ),
    ];
    bound_labels(&mut entries);
    entries
}

pub fn menu(
    s: &AppSnapshot,
    busy: impl Into<Busy>,
    feedback: Option<&str>,
    now: DateTime<Utc>,
) -> Vec<Entry> {
    let busy = busy.into();
    let c = &s.connection;
    let can_route = !busy.any() && !c.starting && !(s.scan.running && !s.scan.background);
    let auto_exit = s.default_exit_mode == DefaultExitMode::Auto;
    let policy = if s.direct_only {
        "全部直连"
    } else if s.global_proxy {
        "全局代理"
    } else {
        "规则分流"
    };
    let mut regions = s.regions.iter().collect::<Vec<_>>();
    regions.sort_by_key(|r| (!r.selected, r.code.clone()));
    let mut region_items = regions
        .iter()
        .take(24)
        .map(|r| {
            Entry::check(
                format!("region:{}", r.code),
                format!(
                    "{} · {} 个节点 · {}",
                    r.code,
                    r.node_count,
                    latency(r.best_latency_ms)
                ),
                can_route,
                !auto_exit && s.selected_region.as_deref() == Some(&r.code),
                Action::Region(r.code.clone()),
            )
        })
        .collect::<Vec<_>>();
    if let Some(code) = s.selected_region.as_ref().filter(|_| !auto_exit) {
        if !s.regions.iter().any(|r| &r.code == code) {
            region_items.insert(
                0,
                Entry::check(
                    format!("region:{code}"),
                    format!("{code} · 暂无可用节点"),
                    false,
                    true,
                    Action::Region(code.clone()),
                ),
            );
        }
    }
    if region_items.is_empty() {
        region_items.push(Entry::info("regions-empty", "暂无已核验地区"));
    }
    region_items.insert(
        0,
        Entry::check(
            "exit-auto",
            "自动选择全部节点",
            can_route
                && s.nodes
                    .iter()
                    .any(|n| n.available && !n.protocol.eq_ignore_ascii_case("direct")),
            auto_exit,
            Action::AutoExit,
        ),
    );
    region_items.push(Entry::separator("regions-separator"));
    region_items.push(Entry::show(
        "regions-manage",
        "查看全部地区与节点…",
        Page::Nodes,
    ));

    let mut lines = Vec::new();
    if auto_exit {
        lines.push(Entry::info("lines-auto", "全部启用节点自动比速"));
        lines.push(Entry::info("lines-auto-region", "出口地区可变"));
    } else if let Some(code) = &s.selected_region {
        // A node may retain pins for older countries after its exit changes.
        // Use the exact selected-country pin, including quarantined nodes.
        let pinned = s
            .nodes
            .iter()
            .find(|n| s.selected_region_pin.as_deref() == Some(&n.id));
        lines.push(Entry::check(
            format!("auto:{code}"),
            "自动选择同地区节点",
            can_route,
            pinned.is_none(),
            Action::Pin(code.clone(), None),
        ));
        let mut nodes = s
            .nodes
            .iter()
            .filter(|n| {
                n.available
                    && !n.protocol.eq_ignore_ascii_case("direct")
                    && n.probe_error.is_none()
                    && n.geo
                        .as_ref()
                        .is_some_and(|g| g.country_code.eq_ignore_ascii_case(code))
            })
            .collect::<Vec<_>>();
        nodes.sort_by_key(|n| {
            let checked = n
                .checked_at
                .or_else(|| n.geo.as_ref().map(|g| g.checked_at));
            let freshness = checked
                .map(|at| (now - at).num_minutes().max(0) / 15)
                .unwrap_or(i64::MAX);
            (
                !pinned.is_some_and(|p| p.id == n.id),
                freshness,
                n.latency_ms.unwrap_or(u32::MAX),
                n.name.clone(),
            )
        });
        if let Some(pin) = pinned.filter(|p| !nodes.iter().any(|n| n.id == p.id)) {
            lines.push(Entry::check(
                format!("pin:{code}:{}", pin.id),
                format!("固定但不可用 · {}", label(&pin.name, 14)),
                false,
                true,
                Action::Pin(code.clone(), Some(pin.id.clone())),
            ));
        }
        lines.push(Entry::separator("lines-separator"));
        for node in nodes.iter().take(5) {
            lines.push(Entry::check(
                format!("pin:{code}:{}", node.id),
                format!("{} · {}", label(&node.name, 16), latency(node.latency_ms)),
                can_route,
                pinned.is_some_and(|p| p.id == node.id),
                Action::Pin(code.clone(), Some(node.id.clone())),
            ));
        }
        if nodes.is_empty() {
            lines.push(Entry::info("lines-empty", "该地区暂无可用节点"));
        }
    } else {
        lines.push(Entry::info("lines-empty", "请先选择默认地区"));
    }
    lines.push(Entry::show("lines-manage", "管理与核验节点…", Page::Nodes));

    let mode_label = match s.connection_mode {
        ConnectionMode::SystemProxy => "系统代理",
        ConnectionMode::Tun => "TUN",
    };

    let mut entries = live_entries(s, busy, feedback, now);
    entries.extend([
        Entry::separator("routing-separator"),
        Entry::group(
            "regions",
            format!(
                "默认出口 · {}",
                if auto_exit {
                    "自动"
                } else {
                    s.selected_region.as_deref().unwrap_or("未选择")
                }
            ),
            region_items,
        ),
        Entry::group(
            "lines",
            if auto_exit {
                "自动选择节点"
            } else {
                "当前地区节点"
            },
            lines,
        ),
        Entry::group(
            "policies",
            format!("流量策略 · {policy}"),
            vec![
                Entry::check(
                    "policy-split",
                    "按规则分流",
                    can_route,
                    !s.direct_only && !s.global_proxy,
                    Action::Policy(RoutingPolicy::Split),
                ),
                Entry::check(
                    "policy-global",
                    "全局代理",
                    can_route,
                    !s.direct_only && s.global_proxy,
                    Action::Policy(RoutingPolicy::Global),
                ),
                Entry::check(
                    "policy-direct",
                    "全部直连",
                    can_route,
                    s.direct_only,
                    Action::Policy(RoutingPolicy::Direct),
                ),
            ],
        ),
        Entry::group(
            "modes",
            format!("接管方式 · {mode_label}"),
            {
                let mut items = vec![
                    Entry::check(
                        "mode-system",
                        "系统代理",
                        can_route,
                        s.connection_mode == ConnectionMode::SystemProxy,
                        Action::ConnectionMode(ConnectionMode::SystemProxy),
                    ),
                    Entry::check(
                        "mode-tun",
                        "TUN 虚拟网卡",
                        can_route,
                        s.connection_mode == ConnectionMode::Tun,
                        Action::ConnectionMode(ConnectionMode::Tun),
                    ),
                    Entry::separator("modes-nic-separator"),
                ];
                if let Some(iface) = s
                    .default_outbound_interface
                    .as_deref()
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                {
                    items.push(Entry::info(
                        "outbound-nic",
                        format!("出站网卡 · {}", label(iface, 12)),
                    ));
                    let can_clear =
                        can_route && !(c.connected && s.connection_mode == ConnectionMode::Tun);
                    items.push(Entry::item(
                        "clear-outbound-nic",
                        "恢复默认跟随系统",
                        can_clear,
                        Some(Action::ClearDefaultOutboundInterface),
                    ));
                } else {
                    items.push(Entry::info("outbound-nic", "出站网卡 · 跟随系统"));
                }
                items
            },
        ),
        Entry::item(
            "copy-terminal-proxy",
            "复制终端代理命令",
            true,
            Some(Action::CopyTerminalProxy),
        ),
        Entry::separator("window-separator"),
        Entry::show("show", "打开主窗口", Page::Overview),
        Entry::show("page-subscriptions", "订阅管理…", Page::Subscriptions),
        Entry::show("page-settings", "设置…", Page::Settings),
        Entry::item("quit", "退出 Vela", true, Some(Action::Quit)),
    ]);
    bound_labels(&mut entries);
    entries
}

/// Refresh only constant-sized status/action rows, without traversing nodes.
pub fn update_live(
    entries: &mut [Entry],
    s: &AppSnapshot,
    busy: Busy,
    feedback: Option<&str>,
    route: Option<&StrategyExitView>,
    now: DateTime<Utc>,
) {
    let attention = feedback.or_else(|| {
        (s.connection.connected && !s.direct_only)
            .then_some(route)
            .flatten()
            .and_then(|r| r.error.as_deref())
    });
    for (entry, next) in entries
        .iter_mut()
        .zip(live_entries(s, busy, attention, now))
    {
        *entry = next;
    }
}

pub fn measured_exit(s: &AppSnapshot) -> Option<&crate::models::GeoInfo> {
    if s.connection.connected {
        if s.connection.exit_error.is_some() || s.connection.exit_checking {
            None
        } else {
            s.connection.exit_geo.as_ref()
        }
    } else {
        s.direct_exit.as_ref()
    }
}

// Bound visual width as well as character count: CJK and other non-ASCII
// characters occupy about two Latin columns in a native menu. Full notices
// remain available in the main window; no arbitrary message enters the root.
fn bound_labels(entries: &mut [Entry]) {
    for entry in entries {
        let text = entry.text.replace("&&", "&");
        let mut width = 0;
        let mut clipped = String::new();
        for c in text.chars() {
            let step = if c.is_ascii() { 1 } else { 2 };
            if width + step > 48 {
                clipped.push('…');
                break;
            }
            width += step;
            clipped.push(c);
        }
        entry.text = label(&clipped, usize::MAX);
        if let Some(children) = &mut entry.children {
            bound_labels(children);
        }
    }
}
pub fn tooltip(s: &AppSnapshot, route: Option<&StrategyExitView>) -> String {
    let state = if s.connection.starting {
        "正在连接"
    } else if s.connection.connected {
        "已连接"
    } else {
        "未连接"
    };
    let exit = measured_exit(s)
        .map(|g| {
            format!(
                "实测出口 {} · {} · {}",
                g.country_code,
                g.ip,
                age(g.checked_at, Utc::now())
            )
        })
        .unwrap_or_else(|| "出口尚未核验".into());
    let active = if route.is_some_and(|r| r.error.is_some()) {
        "当前节点暂不可用".into()
    } else {
        route
            .and_then(|r| r.active_node.as_deref())
            .map(|name| format!("当前节点 {}", label(name, 24)))
            .unwrap_or_default()
    };
    let nic = s
        .default_outbound_interface
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(|iface| format!(" · 网卡 {}", label(iface, 24)))
        .unwrap_or_default();
    format!("Vela · {state}{nic}\n{exit}\n{active}")
        .trim_end()
        .replace("&&", "&")
}
