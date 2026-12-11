//! 被测端当前支持的样式子集。

use icu_segmenter::options::LineBreakStrictness;
use scraper::{ElementRef, Html, Selector};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum WritingMode {
    #[default]
    Horizontal,
    VerticalRl,
}

impl WritingMode {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Horizontal => "horizontal-tb",
            Self::VerticalRl => "vertical-rl",
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Length {
    Px(f64),
    Em(f64),
}

impl Length {
    fn parse(value: &str) -> Result<Self, String> {
        if value == "0" {
            return Ok(Self::Px(0.0));
        }
        if let Some(number) = value.strip_suffix("px") {
            return Ok(Self::Px(positive_number(number)?));
        }
        if let Some(number) = value.strip_suffix("em") {
            return Ok(Self::Em(positive_number(number)?));
        }
        Err(format!("暂不支持的长度：{value}"))
    }

    fn pixels(self, font_size: f64) -> f64 {
        match self {
            Self::Px(value) => value,
            Self::Em(value) => value * font_size,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Style {
    pub mode: WritingMode,
    pub line_break: LineBreakStrictness,
    pub nowrap: bool,
    pub inline_size: Option<f64>,
    pub margin_block: f64,
    pub margin_inline: f64,
    pub font_locked: bool,
}

enum Declaration {
    Mode(WritingMode),
    LineBreak(LineBreakStrictness),
    Nowrap(bool),
    InlineSize(Length),
    Margin(Length),
    LockedFont,
}

impl Declaration {
    fn parse(pair: &str) -> Result<Self, String> {
        let (name, value) = pair
            .split_once(':')
            .ok_or_else(|| format!("无效的 CSS 声明：{pair}"))?;
        let declaration = match (name.trim(), value.trim()) {
            ("writing-mode", "horizontal-tb") => Self::Mode(WritingMode::Horizontal),
            ("writing-mode", "vertical-rl") => Self::Mode(WritingMode::VerticalRl),
            ("line-break", "auto" | "normal") => Self::LineBreak(LineBreakStrictness::Normal),
            ("line-break", "strict") => Self::LineBreak(LineBreakStrictness::Strict),
            ("line-break", "loose") => Self::LineBreak(LineBreakStrictness::Loose),
            ("white-space", "normal") => Self::Nowrap(false),
            ("white-space", "nowrap") => Self::Nowrap(true),
            ("inline-size", value) => Self::InlineSize(Length::parse(value)?),
            ("margin", value) => Self::Margin(Length::parse(value)?),
            ("font-family", "var(--fl-font-han-simplified)") => Self::LockedFont,
            _ => return Err(format!("暂不支持的 CSS 声明：{pair}")),
        };
        Ok(declaration)
    }

    fn apply(&self, style: &mut Style, font_size: f64) {
        match *self {
            Self::Mode(mode) => style.mode = mode,
            Self::LineBreak(strictness) => style.line_break = strictness,
            Self::Nowrap(nowrap) => style.nowrap = nowrap,
            Self::InlineSize(value) => style.inline_size = Some(value.pixels(font_size)),
            Self::Margin(value) => {
                style.margin_block = value.pixels(font_size);
                style.margin_inline = style.margin_block;
            }
            Self::LockedFont => style.font_locked = true,
        }
    }
}

struct Rule {
    selector: Selector,
    specificity: u8,
    declarations: Vec<Declaration>,
}

pub(crate) struct Stylesheet(Vec<Rule>);

impl Stylesheet {
    pub(crate) fn from_document(document: &Html) -> Result<Self, String> {
        let style_selector = Selector::parse("style").expect("固定选择器有效");
        let mut rules = Vec::new();
        for element in document.select(&style_selector) {
            let css = element.text().collect::<String>();
            for chunk in css.split('}').map(str::trim).filter(|s| !s.is_empty()) {
                let (selector, block) = chunk
                    .split_once('{')
                    .ok_or_else(|| format!("无效的 CSS 规则：{chunk}"))?;
                let selector = selector.trim();
                let name = selector.strip_prefix('.').unwrap_or(selector);
                if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                    return Err(format!("暂不支持的选择器：{selector}"));
                }
                rules.push(Rule {
                    selector: Selector::parse(selector).map_err(|e| format!("{e:?}"))?,
                    specificity: u8::from(selector.starts_with('.')),
                    declarations: parse_declarations(block)?,
                });
            }
        }
        rules.sort_by_key(|rule| rule.specificity);
        Ok(Self(rules))
    }

    pub(crate) fn resolve(
        &self,
        element: ElementRef<'_>,
        parent: Style,
        font_size: f64,
        matrix_mode: WritingMode,
    ) -> Result<Style, String> {
        let mut style = Style {
            inline_size: None,
            margin_block: match element.value().name() {
                "p" => font_size,
                "body" => 8.0,
                _ => 0.0,
            },
            margin_inline: if element.value().name() == "body" {
                8.0
            } else {
                0.0
            },
            ..parent
        };
        for specificity in [0, 1] {
            if specificity == 1 && element.attr("data-fl-matrix-writing-mode").is_some() {
                style.mode = matrix_mode;
            }
            for rule in self
                .0
                .iter()
                .filter(|rule| rule.specificity == specificity && rule.selector.matches(&element))
            {
                for declaration in &rule.declarations {
                    declaration.apply(&mut style, font_size);
                }
            }
        }
        if let Some(inline) = element.attr("style") {
            for declaration in parse_declarations(inline)? {
                declaration.apply(&mut style, font_size);
            }
        }
        Ok(style)
    }
}

fn parse_declarations(block: &str) -> Result<Vec<Declaration>, String> {
    block
        .split(';')
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(Declaration::parse)
        .collect()
}

pub(crate) fn positive_number(value: &str) -> Result<f64, String> {
    match value.parse::<f64>() {
        Ok(value) if value.is_finite() && value >= 0.0 => Ok(value),
        _ => Err(format!("无效的非负数字：{value}")),
    }
}
