//! CSS Writing Modes 4 的书写模式细节：`text-orientation`、`writing-mode: sideways-*`、
//! 竖排行盒的主基线（central / alphabetic）以及 `direction` / `unicode-bidi` 的双向控制符注入。
//!
//! 全部对齐 Blink 的机制，而不是逐个用例打补丁：
//! - 字形朝向：`ComputedStyleBuilder::ComputeFontOrientation`——横排排版模式（`horizontal-tb`、
//!   `sideways-rl`、`sideways-lr`）下 `text-orientation` 无效，竖排时 `mixed` 按 UAX #50
//!   逐字判定、`upright` 全部直立、`sideways` 全部侧转；
//! - 主基线：`ComputedStyle::GetFontBaseline`——字体朝向为竖排混排或竖排直立时用 central，
//!   其余（横排、侧转）用 alphabetic；
//! - 双向：`InlineItemsBuilder::EnterBlock` / `EnterInline` 的控制符注入表（CSS Writing Modes 4
//!   §2.4.2 Table 2），`unicode-bidi: plaintext` 由 `LineBreaker::ComputeBaseDirection`
//!   按强制断行分段，取段内首个强字符（UAX #9 P2/P3，无强字符时取 LTR）。
//!
//! `sideways-rl` / `sideways-lr` 在样式里表示为块流方向（`WritingMode::VerticalRl` /
//! `VerticalLr`）加 `sideways` 标志：块级排版与 `vertical-*` 完全相同，差别只在排版模式
//! （字形全部侧转、alphabetic 基线、不做纵中横）和 `sideways-lr` 的行内方向自下而上。

use unicode_bidi::{bidi_class, BidiClass, BidiInfo, Level};

use crate::dom::{DomTree, NodeId, NodeKind};
use crate::frame::Linear;
use crate::style::{ComputedStyle, Direction, WritingMode};
use crate::text::is_vertical_upright;

/// CSS `text-orientation` 计算值（`sideways-right` 是 `sideways` 的旧别名）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextOrientation {
    Mixed,
    Upright,
    Sideways,
}

/// 实际用于整形的字体朝向（Blink `FontOrientation`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontOrientation {
    /// 横排排版模式：`horizontal-tb` 与 `sideways-*`。
    Horizontal,
    /// 竖排 `text-orientation: mixed`：按 UAX #50 逐字决定直立或侧转。
    VerticalMixed,
    /// 竖排 `text-orientation: upright`：全部直立。
    VerticalUpright,
    /// 竖排 `text-orientation: sideways`：全部侧转。
    VerticalRotated,
}

/// 行盒的主基线（Blink `FontBaseline` 中与书写模式相关的两种）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontBaseline {
    Alphabetic,
    Central,
}

/// CSS `unicode-bidi` 计算值（不继承）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnicodeBidi {
    Normal,
    Embed,
    Isolate,
    BidiOverride,
    IsolateOverride,
    Plaintext,
}

// UAX #9 显式格式化字符。
const LRE: char = '\u{202A}';
const RLE: char = '\u{202B}';
const PDF: char = '\u{202C}';
const LRO: char = '\u{202D}';
const RLO: char = '\u{202E}';
const LRI: char = '\u{2066}';
const RLI: char = '\u{2067}';
const FSI: char = '\u{2068}';
const PDI: char = '\u{2069}';

/// 解析 `writing-mode`，返回块流方向与是否为 `sideways-*`。
///
/// SVG 1.1 旧值按 CSS Writing Modes 3 §3.1.1 映射：`lr`、`lr-tb`、`rl`、`rl-tb` 为
/// `horizontal-tb`，`tb`、`tb-rl` 为 `vertical-rl`。
pub(crate) fn parse_writing_mode(val: &str) -> Option<(WritingMode, bool)> {
    Some(match val.trim().to_ascii_lowercase().as_str() {
        "horizontal-tb" | "lr" | "lr-tb" | "rl" | "rl-tb" => (WritingMode::HorizontalTb, false),
        "vertical-rl" | "tb" | "tb-rl" => (WritingMode::VerticalRl, false),
        "vertical-lr" => (WritingMode::VerticalLr, false),
        "sideways-rl" => (WritingMode::VerticalRl, true),
        "sideways-lr" => (WritingMode::VerticalLr, true),
        _ => return None,
    })
}

/// 解析 `text-orientation`（继承属性）。不认识的值返回 `None`，声明被忽略。
pub(crate) fn parse_text_orientation(
    name: &str,
    val: &str,
    parent: TextOrientation,
) -> Option<TextOrientation> {
    Some(match val.trim().to_ascii_lowercase().as_str() {
        // EPUB 3.3 附录 E.1.1 只为该前缀属性保留这三个旧值。
        "vertical-right" if name == "-epub-text-orientation" => TextOrientation::Mixed,
        "rotate-right" | "rotate-normal" if name == "-epub-text-orientation" => {
            TextOrientation::Sideways
        }
        "mixed" | "initial" => TextOrientation::Mixed,
        "upright" => TextOrientation::Upright,
        "sideways" | "sideways-right" => TextOrientation::Sideways,
        "inherit" | "unset" => parent,
        _ => return None,
    })
}

/// 解析 `unicode-bidi`（非继承属性）。
pub(crate) fn parse_unicode_bidi(val: &str, parent: UnicodeBidi) -> Option<UnicodeBidi> {
    Some(match val.trim().to_ascii_lowercase().as_str() {
        "normal" | "initial" | "unset" => UnicodeBidi::Normal,
        "embed" => UnicodeBidi::Embed,
        "isolate" | "-webkit-isolate" => UnicodeBidi::Isolate,
        "bidi-override" => UnicodeBidi::BidiOverride,
        "isolate-override" | "-webkit-isolate-override" => UnicodeBidi::IsolateOverride,
        "plaintext" | "-webkit-plaintext" => UnicodeBidi::Plaintext,
        "inherit" => parent,
        _ => return None,
    })
}

/// `@supports` 判定：引擎能处理的 `writing-mode` / `text-orientation` / `unicode-bidi` 取值。
pub(crate) fn supports(name: &str, value: &str) -> Option<bool> {
    Some(match name {
        "text-orientation" | "-epub-text-orientation" | "-webkit-text-orientation" => {
            parse_text_orientation(name, value, TextOrientation::Mixed).is_some()
                && !matches!(value, "inherit" | "initial" | "unset")
        }
        "unicode-bidi" => {
            parse_unicode_bidi(value, UnicodeBidi::Normal).is_some()
                && !matches!(value, "inherit" | "initial" | "unset")
        }
        _ => return None,
    })
}

/// HTML 呈现层的双向默认值（Chromium html.css 与 HTML §4.3「dir 属性」）：
/// - `[dir=ltr|rtl|auto]`、`<bdi>`、`<output>`：`unicode-bidi: isolate`；
/// - `<bdo>`：`unicode-bidi: isolate-override`；
/// - `textarea[dir=auto]`、`pre[dir=auto]`：`unicode-bidi: plaintext`；
/// - `dir=auto` 与不带有效 dir 的 `<bdi>`：方向取 [`auto_direction`]。
///
/// 块容器上的 isolate 与 normal 等价（Blink `EnterBlock`），因此这里不区分显示类型。
pub(crate) fn apply_html_bidi_defaults(dom: &DomTree, id: NodeId, style: &mut ComputedStyle) {
    let Some(tag) = dom.tag_name(id) else {
        return;
    };
    let dir = dom.attr(id, "dir").map(str::trim);
    let dir_is = |v: &str| dir.is_some_and(|d| d.eq_ignore_ascii_case(v));
    let has_valid_dir = dir_is("ltr") || dir_is("rtl") || dir_is("auto");
    if matches!(tag, "bdi" | "output") || has_valid_dir {
        style.unicode_bidi = UnicodeBidi::Isolate;
    }
    if tag == "bdo" {
        style.unicode_bidi = UnicodeBidi::IsolateOverride;
    }
    if dir_is("auto") && matches!(tag, "textarea" | "pre") {
        style.unicode_bidi = UnicodeBidi::Plaintext;
    }
    if dir_is("auto") || (tag == "bdi" && !has_valid_dir) {
        style.direction = auto_direction(dom, id);
    }
}

/// HTML「auto 方向性」：按树序找第一个强字符（L → ltr，R / AL → rtl），跳过 `<bdi>`、
/// `<script>`、`<style>`、`<textarea>` 以及带有效 `dir` 属性的后代子树；没有强字符时为 ltr。
pub(crate) fn auto_direction(dom: &DomTree, id: NodeId) -> Direction {
    fn walk(dom: &DomTree, id: NodeId) -> Option<Direction> {
        for &child in &dom.node(id).children {
            match &dom.node(child).kind {
                NodeKind::Text(text) => {
                    if let Some(dir) = first_strong_direction(text, false) {
                        return Some(dir);
                    }
                }
                NodeKind::Element { tag, .. } => {
                    let skip = matches!(tag.as_str(), "bdi" | "script" | "style" | "textarea")
                        || dom.attr(child, "dir").is_some_and(|d| {
                            let d = d.trim();
                            d.eq_ignore_ascii_case("ltr")
                                || d.eq_ignore_ascii_case("rtl")
                                || d.eq_ignore_ascii_case("auto")
                        });
                    if !skip {
                        if let Some(dir) = walk(dom, child) {
                            return Some(dir);
                        }
                    }
                }
                _ => {}
            }
        }
        None
    }
    walk(dom, id).unwrap_or(Direction::Ltr)
}

/// 是否处于横排排版模式（Blink `IsHorizontalTypographicMode`）：`horizontal-tb` 或 `sideways-*`。
pub(crate) fn is_horizontal_typographic(style: &ComputedStyle) -> bool {
    style.writing_mode == WritingMode::HorizontalTb || style.sideways
}

/// Blink `ComputeFontOrientation`：横排排版模式下 `text-orientation` 不起作用。
pub(crate) fn font_orientation(style: &ComputedStyle) -> FontOrientation {
    if is_horizontal_typographic(style) {
        return FontOrientation::Horizontal;
    }
    match style.text_orientation {
        TextOrientation::Mixed => FontOrientation::VerticalMixed,
        TextOrientation::Upright => FontOrientation::VerticalUpright,
        TextOrientation::Sideways => FontOrientation::VerticalRotated,
    }
}

/// 竖排行中该字符是否直立排列（否则侧转 90°）。
///
/// `mixed` 对齐 Blink `OrientationIterator`：UAX #50 `Vertical_Orientation` 不是 `R` 即直立；
/// `upright` 一律直立（Blink `kRotateCanvasUpright`）；`sideways` 与横排排版模式一律侧转。
pub(crate) fn is_upright_in_vertical(style: &ComputedStyle, ch: char) -> bool {
    match font_orientation(style) {
        FontOrientation::VerticalMixed => is_vertical_upright(ch),
        FontOrientation::VerticalUpright => true,
        FontOrientation::VerticalRotated | FontOrientation::Horizontal => false,
    }
}

/// Blink `GetFontBaseline`（非 SVG 元素的 `dominant-baseline` 恒为 auto）：
/// 字体朝向为竖排混排或竖排直立时用 central 基线，其余用 alphabetic 基线。
pub(crate) fn font_baseline(style: &ComputedStyle) -> FontBaseline {
    match font_orientation(style) {
        FontOrientation::VerticalMixed | FontOrientation::VerticalUpright => FontBaseline::Central,
        FontOrientation::VerticalRotated | FontOrientation::Horizontal => FontBaseline::Alphabetic,
    }
}

/// 行内方向是否自下而上（`sideways-lr`）。此时行内起点（ltr）在底边。
pub(crate) fn is_inline_reversed(style: &ComputedStyle) -> bool {
    style.sideways && style.writing_mode == WritingMode::VerticalLr
}

/// 把 `direction` 换算成「物理行内轴从上到下 / 从左到右」意义下的方向，供逻辑边映射使用：
/// `sideways-lr` 的行内轴自下而上，ltr 的起点在底边，等价于自上而下轴上的 rtl。
pub(crate) fn inline_axis_direction(style: &ComputedStyle) -> Direction {
    match (is_inline_reversed(style), style.direction) {
        (false, dir) => dir,
        (true, Direction::Ltr) => Direction::Rtl,
        (true, Direction::Rtl) => Direction::Ltr,
    }
}

/// 侧转字形的线性变换（排版阶段）。
///
/// 顺时针 90°（`[0, 1, -1, 0]`，字形上方朝 +x）用于 `vertical-*` 与 `sideways-rl`；
/// `sideways-lr` 的字形逆时针 90°，上方朝 −x。它的行内轴在整列排完后才沿 y 镜像
/// （见 [`mirror_inline_axis`]），镜像会把 `b`、`d` 取反，所以排版阶段先写 `[0, 1, 1, 0]`，
/// 镜像后恰为逆时针旋转 `[0, -1, 1, 0]`。
pub(crate) fn sideways_linear(style: &ComputedStyle) -> Linear {
    if is_inline_reversed(style) {
        [0., 1., 1., 0.]
    } else {
        crate::frame::SIDEWAYS
    }
}

/// 侧转字形「上方」（over）是否朝物理右侧。逆时针旋转（`sideways-lr`）时朝左。
pub(crate) fn sideways_over_is_right(style: &ComputedStyle) -> bool {
    !is_inline_reversed(style)
}

/// 竖排单列中 alphabetic 主基线的物理 x 坐标（Blink `InlineBoxState::ComputeTextMetrics`）。
///
/// 行距按 `CalculateLeadingSpace` 分配：over 侧取 `floor(L / 2)`，余量给 under 侧；
/// 侧转字形的上方（over）朝 `sideways_over_is_right` 指示的一侧。`col_left` 是行高盒左边，
/// `ascent` / `descent` 为根行内盒（strut）主字体的度量。
pub(crate) fn alphabetic_baseline_x(
    col_left: f64,
    line_height: f64,
    ascent: f64,
    descent: f64,
    over_is_right: bool,
) -> f64 {
    let leading = line_height - (ascent + descent);
    let over_leading = libm::floor(leading / 2.0);
    if over_is_right {
        col_left + line_height - over_leading - ascent
    } else {
        col_left + over_leading + ascent
    }
}

/// 一层双向上下文：`key` 标识产生它的元素（同一元素的上下文在相邻项间共享），
/// `enter` / `exit` 是注入的控制符。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BidiContext {
    pub key: NodeId,
    pub enter: char,
    pub exit: char,
}

/// 块容器自身的 `unicode-bidi` 在 Blink `EnterBlock` 中注入的控制符：
/// `bidi-override` / `isolate-override` 用 LRO/RLO 包住整段；其余取值由段落基础方向处理。
pub(crate) fn block_contexts(key: NodeId, style: &ComputedStyle) -> Vec<BidiContext> {
    match style.unicode_bidi {
        UnicodeBidi::BidiOverride | UnicodeBidi::IsolateOverride => vec![BidiContext {
            key,
            enter: if style.direction == Direction::Ltr {
                LRO
            } else {
                RLO
            },
            exit: PDF,
        }],
        _ => Vec::new(),
    }
}

/// CSS Ruby 1 §3.5：ruby 容器在外层行中是一个隔离单位，内部各柱按容器自身的方向排列。
pub(crate) fn ruby_context(key: NodeId, style: &ComputedStyle) -> BidiContext {
    BidiContext {
        key,
        enter: match (style.unicode_bidi, style.direction) {
            (UnicodeBidi::Plaintext, _) => FSI,
            (_, Direction::Ltr) => LRI,
            (_, Direction::Rtl) => RLI,
        },
        exit: PDI,
    }
}

/// 行内元素在 Blink `EnterInline` 中注入的控制符（CSS Writing Modes 4 §2.4.2 Table 2）。
pub(crate) fn inline_contexts(key: NodeId, style: &ComputedStyle, out: &mut Vec<BidiContext>) {
    let ltr = style.direction == Direction::Ltr;
    let pick = |l: char, r: char| if ltr { l } else { r };
    match style.unicode_bidi {
        UnicodeBidi::Normal => {}
        UnicodeBidi::Embed => out.push(BidiContext {
            key,
            enter: pick(LRE, RLE),
            exit: PDF,
        }),
        UnicodeBidi::BidiOverride => out.push(BidiContext {
            key,
            enter: pick(LRO, RLO),
            exit: PDF,
        }),
        UnicodeBidi::Isolate => out.push(BidiContext {
            key,
            enter: pick(LRI, RLI),
            exit: PDI,
        }),
        UnicodeBidi::Plaintext => out.push(BidiContext {
            key,
            enter: FSI,
            exit: PDI,
        }),
        UnicodeBidi::IsolateOverride => {
            out.push(BidiContext {
                key,
                enter: FSI,
                exit: PDI,
            });
            out.push(BidiContext {
                key,
                enter: pick(LRO, RLO),
                exit: PDF,
            });
        }
    }
}

/// L1 对空白重置的分类，取自解析前的原始类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LineEndClass {
    /// S / B：自身与其前的空白恒重置。
    Separator,
    /// WS 与隔离控制符：位于分隔符前或行尾时重置。
    Whitespace,
    /// X9 移除的 BN 与嵌入控制符：不隔断两侧的空白。
    Removed,
    Other,
}

/// 段落文本中一个片段或注入控制符的嵌入层级。
#[derive(Debug, Clone, Copy)]
struct LevelEntry {
    level: u8,
    class: LineEndClass,
    /// 片段下标。注入的控制符为 `None`：它们不占行内项，但仍隔开两侧的同级片段。
    piece: Option<usize>,
}

/// 一行内的视觉段：从行左到行右排列，`pieces` 保持逻辑顺序。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LevelRun {
    pub rtl: bool,
    pub pieces: Vec<usize>,
}

/// 一个 UAX #9 段落（强制换行之间）的嵌入层级。§3.4 规定层级按整段求出，
/// 断行后逐行只做 L1 与 L2，所以各行共用同一份结果。
#[derive(Debug, Clone)]
pub(crate) struct ParagraphLevels {
    base: u8,
    entries: Vec<LevelEntry>,
    /// 片段下标到 `entries` 下标。
    at: Vec<usize>,
}

impl ParagraphLevels {
    /// `pieces` 按逻辑顺序给出 `(文本, 自外向内的双向上下文链)`。
    pub(crate) fn resolve(pieces: &[(&str, &[BidiContext])], base: Direction) -> Self {
        let mut text = String::new();
        // (字节起点, 字节终点, 片段下标)
        let mut spans: Vec<(usize, usize, Option<usize>)> = Vec::with_capacity(pieces.len());
        let mut open: Vec<BidiContext> = Vec::new();
        let push = |text: &mut String, spans: &mut Vec<_>, s: &str, piece| {
            let start = text.len();
            text.push_str(s);
            spans.push((start, text.len(), piece));
        };
        let mut buf = [0_u8; 4];
        for (i, &(piece, chain)) in pieces.iter().enumerate() {
            let common = open
                .iter()
                .zip(chain.iter())
                .take_while(|(a, b)| a == b)
                .count();
            while open.len() > common {
                if let Some(ctx) = open.pop() {
                    push(&mut text, &mut spans, ctx.exit.encode_utf8(&mut buf), None);
                }
            }
            for ctx in &chain[common..] {
                push(&mut text, &mut spans, ctx.enter.encode_utf8(&mut buf), None);
                open.push(*ctx);
            }
            push(&mut text, &mut spans, piece, Some(i));
        }
        let base_level = match base {
            Direction::Ltr => Level::ltr(),
            Direction::Rtl => Level::rtl(),
        };
        let info = BidiInfo::new(&text, Some(base_level));
        let mut entries: Vec<LevelEntry> = Vec::with_capacity(spans.len());
        let mut at = vec![0; pieces.len()];
        for (start, end, piece) in spans {
            if let Some(i) = piece {
                at[i] = entries.len();
            }
            entries.push(if start == end {
                // 空片段（软连字符等）没有自己的层级，分行后取本行内的邻居。
                LevelEntry {
                    level: base_level.number(),
                    class: LineEndClass::Removed,
                    piece,
                }
            } else {
                LevelEntry {
                    level: info.levels[start].number(),
                    class: line_end_class(&info.original_classes[start..end]),
                    piece,
                }
            });
        }
        Self {
            base: base_level.number(),
            entries,
            at,
        }
    }

    /// 片段 `[first, last]` 组成一行时的视觉段（L1、L2）。
    pub(crate) fn line_runs(&self, first: usize, last: usize) -> Vec<LevelRun> {
        let mut line = self.entries[self.at[first]..=self.at[last]].to_vec();
        let mut trailing = true;
        for entry in line.iter_mut().rev() {
            match entry.class {
                LineEndClass::Separator => trailing = true,
                LineEndClass::Whitespace | LineEndClass::Removed => {}
                LineEndClass::Other => trailing = false,
            }
            if trailing && entry.class != LineEndClass::Removed {
                entry.level = self.base;
            }
        }
        // X9 移除的字符与空片段沿用本行内的前一层级。行首没有前邻时取后邻，
        // 不能跨到上一行或下一行取值。
        let mut previous = line
            .iter()
            .find(|e| e.class != LineEndClass::Removed)
            .map_or(self.base, |e| e.level);
        for entry in &mut line {
            if entry.class == LineEndClass::Removed {
                entry.level = previous;
            }
            previous = entry.level;
        }
        let mut runs: Vec<(u8, LevelRun)> = Vec::new();
        for entry in &line {
            if runs.last().is_none_or(|(level, _)| *level != entry.level) {
                runs.push((
                    entry.level,
                    LevelRun {
                        rtl: entry.level % 2 == 1,
                        pieces: Vec::new(),
                    },
                ));
            }
            if let Some((_, run)) = runs.last_mut() {
                run.pieces.extend(entry.piece);
            }
        }
        reorder_visual(runs)
            .into_iter()
            .filter(|run| !run.pieces.is_empty())
            .collect()
    }
}

/// 整个片段都由可重置字符组成时才参与 L1；空格带附标时不是空白。
fn line_end_class(classes: &[BidiClass]) -> LineEndClass {
    use BidiClass::{B, BN, FSI, LRE, LRI, LRO, PDF, PDI, RLE, RLI, RLO, S, WS};
    let mut out = LineEndClass::Removed;
    for class in classes {
        match class {
            S | B => return LineEndClass::Separator,
            WS | LRI | RLI | FSI | PDI => out = LineEndClass::Whitespace,
            BN | LRE | RLE | LRO | RLO | PDF => {}
            _ => return LineEndClass::Other,
        }
    }
    out
}

/// UAX #9 L2：从最高层级到最低奇数层级，依次把层级不低于它的连续段整体反转。
pub(crate) fn reorder_visual<T>(mut runs: Vec<(u8, T)>) -> Vec<T> {
    let max = runs.iter().map(|(l, _)| *l).max().unwrap_or(0);
    let min_odd = runs
        .iter()
        .map(|(l, _)| *l)
        .filter(|l| l % 2 == 1)
        .min()
        .unwrap_or(max + 1);
    let mut level = max;
    while level >= min_odd && level > 0 {
        let mut i = 0;
        while i < runs.len() {
            if runs[i].0 >= level {
                let start = i;
                while i < runs.len() && runs[i].0 >= level {
                    i += 1;
                }
                runs[start..i].reverse();
            } else {
                i += 1;
            }
        }
        level -= 1;
    }
    runs.into_iter().map(|(_, r)| r).collect()
}

/// UAX #9 P2/P3：段落首个强字符决定基础方向，`skip_isolates` 时跳过隔离符与其配对 PDI
/// 之间的字符；没有强字符时返回 `None`（调用方按 Blink 取 LTR）。`text` 须已按段落切好。
pub(crate) fn first_strong_direction(text: &str, skip_isolates: bool) -> Option<Direction> {
    let mut isolate_depth = 0usize;
    for c in text.chars() {
        match bidi_class(c) {
            BidiClass::LRI | BidiClass::RLI | BidiClass::FSI if skip_isolates => {
                isolate_depth += 1;
            }
            BidiClass::PDI if skip_isolates => {
                isolate_depth = isolate_depth.saturating_sub(1);
            }
            BidiClass::L if isolate_depth == 0 => return Some(Direction::Ltr),
            BidiClass::R | BidiClass::AL if isolate_depth == 0 => return Some(Direction::Rtl),
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(key: NodeId, enter: char, exit: char) -> BidiContext {
        BidiContext { key, enter, exit }
    }

    #[test]
    fn writing_mode_keywords_map_to_block_flow_and_sideways_flag() {
        assert_eq!(
            parse_writing_mode("sideways-rl"),
            Some((WritingMode::VerticalRl, true))
        );
        assert_eq!(
            parse_writing_mode("SIDEWAYS-LR"),
            Some((WritingMode::VerticalLr, true))
        );
        assert_eq!(
            parse_writing_mode("tb-rl"),
            Some((WritingMode::VerticalRl, false))
        );
        assert_eq!(
            parse_writing_mode("lr-tb"),
            Some((WritingMode::HorizontalTb, false))
        );
        assert_eq!(parse_writing_mode("diagonal"), None);
    }

    #[test]
    fn text_orientation_accepts_legacy_alias() {
        assert_eq!(
            parse_text_orientation("text-orientation", "sideways-right", TextOrientation::Mixed),
            Some(TextOrientation::Sideways)
        );
        assert_eq!(
            parse_text_orientation("text-orientation", "inherit", TextOrientation::Upright),
            Some(TextOrientation::Upright)
        );
        assert_eq!(
            parse_text_orientation("text-orientation", "auto", TextOrientation::Mixed),
            None
        );
    }

    #[test]
    fn alphabetic_baseline_gives_floor_half_leading_to_the_over_side() {
        // 行高 30、升部 14、降部 4：行距 12，over 侧 6。
        assert_eq!(alphabetic_baseline_x(100., 30., 14., 4., true), 110.);
        assert_eq!(alphabetic_baseline_x(100., 30., 14., 4., false), 120.);
        // 奇数行距：over 侧向下取整。
        assert_eq!(
            alphabetic_baseline_x(0., 31., 14., 4., true),
            31. - 6. - 14.
        );
    }

    #[test]
    fn first_strong_skips_isolates_only_when_asked() {
        let text = "123 \u{2067}\u{05D0}\u{2069} abc";
        assert_eq!(first_strong_direction(text, true), Some(Direction::Ltr));
        assert_eq!(first_strong_direction(text, false), Some(Direction::Rtl));
        assert_eq!(first_strong_direction("123 !?", true), None);
    }

    fn shape(runs: &[LevelRun]) -> Vec<(bool, &[usize])> {
        runs.iter().map(|r| (r.rtl, r.pieces.as_slice())).collect()
    }

    #[test]
    fn override_reverses_latin_inside_ltr_paragraph() {
        // 「ab」+ <bdo dir=rtl>「cd」</bdo> + 「ef」：中间片段被 RLO 强制为 RTL。
        let rlo = [ctx(7, RLO, PDF)];
        let none: &[BidiContext] = &[];
        let pieces = [("ab", none), ("cd", &rlo[..]), ("ef", none)];
        let levels = ParagraphLevels::resolve(&pieces, Direction::Ltr);
        assert_eq!(
            shape(&levels.line_runs(0, 2)),
            [(false, &[0][..]), (true, &[1]), (false, &[2])]
        );
    }

    #[test]
    fn isolate_keeps_neighbouring_numbers_out_of_rtl_run() {
        // RTL 段落里隔离的 LTR 片段不与后面的数字合并成一段。
        let lri = [ctx(3, LRI, PDI)];
        let none: &[BidiContext] = &[];
        let pieces = [("\u{05D0} ", none), ("ab", &lri[..]), (" 12", none)];
        let levels = ParagraphLevels::resolve(&pieces, Direction::Rtl);
        let runs = levels.line_runs(0, 2);
        assert!(runs.contains(&LevelRun {
            rtl: false,
            pieces: vec![1]
        }));
        // 各段恰好覆盖全部片段一次。
        let mut covered: Vec<usize> = runs.iter().flat_map(|r| r.pieces.clone()).collect();
        covered.sort_unstable();
        assert_eq!(covered, [0, 1, 2]);
    }

    #[test]
    fn adjacent_isolates_stay_separate_runs() {
        // 两个相邻隔离在 RTL 段落中按段落方向排列，不能因层级相同并成一个 LTR 段。
        let (a, b) = ([ctx(3, LRI, PDI)], [ctx(4, LRI, PDI)]);
        let pieces = [("ab", &a[..]), ("cd", &b[..])];
        let levels = ParagraphLevels::resolve(&pieces, Direction::Rtl);
        assert_eq!(
            shape(&levels.line_runs(0, 1)),
            [(false, &[1][..]), (false, &[0])]
        );
    }

    #[test]
    fn lines_keep_paragraph_levels_and_reset_only_trailing_whitespace() {
        let none: &[BidiContext] = &[];
        // W7：数字前最近的强字符是上一行的 L，层级为 2 而不是 1 上的 EN。
        let pieces = ["\u{05D2}", " ", "ab", " ", "12", " ", "34"].map(|t| (t, none));
        let levels = ParagraphLevels::resolve(&pieces, Direction::Rtl);
        assert_eq!(shape(&levels.line_runs(4, 6)), [(false, &[4, 5, 6][..])]);
        // L1：同一空格在行中为 2 级，在行尾回到段落层级，落到 RTL 行的左端。
        assert_eq!(
            shape(&levels.line_runs(2, 3)),
            [(true, &[3][..]), (false, &[2])]
        );
        // N1：行尾中性字符夹在两行的 R 之间，仍是 RTL。
        let pieces = ["\u{05D0}", "!", " ", "\u{05D1}"].map(|t| (t, none));
        let levels = ParagraphLevels::resolve(&pieces, Direction::Ltr);
        assert_eq!(shape(&levels.line_runs(0, 1)), [(true, &[0, 1][..])]);
    }

    #[test]
    fn empty_pieces_follow_their_own_line() {
        let none: &[BidiContext] = &[];
        // 软连字符断行后留在上一行，不能取下一行首字的层级。
        let pieces = ["ab", "", "\u{05D0}"].map(|t| (t, none));
        let levels = ParagraphLevels::resolve(&pieces, Direction::Ltr);
        assert_eq!(shape(&levels.line_runs(0, 1)), [(false, &[0, 1][..])]);
    }
}
