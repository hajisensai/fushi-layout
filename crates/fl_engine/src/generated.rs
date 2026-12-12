//! 生成内容在选择器匹配后才生成排版子节点；导出一直使用原始文档的节点编号。
use super::{ComputedStyle, Display, DomTree, NodeId, NodeKind};
use crate::dom::DomNode;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Pseudo {
    Before,
    After,
    Marker,
}

impl Pseudo {
    pub(super) fn split(selector: &str) -> (&str, Option<Self>) {
        for (suffix, pseudo) in [
            ("::marker", Self::Marker),
            ("::before", Self::Before),
            ("::after", Self::After),
            (":before", Self::Before),
            (":after", Self::After),
        ] {
            let Some(at) = selector.len().checked_sub(suffix.len()) else {
                continue;
            };
            if selector
                .get(at..)
                .is_some_and(|s| s.eq_ignore_ascii_case(suffix))
            {
                let base = &selector[..at];
                return (if base.is_empty() { "*" } else { base }, Some(pseudo));
            }
        }
        (selector, None)
    }
}

// CSS Syntax §4.3.5：字符串转义，最多六个十六进制位及一个可选空白终止符。
pub(super) fn text(
    value: &str,
    dom: &DomTree,
    id: NodeId,
    read: impl Fn(&str) -> i32,
) -> Option<String> {
    let mut value = value.trim();
    if value.is_empty() {
        return None;
    }
    let mut out = String::new();
    while !value.is_empty() {
        if let Some(rest) = super::strip_prefix_ci(value, "counter(") {
            let (args, tail) = rest.split_once(')')?;
            let (key, kind) = args.split_once(',').unwrap_or((args, "decimal"));
            if key.trim().is_empty() || !kind.trim().eq_ignore_ascii_case("decimal") {
                return None;
            }
            out.push_str(&read(key.trim()).to_string());
            value = tail.trim_start();
            continue;
        }
        if let Some(rest) = super::strip_prefix_ci(value, "attr(") {
            let (name, tail) = rest.split_once(')')?;
            out.push_str(
                dom.attr(id, &name.trim().to_ascii_lowercase())
                    .unwrap_or(""),
            );
            value = tail.trim_start();
            continue;
        }
        let mut chars = value.chars();
        let quote = chars.next()?;
        if !matches!(quote, '\'' | '"') {
            return None;
        }
        loop {
            match chars.next()? {
                c if c == quote => break,
                '\\' => match chars.next()? {
                    '\n' => {}
                    digit if digit.is_ascii_hexdigit() => {
                        let mut code = digit.to_digit(16)?;
                        for _ in 1..6 {
                            let Some(d) =
                                chars.as_str().chars().next().and_then(|v| v.to_digit(16))
                            else {
                                break;
                            };
                            chars.next();
                            code = code * 16 + d;
                        }
                        if chars.as_str().starts_with([' ', '\n', '\t', '\r', '\x0c']) {
                            chars.next();
                        }
                        out.push(
                            char::from_u32(code)
                                .filter(|c| *c != '\0')
                                .unwrap_or('\u{fffd}'),
                        );
                    }
                    c => out.push(c),
                },
                '\n' => return None,
                c => out.push(c),
            }
        }
        value = chars.as_str().trim_start();
    }
    Some(out)
}

type Styles = BTreeMap<NodeId, ComputedStyle>;

/// 只在命中生成内容时分配副本，避免改变源 DOM、:empty 和子节点索引。
pub(crate) fn expand(dom: &DomTree, styles: &Styles) -> Option<(DomTree, Styles)> {
    if !styles.values().any(|s| !s.generated.is_empty()) {
        return None;
    }
    let mut tree = dom.clone();
    let mut computed = styles.clone();
    for (&id, style) in styles {
        for (pseudo, text, child_style) in &style.generated {
            if child_style.display == Display::None {
                continue;
            }
            let elem = tree.nodes.len();
            tree.nodes.push(DomNode {
                id: elem,
                parent: Some(id),
                children: Vec::new(),
                kind: NodeKind::Element {
                    tag: match pseudo {
                        Pseudo::Marker => "::marker",
                        Pseudo::Before => "::before",
                        Pseudo::After => "::after",
                    }
                    .into(),
                    attrs: BTreeMap::new(),
                },
            });
            let children = &mut tree.nodes[id].children;
            match pseudo {
                Pseudo::Before | Pseudo::Marker => children.insert(0, elem),
                Pseudo::After => children.push(elem),
            }
            computed.insert(elem, child_style.clone());
            if !text.is_empty() {
                let child = tree.nodes.len();
                tree.nodes[elem].children.push(child);
                tree.nodes.push(DomNode {
                    id: child,
                    parent: Some(elem),
                    children: Vec::new(),
                    kind: NodeKind::Text(text.clone()),
                });
            }
        }
    }
    Some((tree, computed))
}
