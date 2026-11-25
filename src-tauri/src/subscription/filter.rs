use super::ParsedProxy;
use anyhow::{Result, anyhow, bail};

pub fn validate_node_filter(
    filter: &crate::models::NodeFilter,
) -> Result<crate::models::NodeFilter> {
    let normalized = filter.clone().normalized();
    if let Some(pat) = normalized.exclude_pattern.as_deref() {
        anyhow::ensure!(
            pat.chars().count() <= 256,
            "自定义过滤规则不能超过 256 个字符"
        );
        if let Some(inner) = extract_regex_pattern(pat)? {
            regex::RegexBuilder::new(inner)
                .case_insensitive(true)
                .size_limit(256 * 1024)
                .build()
                .map_err(|error| anyhow!("自定义过滤正则无效：{error}"))?;
        }
    }
    Ok(normalized)
}

fn extract_regex_pattern(pat: &str) -> Result<Option<&str>> {
    if !pat.starts_with('/') {
        return Ok(None);
    }
    let inner = if let Some(stripped) = pat.strip_suffix("/i") {
        stripped.strip_prefix('/')
    } else if let Some(stripped) = pat.strip_suffix('/') {
        stripped.strip_prefix('/')
    } else {
        None
    };
    let Some(inner) = inner else {
        return Ok(None);
    };
    if inner.is_empty() {
        bail!("自定义过滤正则表达式不能为空");
    }
    Ok(Some(inner))
}

fn is_info_node_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    const INFO_PHRASES: &[&str] = &[
        "剩余流量",
        "套餐到期",
        "到期时间",
        "过期时间",
        "下次重置",
        "距离下次重置",
        "流量重置",
        "已用流量",
        "总流量",
        "官网",
        "最新网址",
        "最新域名",
        "备用域名",
        "防失联",
        "发布页",
        "电报群",
        "tg群",
        "telegram群",
        "官方群",
        "通知群",
        "售后群",
        "交流群",
        "客服",
        "续费",
        "充值",
        "套餐",
        "公告",
        "节点更新",
        "更新订阅",
        "无法使用",
        "维护中",
        "请更新",
        "群组",
        "expire",
        "expired",
        "traffic",
        "remaining",
        "reset",
        "website",
        "official",
        "telegram",
        "support",
        "notice",
        "announcement",
        "bandwidth",
        "quota",
        "subscription",
    ];
    INFO_PHRASES.iter().any(|phrase| lower.contains(phrase))
}

pub fn filter_proxies(
    proxies: Vec<ParsedProxy>,
    filter: &crate::models::NodeFilter,
) -> Result<(Vec<ParsedProxy>, Vec<String>)> {
    let normalized = validate_node_filter(filter)?;
    if normalized.is_default() {
        return Ok((proxies, Vec::new()));
    }
    let custom_regex = normalized
        .exclude_pattern
        .as_deref()
        .and_then(|pat| extract_regex_pattern(pat).ok().flatten())
        .map(|inner| {
            regex::RegexBuilder::new(inner)
                .case_insensitive(true)
                .size_limit(256 * 1024)
                .build()
        })
        .transpose()
        .map_err(|error| anyhow!("自定义过滤正则无效：{error}"))?;
    let custom_keywords: Vec<String> = if custom_regex.is_some() {
        Vec::new()
    } else {
        normalized
            .exclude_pattern
            .as_deref()
            .unwrap_or("")
            .split(['|', ',', '，', '\n'])
            .map(|token| token.trim().to_ascii_lowercase())
            .filter(|token| !token.is_empty())
            .collect()
    };

    let mut kept = Vec::with_capacity(proxies.len());
    let mut filtered_names = Vec::new();
    for proxy in proxies {
        let info_hit = normalized.exclude_info_nodes && is_info_node_name(&proxy.name);
        let custom_hit = if let Some(re) = &custom_regex {
            re.is_match(&proxy.name)
        } else if !custom_keywords.is_empty() {
            let lower = proxy.name.to_ascii_lowercase();
            custom_keywords.iter().any(|kw| lower.contains(kw))
        } else {
            false
        };
        if info_hit || custom_hit {
            filtered_names.push(proxy.name);
        } else {
            kept.push(proxy);
        }
    }
    if kept.is_empty() && !filtered_names.is_empty() {
        bail!(
            "节点过滤规则排除了全部 {} 个节点，请放宽过滤条件",
            filtered_names.len()
        );
    }
    Ok((kept, filtered_names))
}
