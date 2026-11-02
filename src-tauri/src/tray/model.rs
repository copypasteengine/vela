use super::operations::Busy;
use crate::models::StrategyExitView;
use crate::models::{AppSnapshot, ConnectionMode, DefaultFallback, RoutingPolicy};
use chrono::{DateTime, Utc};
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Page {
    Overview,
    Connections,
    Nodes,
    Rules,
    Subscriptions,
    Settings,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Connect,
    Disconnect,
    Verify,
    RecheckRegion(String),
    RecheckNode(String),
    CopyExit,
    Region(String),
    Pin(String, Option<String>),
    Policy(RoutingPolicy),
    Fallback(DefaultFallback),
    Mode(ConnectionMode),
    Refresh(String),
    Show(Page),
    Quit,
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
fn rate(value: Option<u64>) -> String {
    match value {
        None => "—".into(),
        Some(v) if v < 1024 => format!("{v} B/s"),
        Some(v) if v < 1024 * 1024 => format!("{:.1} KB/s", v as f64 / 1024.0),
        Some(v) => format!("{:.1} MB/s", v as f64 / (1024.0 * 1024.0)),
    }
}

fn live_entries(
    s: &AppSnapshot,
    busy: impl Into<Busy>,
    feedback: Option<&str>,
    now: DateTime<Utc>,
) -> Vec<Entry> {
    let busy = busy.into();
    let c = &s.connection;
    let foreground_scan = s.scan.running && !s.scan.background;
    let transport = if s.connection_mode == ConnectionMode::Tun {
        "TUN"
    } else {
        "系统代理"
    };
    let policy = if s.direct_only {
        "全部直连"
    } else if s.global_proxy {
        "全局代理"
    } else {
        "规则分流"
    };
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
    let detail = if c.connected {
        let kind = if s.direct_only {
            "实测直连出口"
        } else {
            "实测默认代理出口"
        };
        if c.exit_checking {
            format!("{kind} · 正在核验")
        } else if c.exit_error.is_some() {
            format!("{kind} · 核验失败，请查看详情")
        } else if let Some(geo) = &c.exit_geo {
            format!(
                "{kind} · {} · {}",
                label(&geo.country_code, 2),
                age(geo.checked_at, now)
            )
        } else {
            format!("{kind} · 尚未核验")
        }
    } else {
        s.direct_exit
            .as_ref()
            .map(|geo| {
                format!(
                    "实测直连出口 · {} · {}",
                    label(&geo.country_code, 2),
                    age(geo.checked_at, now)
                )
            })
            .unwrap_or_else(|| "本地直连出口 · 尚未核验".into())
    };
    let activity = {
        if let Some(error) = c
            .error
            .as_deref()
            .or(c.exit_error.as_deref())
            .or(c.warning.as_deref())
        {
            format!("提示 · {}", label(error, 48))
        } else if let Some(message) = feedback {
            label(message, 52)
        } else if busy.any() {
            "正在处理托盘操作…".into()
        } else if s.scan.running {
            format!(
                "{} · {}/{} · 失败 {}",
                if s.scan.background {
                    "后台核验"
                } else {
                    "节点核验"
                },
                s.scan.done,
                s.scan.total,
                s.scan.failed
            )
        } else if s.pending_verifications > 0 {
            format!("等待核验 · {} 个节点", s.pending_verifications)
        } else {
            "出口以最近一次实测为准".into()
        }
    };
    let toggle_text = if c.connected && busy.can_disconnect() {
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
    let toggle_enabled = !c.starting
        && if c.connected {
            busy.can_disconnect()
        } else {
            !busy.any() && !foreground_scan && s.core_available
        };
    let details = vec![
        Entry::info("detail", detail),
        Entry::info(
            "exit-ip",
            measured_exit(s)
                .map(|geo| format!("IP · {}", label(&geo.ip, 45)))
                .unwrap_or_else(|| "IP · 暂无实测结果".into()),
        ),
        Entry::info("active-route", "当前线路 · 未连接"),
        Entry::info(
            "traffic",
            if c.connected {
                format!(
                    "↑ {}   ↓ {} · {transport}",
                    rate(c.upload_bps),
                    rate(c.download_bps)
                )
            } else {
                format!("{transport} · {policy}")
            },
        ),
        Entry::item(
            "activity",
            activity,
            true,
            Some(Action::Show(Page::Overview)),
        ),
        Entry::separator("details-separator"),
        Entry::item(
            "verify",
            if c.exit_checking {
                "正在核验出口…"
            } else if c.connected {
                "立即核验出口"
            } else {
                "核验直连出口"
            },
            !busy.any() && !c.starting && !c.exit_checking,
            Some(Action::Verify),
        ),
        Entry::item(
            "copy-exit",
            "复制实测出口 IP",
            measured_exit(s).is_some(),
            Some(Action::CopyExit),
        ),
        Entry::show("page-connections", "查看当前连接…", Page::Connections),
        Entry::show("page-overview", "查看完整状态…", Page::Overview),
    ];
    let mut entries = vec![
        Entry::info("status", format!("PinRoute · {state}")),
        Entry::item(
            "toggle",
            toggle_text,
            toggle_enabled,
            Some(if c.connected {
                Action::Disconnect
            } else {
                Action::Connect
            }),
        ),
        Entry::group("details", "连接详情", details),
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
    let can_manage = can_route && !s.scan.running;
    let transport = if s.connection_mode == ConnectionMode::Tun {
        "TUN"
    } else {
        "系统代理"
    };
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
                    "{} · {} 条线路 · {}",
                    r.code,
                    r.node_count,
                    latency(r.best_latency_ms)
                ),
                can_route,
                s.selected_region.as_deref() == Some(&r.code),
                Action::Region(r.code.clone()),
            )
        })
        .collect::<Vec<_>>();
    if let Some(code) = &s.selected_region {
        if !s.regions.iter().any(|r| &r.code == code) {
            region_items.insert(
                0,
                Entry::check(
                    format!("region:{code}"),
                    format!("{code} · 暂无可用线路"),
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
    region_items.push(Entry::separator("regions-separator"));
    region_items.push(Entry::show(
        "regions-manage",
        "查看全部地区与节点…",
        Page::Nodes,
    ));

    let mut lines = Vec::new();
    let mut maintenance = Vec::new();
    if let Some(code) = &s.selected_region {
        // A node may retain pins for older countries after its exit changes.
        // Use the exact selected-country pin, including quarantined nodes.
        let pinned = s
            .nodes
            .iter()
            .find(|n| s.selected_region_pin.as_deref() == Some(&n.id));
        lines.push(Entry::check(
            format!("auto:{code}"),
            "自动选择同地区线路",
            can_route,
            pinned.is_none(),
            Action::Pin(code.clone(), None),
        ));
        let mut nodes = s
            .nodes
            .iter()
            .filter(|n| {
                n.available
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
        maintenance.push(Entry::item(
            format!("recheck-region:{code}"),
            "重新核验当前地区",
            !busy.any() && !c.starting,
            Some(Action::RecheckRegion(code.clone())),
        ));
        if let Some(pin) = pinned.filter(|p| p.available && p.probe_error.is_some()) {
            maintenance.push(Entry::item(
                format!("recheck-node:{}", pin.id),
                "重新核验失效固定节点",
                !busy.any() && !c.starting,
                Some(Action::RecheckNode(pin.id.clone())),
            ));
        }
        lines.push(Entry::separator("lines-separator"));
        for node in nodes.iter().take(8) {
            lines.push(Entry::check(
                format!("pin:{code}:{}", node.id),
                format!("{} · {}", label(&node.name, 16), latency(node.latency_ms)),
                can_route,
                pinned.is_some_and(|p| p.id == node.id),
                Action::Pin(code.clone(), Some(node.id.clone())),
            ));
        }
        if nodes.is_empty() {
            lines.push(Entry::info("lines-empty", "该地区暂无可用线路"));
        }
    } else {
        lines.push(Entry::info("lines-empty", "请先选择默认地区"));
    }
    lines.push(Entry::show("lines-manage", "管理与核验节点…", Page::Nodes));

    let mut subscriptions = s
        .subscriptions
        .iter()
        .filter(|source| source.enabled && source.url.is_some())
        .take(12)
        .map(|source| {
            Entry::item(
                format!("refresh:{}", source.id),
                label(&source.name, 36),
                can_manage,
                Some(Action::Refresh(source.id.clone())),
            )
        })
        .collect::<Vec<_>>();
    if subscriptions.is_empty() {
        subscriptions.push(Entry::info("refresh-empty", "暂无可刷新的在线订阅"));
    }
    if s.scan.running {
        subscriptions.insert(0, Entry::info("refresh-scanning", "节点核验结束后可刷新"));
    }
    subscriptions.push(Entry::separator("refresh-separator"));
    subscriptions.push(Entry::show(
        "refresh-manage",
        "管理订阅与自动更新…",
        Page::Subscriptions,
    ));

    let mut modes = vec![
        Entry::check(
            "mode-system",
            "系统代理",
            can_manage,
            s.connection_mode == ConnectionMode::SystemProxy,
            Action::Mode(ConnectionMode::SystemProxy),
        ),
        Entry::check(
            "mode-tun",
            if c.helper_installed && !c.helper_outdated {
                "TUN · 虚拟网卡"
            } else {
                "TUN（需安装或更新助手）"
            },
            can_manage && c.helper_installed && !c.helper_outdated,
            s.connection_mode == ConnectionMode::Tun,
            Action::Mode(ConnectionMode::Tun),
        ),
    ];
    modes.push(Entry::show(
        "mode-settings",
        "接管与助手设置…",
        Page::Settings,
    ));
    maintenance.push(Entry::group("subscriptions", "刷新订阅", subscriptions));
    maintenance.push(Entry::separator("maintenance-separator"));
    maintenance.push(Entry::show("page-nodes", "管理与核验节点…", Page::Nodes));
    maintenance.push(Entry::show(
        "page-subscriptions",
        "管理订阅…",
        Page::Subscriptions,
    ));
    let mut entries = live_entries(s, busy, feedback, now);
    entries.extend([
        Entry::separator("routing-separator"),
        Entry::group(
            "regions",
            format!(
                "出口地区 · {}",
                s.selected_region.as_deref().unwrap_or("未选择")
            ),
            region_items,
        ),
        Entry::group("lines", "当前地区线路", lines),
        Entry::group(
            "routing",
            "路由设置",
            vec![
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
                            "全部使用默认代理地区",
                            can_route,
                            !s.direct_only && s.global_proxy,
                            Action::Policy(RoutingPolicy::Global),
                        ),
                        Entry::check(
                            "policy-direct",
                            "全部直连（暂停代理规则）",
                            can_route,
                            s.direct_only,
                            Action::Policy(RoutingPolicy::Direct),
                        ),
                        Entry::separator("fallback-separator"),
                        Entry::info("fallback-heading", "分流时，未命中规则的流量"),
                        Entry::check(
                            "fallback-proxy",
                            "使用默认代理地区",
                            can_route && !s.direct_only && !s.global_proxy,
                            s.fallback == DefaultFallback::Proxy,
                            Action::Fallback(DefaultFallback::Proxy),
                        ),
                        Entry::check(
                            "fallback-direct",
                            "本地直连",
                            can_route && !s.direct_only && !s.global_proxy,
                            s.fallback == DefaultFallback::Direct,
                            Action::Fallback(DefaultFallback::Direct),
                        ),
                    ],
                ),
                Entry::group("modes", format!("接管方式 · {transport}"), modes),
                Entry::separator("routing-manage-separator"),
                Entry::show("page-rules", "管理分流规则…", Page::Rules),
            ],
        ),
        Entry::group("maintenance", "核验与更新", maintenance),
        Entry::separator("window-separator"),
        Entry::show("show", "打开主窗口", Page::Overview),
        Entry::show("page-settings", "设置…", Page::Settings),
        Entry::item("quit", "退出 PinRoute", true, Some(Action::Quit)),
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
    let mut live = live_entries(s, busy, feedback, now);
    let route_text = if !s.connection.connected {
        "内核当前线路 · 未连接".into()
    } else if s.direct_only {
        "内核策略 · 全部直连".into()
    } else if let Some(route) = route {
        if route.active_node.as_deref() == Some("REJECT") {
            "默认代理地区暂无可用线路 · 已阻断".into()
        } else {
            format!(
                "内核当前线路 · {}",
                route
                    .active_node
                    .as_deref()
                    .map(|name| label(name, 32))
                    .unwrap_or_else(|| "尚未选出线路".into())
            )
        }
    } else {
        "内核当前线路 · 等待状态更新".into()
    };
    find_mut(&mut live, "active-route").unwrap().text = route_text;
    if s.connection.connected
        && !s.direct_only
        && s.connection.error.is_none()
        && s.connection.exit_error.is_none()
    {
        if let Some(error) = route.and_then(|r| r.error.as_ref()) {
            find_mut(&mut live, "activity").unwrap().text = format!("提示 · {}", label(error, 48));
        }
    }
    let fresh_traffic = s
        .connection
        .traffic_checked_at
        .is_some_and(|at| (now - at).num_seconds() < 5);
    if s.connection.connected && !fresh_traffic {
        find_mut(&mut live, "traffic").unwrap().text = "↑ —   ↓ — · 等待流量更新".into();
    }
    find_mut(&mut live, "copy-exit").unwrap().enabled = measured_exit(s).is_some();
    bound_labels(&mut live);
    for (entry, next) in entries.iter_mut().zip(live) {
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
fn find_mut<'a>(entries: &'a mut [Entry], id: &str) -> Option<&'a mut Entry> {
    for entry in entries {
        if entry.id == id {
            return Some(entry);
        }
        if let Some(children) = &mut entry.children {
            if let Some(found) = find_mut(children, id) {
                return Some(found);
            }
        }
    }
    None
}
pub fn tooltip(entries: &[Entry]) -> String {
    let details = entries
        .iter()
        .find(|e| e.id == "details")
        .and_then(|e| e.children.as_deref())
        .unwrap_or_default();
    std::iter::once(
        entries
            .first()
            .map(|e| e.text.as_str())
            .unwrap_or("PinRoute"),
    )
    .chain(
        details
            .iter()
            .filter(|e| matches!(e.id.as_str(), "detail" | "active-route"))
            .map(|e| e.text.as_str()),
    )
    .collect::<Vec<_>>()
    .join("\n")
    .replace("&&", "&")
}
