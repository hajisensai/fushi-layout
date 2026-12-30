//! CSS Syntax 3 §4、CSS Fonts 4 §6、§8。先识别记号的边界，再处理字符串和标识符转义。
//! 名称保留大小写。关键字按 ASCII 不区分大小写，分隔符只在未转义时生效。

use super::css_url::{leading_ident, leading_string, string};
use super::sheet_items::{items, Item};
use super::{css_url, find_matching_paren, split_top_level};
use std::collections::BTreeMap;

fn ws(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c')
}

/// 保留各标识符之间的边界。转义出来的空白属于标识符，不能成为第二个关键字。
pub(crate) fn keywords(value: &str) -> String {
    let raw = value.trim_matches(ws);
    if !raw.contains('\\') {
        return raw.to_ascii_lowercase();
    }
    let Some(words) = keyword_sequence(raw) else {
        return raw.to_ascii_lowercase();
    };
    words.join(" ").to_ascii_lowercase()
}

fn keyword_sequence(mut raw: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    while !raw.is_empty() {
        let (word, tail) = leading_ident(raw)?;
        if word.contains(ws) || (!tail.is_empty() && !tail.starts_with(ws)) {
            return None;
        }
        out.push(word);
        raw = tail.trim_start_matches(ws);
    }
    Some(out)
}

/// CSS Fonts 4 的标签是四个可打印 ASCII 字符。指定值保留顺序，含重复的标签。
pub(crate) fn settings<T>(
    value: &str,
    parse: impl Fn(&str) -> Option<T>,
) -> Option<Vec<([u8; 4], T)>> {
    if keywords(value) == "normal" {
        return Some(Vec::new());
    }
    let mut list = Vec::new();
    for part in split_top_level(value, b',') {
        let (tag, rest) = leading_string(part.trim_start_matches(ws))?;
        let bytes: [u8; 4] = tag.as_bytes().try_into().ok()?;
        if !bytes.iter().all(|byte| (0x20..=0x7e).contains(byte)) {
            return None;
        }
        list.push((bytes, parse(rest.trim_matches(ws))?));
    }
    Some(list)
}

/// CSS Fonts 4 §6.12、§8.2。整个列表通过语法校验后，计算值才按解码后的标签取最后一项。
pub(crate) fn computed_settings<T>(list: Vec<([u8; 4], T)>) -> Vec<([u8; 4], T)> {
    list.into_iter()
        .collect::<BTreeMap<_, _>>()
        .into_iter()
        .collect()
}

/// 超出表示范围的有效非负整数按上界钳制。负零仍为零。
pub(crate) fn index(raw: &str) -> Option<u32> {
    let digits = raw.strip_prefix(['+', '-']).unwrap_or(raw);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n = digits.parse::<u32>().unwrap_or(u32::MAX);
    (n == 0 || !raw.starts_with('-')).then_some(n)
}

pub(crate) fn feature_value(raw: &str) -> Option<u32> {
    match keywords(raw).as_str() {
        "" | "on" => Some(1),
        "off" => Some(0),
        _ => index(raw).map(|n| n.min(i32::MAX as u32)),
    }
}

/// 变化轴使用 CSS <number>，小数点后须紧接数字。Rust 还会接受 4.、无穷和 NaN。
pub(crate) fn axis_value(raw: &str) -> Option<f32> {
    if raw
        .split_once('.')
        .is_some_and(|(_, fraction)| !fraction.starts_with(|c: char| c.is_ascii_digit()))
    {
        return None;
    }
    raw.parse::<f32>().ok().filter(|v| v.is_finite())
}

/// CSS Fonts 4 §6.13。OpenType 语言系统标签允许省略尾部填充的空格。
pub(crate) fn language(value: &str) -> Option<Option<String>> {
    if keywords(value) == "normal" {
        return Some(None);
    }
    let tag = string(value.trim_start_matches(ws))?;
    if tag.len() > 4 || !tag.bytes().all(|b| (0x20..=0x7e).contains(&b)) {
        return None;
    }
    Some(Some(tag.trim_end_matches(' ').to_owned()))
}

/// 字面、local() 与 @font-feature-values 使用同一份名称语法。保留原始大小写交给注册表。
fn named_families(prelude: &str) -> Option<Vec<String>> {
    fl_script::shorthand::font_families(prelude)?
        .into_iter()
        .map(|(name, quoted)| {
            let key = name.to_ascii_lowercase();
            if !quoted
                && (crate::fonts::is_generic_family(&key)
                    || matches!(
                        key.as_str(),
                        "caption"
                            | "icon"
                            | "menu"
                            | "message-box"
                            | "small-caption"
                            | "status-bar"
                    ))
            {
                return None;
            }
            Some(name)
        })
        .collect()
}

pub(crate) fn families(prelude: &str) -> Option<Vec<String>> {
    Some(
        named_families(prelude)?
            .iter()
            .map(|name| crate::fonts::normalize_family(name))
            .collect(),
    )
}

/// CSS Fonts 4 §4.2、§4.3.3.1：描述符和本地来源只接受单个具体字族。
pub(super) fn face_name(prelude: &str) -> Option<String> {
    let mut names = named_families(prelude)?;
    if names.len() == 1 {
        names.pop()
    } else {
        None
    }
}

/// CSS Fonts 4 §4.3.1。忽略单个无效或不支持的来源。没有任何有效来源时，整个
/// 描述符无效。离线环境不会加载 local()，但有效的 local() 仍覆盖先前的 src。
pub(super) fn src_urls(value: &str) -> Option<Vec<String>> {
    let mut sources = split_top_level(value, b',')
        .into_iter()
        .filter_map(src_entry)
        .peekable();
    sources.peek()?;
    Some(sources.filter(|url| !url.is_empty()).collect())
}

/// 先按记号分离函数，再对参数做 CSS 解码，避免误认字符串中嵌套的 url()。
fn source_function<'a>(input: &'a str, expected: &str) -> Option<(&'a str, &'a str)> {
    let (name, tail) = leading_ident(input)?;
    if !name.eq_ignore_ascii_case(expected) {
        return None;
    }
    let inner = tail.strip_prefix('(')?;
    let end = find_matching_paren(inner)?;
    Some((&inner[..end], inner[end + 1..].trim_start_matches(ws)))
}

fn src_entry(component: &str) -> Option<String> {
    let item = component.trim_matches(ws);
    if let Some((name, "")) = source_function(item, "local") {
        face_name(name)?;
        return Some(String::new());
    }
    let (arg, mut rest) = source_function(item, "url")?;
    let url = css_url::argument(arg)?;
    if let Some((format, tail)) = source_function(rest, "format") {
        if !format_supported(format, true) {
            return None;
        }
        rest = tail;
    }
    if let Some((tech, tail)) = source_function(rest, "tech") {
        if !split_top_level(tech, b',').into_iter().all(tech_supported) {
            return None;
        }
        rest = tail;
    }
    rest.is_empty().then_some(url)
}

/// format() 的旧式可变字体名只接受字符串。@supports font-format() 只接受标识符。
pub(super) fn format_supported(value: &str, allow_string: bool) -> bool {
    let raw = value.trim_matches(ws);
    let quoted = raw.starts_with(['"', '\'']);
    let format = if quoted {
        let Some(label) = string(raw).filter(|_| allow_string) else {
            return false;
        };
        label.to_ascii_lowercase()
    } else {
        keywords(raw)
    };
    match format.as_str() {
        "truetype" | "opentype" | "woff" | "woff2" | "collection" => true,
        "truetype-variations" | "opentype-variations" | "woff-variations" | "woff2-variations" => {
            quoted
        }
        _ => false,
    }
}

/// src 与 @supports 共用技术支持表。
pub(super) fn tech_supported(value: &str) -> bool {
    matches!(
        keywords(value).as_str(),
        "features-opentype" | "features-aat" | "variations"
    )
}

/// 未知块按整体丢弃，不能把其中嵌套的名字泄漏到外层。
pub(crate) fn blocks(body: &str) -> impl Iterator<Item = (String, &str)> {
    items(body, false).into_iter().filter_map(|item| {
        let Item::Block(prelude, body) = item else {
            return None;
        };
        let (name, rest) = leading_ident(prelude.strip_prefix('@')?)?;
        rest.trim_matches(ws)
            .is_empty()
            .then(|| (name.to_ascii_lowercase(), body))
    })
}

/// <custom-ident> 排除 CSS 全局关键字及 default，但允许作为函数参数的 normal 和 none。
fn alias(text: &str) -> Option<(String, &str)> {
    let (key, tail) = leading_ident(text.trim_start_matches(ws))?;
    if matches!(
        key.to_ascii_lowercase().as_str(),
        "inherit" | "initial" | "unset" | "revert" | "revert-layer" | "default"
    ) {
        return None;
    }
    Some((key, tail.trim_start_matches(ws)))
}

/// 一项语法错误只使该项无效。通过普通规则扫描器辨认块和未转义的分号。
pub(crate) fn definitions(body: &str) -> impl Iterator<Item = (String, Vec<u32>)> + '_ {
    items(body, true).into_iter().filter_map(|item| {
        let Item::Decl(declaration) = item else {
            return None;
        };
        let (key, rest) = alias(declaration)?;
        let values = rest
            .strip_prefix(':')?
            .split(ws)
            .filter(|n| !n.is_empty())
            .map(index)
            .collect::<Option<Vec<_>>>()?;
        (!values.is_empty()).then_some((key, values))
    })
}

pub(crate) enum Variant {
    Keyword(String),
    Function(String, Vec<String>),
}

impl Variant {
    pub(crate) fn keyword(&self) -> Option<&str> {
        match self {
            Self::Keyword(word) => Some(word),
            Self::Function(..) => None,
        }
    }
}

fn arguments(mut text: &str) -> Option<(Vec<String>, &str)> {
    let mut out = Vec::new();
    loop {
        let (key, rest) = alias(text)?;
        out.push(key);
        if let Some(tail) = rest.strip_prefix(')') {
            return Some((out, tail));
        }
        text = rest.strip_prefix(',')?;
    }
}

/// 函数和关键字本身就是记号，两个相邻的函数之间不强制要求空白。
pub(crate) fn variants(mut value: &str) -> Option<Vec<Variant>> {
    let mut out = Vec::new();
    value = value.trim_start_matches(ws);
    while !value.is_empty() {
        let (name, tail) = leading_ident(value)?;
        let lower = name.to_ascii_lowercase();
        if let Some(body) = tail.strip_prefix('(') {
            let (args, rest) = arguments(body)?;
            out.push(Variant::Function(lower, args));
            value = rest.trim_start_matches(ws);
        } else {
            out.push(Variant::Keyword(lower));
            value = tail.trim_start_matches(ws);
        }
    }
    (!out.is_empty()).then_some(out)
}
