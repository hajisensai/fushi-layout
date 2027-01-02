//! 保留的制表符按制表位前进，对齐 CSS Text 3 §4.2 与 Blink：
//! - `LineBreaker::HandleControlItem` 以制表符所在的行内位置（断行器的 `position_`，此时还没有
//!   提交前一 ruby 柱的末端探出）调用 `ShapeResult::CreateForTabulationCharacters`；
//! - `Font::TabWidth`：制表位间距为 `tab-size` 的像素值（`TabSize::GetPixelSize`，以空格宽度
//!   计时乘以空格宽度加字距与词距），前进量是到下一个制表位的距离，不足半个空格宽时再跳一个
//!   制表位；字体取行内格式化上下文根的字体（`InlineNode::FontForTab`），`tab-size` 取制表符
//!   自身的样式；
//! - 文本项宽度按 `SnappedWidth()` 向上取整到 LayoutUnit。
//!
//! 制表符不整形（Blink 用空格字形占位），独立成项，横排与竖排行内的测量、排布与 ruby 探出
//! 共用这里的推进逻辑。

use super::{ceil_layout_unit, InlineItem, InlinePayload, LayoutContext, NodeId, ParagraphContext};
use crate::style::Display;
use crate::text::{shape_run, ShapeOptions};

/// 保留下来的制表符项（折叠空白时制表符已转为空格）。
pub(super) fn is_preserved_tab(it: &InlineItem) -> bool {
    matches!(it.payload, InlinePayload::Text { .. }) && it.shaped_text == "\t"
}

/// 制表符项自身在行内起始侧的盒边宽度：竖排取逻辑起始边（独立于 `sideways-lr` 镜像与重排），
/// 横排取物理左边（对齐 Blink 左到右累加）。
pub(super) fn tab_start_edge(item: &InlineItem, vertical: bool) -> f64 {
    if vertical {
        item.edges
            .iter()
            .filter(|e| e.start)
            .map(|e| e.advance)
            .sum()
    } else {
        item.edge_width(3)
    }
}

impl LayoutContext<'_> {
    /// 行内格式化上下文的根（最近的非行内祖先），Blink `InlineNode::FontForTab` 取它的字体。
    fn tab_font_root(&self, owner: NodeId) -> NodeId {
        let mut cur = owner;
        while matches!(
            self.style(cur).display,
            Display::Inline | Display::Ruby | Display::RubyText | Display::Contents
        ) {
            match self.dom.node(cur).parent {
                Some(parent) if self.dom.tag_name(parent).is_some() => cur = parent,
                _ => break,
            }
        }
        cur
    }

    /// Blink `Font::TabWidth(font_data, tab_size, position)` 经 `TextRunLayoutUnit::FromFloatRound`
    /// （16.16 定点）后的字形前进量，即 `ShapeResult::Width()`；文本项宽度再向上取整到 LayoutUnit。
    pub(super) fn tab_distance(&self, tab: &InlineItem, position: f64) -> f64 {
        let root = self.style(self.tab_font_root(tab.owner_elem));
        let tab_size = self.style(tab.owner_elem).tab_size;
        let space_vertical = root.writing_mode.is_vertical()
            && crate::writing_modes::is_upright_in_vertical(root, ' ');
        let space_width = self
            .fonts
            .primary_font(&root.font_family)
            .map_or(0.0, |font| {
                shape_run(
                    " ",
                    font,
                    ShapeOptions {
                        font_size: root.font_size,
                        font_weight: root.font_weight,
                        rtl: false,
                        vertical: space_vertical,
                        lang: None,
                        letter_spacing: 0.0,
                        word_spacing: 0.0,
                        han_kerning: false,
                        prev_char: None,
                        next_char: None,
                        extra_features: &[],
                        font: crate::font_features::FontContext::new(root, self.fonts),
                    },
                )
                .total_advance
            });
        let base = tab_size.pixel_size(space_width, root.letter_spacing, root.word_spacing);
        if base <= 0.0 {
            return root.letter_spacing.max(0.0);
        }
        // Blink 取 `fmodf(position, base)`，为负时再加 `base`：与 `rem_euclid` 同义
        // （负缩进使行首位置为负时，制表位仍落在 `base` 的整数倍上）。
        let mut distance = base - position.rem_euclid(base);
        if distance < space_width / 2.0 {
            distance += base;
        }
        (distance * 65536.0).round() / 65536.0
    }

    /// 行内 `line_items[k]`（制表符）的字形前进量（未取整，见 [`Self::tab_distance`]）。
    /// 位置为 `line_items[..k]` 一趟沿行内方向累加的行内尺寸（见 `measure_line_with_tabs`，
    /// 其中的制表符就地求出、不再回调本函数），再加本项起始侧的盒边；行首为制表位原点。
    /// 只测到 `k` 之前：前缀里的 ruby 看不到这个制表符，不提交其后才出现的末端探出，
    /// 也就不会从 ruby 探出回到同一个制表符形成无穷递归。
    /// 需要整行各制表符时用 `line_tab_distances` 一次求齐。
    pub(super) fn tab_distance_in_line(
        &self,
        line_items: &[InlineItem],
        k: usize,
        vertical: bool,
    ) -> f64 {
        let before = &line_items[..k];
        let prefix = self.measure_line_with_tabs(
            before,
            vertical,
            ParagraphContext::around(before, 0, k),
            false,
            None,
        );
        self.tab_distance(
            &line_items[k],
            prefix + tab_start_edge(&line_items[k], vertical),
        )
    }

    /// 行内 `line_items[k]`（制表符）作为文本项的行内尺寸（`SnappedWidth()`）。
    pub(super) fn tab_advance_in_line(
        &self,
        line_items: &[InlineItem],
        k: usize,
        vertical: bool,
    ) -> f64 {
        ceil_layout_unit(self.tab_distance_in_line(line_items, k, vertical))
    }
}
