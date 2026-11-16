//! Dependency validation shared by both applications; no desktop dependencies.
use std::collections::{HashMap, HashSet};
pub fn validate<'a>(
    entries: impl IntoIterator<Item = (&'a str, Option<&'a str>)>,
) -> Result<(), String> {
    let mut nodes = HashMap::new();
    for (name, parent) in entries {
        if nodes
            .insert(name, parent.filter(|s| !s.is_empty() && *s != "DIRECT"))
            .is_some()
        {
            return Err(format!("节点名称重复：{name}"));
        }
    }
    let mut complete = HashSet::new();
    for start in nodes.keys() {
        let mut seen = HashSet::new();
        let mut current = *start;
        loop {
            if complete.contains(current) {
                break;
            }
            if !seen.insert(current) {
                return Err(format!("前置代理存在循环：{start}"));
            }
            match nodes.get(current) {
                Some(Some(parent)) => current = parent,
                Some(None) => break,
                None => {
                    return Err(format!(
                        "节点「{start}」的前置代理「{current}」不存在或来源已停用"
                    ));
                }
            }
        }
        complete.extend(seen);
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn graph_boundaries() {
        assert!(validate([("a", Some("b")), ("b", Some("DIRECT"))]).is_ok());
        assert!(validate([("a", Some("b"))]).is_err());
        assert!(validate([("a", Some("b")), ("b", Some("a"))]).is_err());
        assert!(validate([("a", None), ("a", None)]).is_err());
    }
}
