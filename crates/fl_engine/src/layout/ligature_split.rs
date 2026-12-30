//! CSS Text 3 §6.4.3：两端对齐使两字间距不为零时，不应采用可选连字。
//! 字体强制的连字（`rlig`、作者 `font-feature-settings` 指定的特性）拆不开，按一个整体扩展。
use super::{
    ComputedStyle, InlineItem, JustifySlot, LayoutContext, LineVisualOrder, ParagraphContext,
    StyledFontSubrun,
};

/// 一行内落入连字内部的扩展机会。
#[derive(Default)]
pub(super) struct LigatureSplit {
    /// 与行内项对齐，见 `ParagraphContext::unligated`。空表示没有需要拆开的连字。
    pub(super) unligated: Vec<bool>,
    /// 已要求拆开的边界 `(左项, 右项)`。
    split: Vec<(usize, usize)>,
    /// 不能拆开的边界，不得分配间距。
    kept: Vec<(usize, usize)>,
}

impl LigatureSplit {
    pub(super) fn drop_kept(&self, slots: &mut Vec<JustifySlot>) {
        slots.retain(|slot| {
            !self
                .kept
                .iter()
                .any(|&(left, right)| slot.unit == if slot.before { right } else { left })
        });
    }

    /// 按本次整形与逻辑间距更新边界，返回真时须重新整形并重新分配。
    ///
    /// `covered[i]` 表示第 `i` 项的文字并入了前一项的字形。拆开后的文字更宽，
    /// `has_room` 为假说明本行因此没有余量，此时保留连字。
    pub(super) fn refine(
        &mut self,
        items: &[InlineItem],
        covered: &[bool],
        spacing: &[(f64, f64)],
        has_room: bool,
    ) -> bool {
        if !self.unligated.is_empty() && !has_room {
            self.unligated.clear();
            self.kept.append(&mut self.split);
            return true;
        }
        let mut changed = false;
        let mut left = None;
        for (i, item) in items.iter().enumerate() {
            if item.is_invisible() {
                continue;
            }
            let previous = left.replace(i);
            let Some(left) = previous.filter(|_| covered[i]) else {
                continue;
            };
            if spacing[left].1 + spacing[i].0 <= 0. {
                continue;
            }
            changed = true;
            if self.split.contains(&(left, i)) {
                self.kept.push((left, i));
                continue;
            }
            self.split.push((left, i));
            self.unligated.resize(items.len(), false);
            self.unligated[left..=i].fill(true);
        }
        changed
    }
}

impl LayoutContext<'_> {
    /// 竖排列的整形与摆放在同一趟完成，分配间距前先求出并入连字的项。
    pub(super) fn covered_in_column(
        &self,
        items: &[InlineItem],
        para: ParagraphContext<'_>,
        visual: &LineVisualOrder,
        spacing: &[(f64, f64)],
        trim_start: bool,
        compress_end: bool,
    ) -> Vec<bool> {
        let mut covered = vec![false; items.len()];
        // 表意文字、假名与谚文之间没有可选连字，纯中日韩列不必多整形一遍。
        let exact =
            crate::glyph_metrics::backend() == crate::glyph_metrics::GlyphMetricsBackend::Exact;
        let candidate = |(item, &(before, after)): (&InlineItem, &(f64, f64))| {
            before + after > 0.
                && item.is_plain_text()
                && item
                    .shaped_text
                    .chars()
                    .any(|c| c.is_alphabetic() && c < '\u{2E80}')
        };
        if !exact || !items.iter().zip(spacing).any(candidate) {
            return covered;
        }
        for run in &visual.runs {
            for group in run.items.chunk_by(|&a, &b| {
                items[a].is_shape_text() && items[b].is_shape_text() && a + 1 == b
            }) {
                if !items[group[0]].is_shape_text() {
                    continue;
                }
                for sub in self.split_indexed_style_font_runs(items, group, true) {
                    let shaped = self.shape_line_subrun(
                        items,
                        &sub,
                        para,
                        run.rtl,
                        true,
                        trim_start,
                        compress_end,
                    );
                    if let Some(shaped) = shaped {
                        let clusters = shaped.glyphs.iter().map(|g| g.cluster_byte);
                        mark_covered(items, &sub, clusters, &mut covered);
                    }
                }
            }
        }
        covered
    }
}

/// 未得到自己字形的项。一个 HarfBuzz 簇从首项覆盖到下一簇之前。
pub(super) fn mark_covered(
    items: &[InlineItem],
    sub: &StyledFontSubrun,
    clusters: impl Iterator<Item = usize>,
    covered: &mut [bool],
) {
    for &li in &sub.item_indices {
        covered[li] = items[li].is_plain_text() && !items[li].shaped_text.is_empty();
    }
    for byte in clusters {
        let at = sub.local_ranges.partition_point(|&(_, end)| end <= byte);
        if let Some(&li) = sub.item_indices.get(at) {
            covered[li] = false;
        }
    }
}

/// 与非零 `letter-spacing` 停用同一组可选特性，作者明确设置的标签除外。
pub(super) fn push_unligated(
    style: &ComputedStyle,
    sub: &StyledFontSubrun,
    unligated: &[bool],
    out: &mut Vec<rustybuzz::Feature>,
) {
    if unligated.is_empty() {
        return;
    }
    let tags = [*b"liga", *b"clig", *b"dlig", *b"hlig", *b"calt"];
    for (&li, &(start, end)) in sub.item_indices.iter().zip(&sub.local_ranges) {
        if !unligated.get(li).is_some_and(|&on| on) || start == end {
            continue;
        }
        for tag in tags {
            let settings = &style.font_variant.feature_settings;
            if settings.iter().all(|(set, _)| *set != tag) {
                // `Feature::new` 会把开区间的末端再减一，单字节区间因此失效，须直接给出末端。
                out.push(rustybuzz::Feature {
                    tag: rustybuzz::ttf_parser::Tag::from_bytes(&tag),
                    value: 0,
                    start: start as u32,
                    end: end as u32,
                });
            }
        }
    }
}
