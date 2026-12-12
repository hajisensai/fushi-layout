//! CSS Text Decoration 3 §3：着重号按字素簇单独整形。装饰不产生 DOM 文本或选择范围。

use super::{
    horizontal_rt_vertical_span, pick_font_for_cluster, shape_run, snap_layout_unit, DisplayItem,
    InlineItem, LayoutContext, PositionedGlyph, Rect, ShapeOptions,
};
use crate::ruby::vertical_rl_rt_horizontal_span;

impl LayoutContext<'_> {
    pub(super) fn paint_emphasis(&mut self, item: &InlineItem, rect: Rect, vertical: bool) {
        let style = self.style(item.owner_elem);
        let Some(mark) = style.text_emphasis.as_deref() else {
            return;
        };
        if rect.width <= 0.
            || rect.height <= 0.
            || item
                .shaped_text
                .chars()
                .all(|c| c.is_whitespace() || c.is_control())
        {
            return;
        }
        let Some(font) = pick_font_for_cluster(self.fonts, &style.font_family, mark) else {
            return;
        };
        let size = style.font_size * 0.5;
        let lang = self.dom.effective_lang(item.owner_elem);
        let shaped = shape_run(
            mark,
            font,
            ShapeOptions {
                font_size: size,
                font_weight: style.font_weight,
                rtl: false,
                vertical,
                lang: lang.as_deref(),
                letter_spacing: 0.,
                word_spacing: 0.,
                han_kerning: false,
                prev_char: None,
                next_char: None,
                extra_features: &[],
            },
        );
        if shaped.glyphs.is_empty() {
            return;
        }
        let fm = font.metrics(size);
        // 与同一侧的 ruby 共享字面间距，但每个符号独立居中，不拉伸基文。
        let (mut x, mut y) = if vertical {
            let (left, width) = vertical_rl_rt_horizontal_span(
                rect.x,
                rect.width,
                style.font_size,
                size,
                fm,
                false,
                style.emphasis_left,
            );
            (
                left + width / 2.,
                rect.y + (rect.height - shaped.total_advance) / 2.,
            )
        } else {
            let (top, _) = horizontal_rt_vertical_span(
                rect.y,
                self.resolve_font_metrics(style),
                fm,
                false,
                style.emphasis_under,
            );
            (
                rect.x + (rect.width - shaped.total_advance) / 2.,
                top + fm.ascent,
            )
        };
        let baseline_y = y;
        let mut glyphs = Vec::with_capacity(shaped.glyphs.len());
        for g in shaped.glyphs {
            glyphs.push(PositionedGlyph {
                glyph_id: g.glyph_id,
                x: snap_layout_unit(x + g.x_offset),
                y: snap_layout_unit(y - g.y_offset),
                x_advance: g.x_advance,
                y_advance: g.y_advance,
            });
            if vertical {
                y += g.inline_advance(true)
            } else {
                x += g.inline_advance(false)
            }
        }
        let run = DisplayItem::GlyphRun {
            font_family: shaped.font_family,
            font_size: size,
            font_weight: style.font_weight,
            color: style.emphasis_color.unwrap_or(style.color),
            baseline_y,
            glyphs,
        };
        self.display_items.push((item.paint_owner(), run));
    }
}
