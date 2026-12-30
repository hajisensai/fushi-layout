//! UAX #9 §3.4：嵌入层级按段落求出，断行后逐行只重置行尾空白并重排。
use super::{
    Direction, Display, InlineItem, InlinePayload, LayoutContext, LineVisualOrder, LineVisualRun,
    NodeId, ParagraphContext,
};
use crate::glyph_metrics::{backend, GlyphMetricsBackend};
use crate::style::ComputedStyle;
use crate::writing_modes::{
    block_contexts, inline_contexts, ruby_context, BidiContext, ParagraphLevels,
};

/// 归档度量后端保留断行后逐行求解的旧几何。
fn by_paragraph() -> bool {
    backend() == GlyphMetricsBackend::Exact
}

/// 参与外层双向解析的文字。注音柱是隔离的整体，柱内文字另行求解（见 `ruby_bidi`）。
fn bidi_text(item: &InlineItem) -> &str {
    if by_paragraph() && matches!(item.payload, InlinePayload::RubyColumn { .. }) {
        return "\u{FFFC}";
    }
    &item.shaped_text
}

/// 一次行内排版中各段的层级，全部行共用。强制换行分段，跨行与续排不改变结果。
pub(super) struct BidiLevels {
    /// 各行内项在逻辑缓冲区的起点。行内的字素片段会先合并，由此找回原下标。
    starts: Vec<usize>,
    /// `(首项, 末项之后, 层级)`。整个序列为单一 LTR 段时为空。
    paragraphs: Vec<(usize, usize, ParagraphLevels)>,
}

impl BidiLevels {
    /// 从第 `first` 项开始的一行 `line` 的视觉段。`line` 与原序列对不上时返回 `None`。
    fn line_runs(&self, first: usize, line: &[InlineItem]) -> Option<Vec<LineVisualRun>> {
        if line.is_empty() {
            return Some(Vec::new());
        }
        let mut at = Vec::with_capacity(line.len());
        let mut next = first;
        for item in line {
            while *self.starts.get(next)? != item.buf_start {
                next += 1;
            }
            at.push(next);
            next += 1;
        }
        if self.paragraphs.is_empty() {
            return Some(vec![LineVisualRun {
                rtl: false,
                items: (0..line.len()).collect(),
            }]);
        }
        let (from, to) = (at[0], at[at.len() - 1]);
        let index = self.paragraphs.partition_point(|&(_, end, _)| end <= from);
        let (start, _, levels) = self.paragraphs.get(index).filter(|(_, end, _)| to < *end)?;
        let mut slots = vec![None; to - from + 1];
        for (k, &i) in at.iter().enumerate() {
            slots[i - from] = Some(k);
        }
        let runs = levels
            .line_runs(from.checked_sub(*start)?, to - start)
            .into_iter()
            .map(|run| LineVisualRun {
                rtl: run.rtl,
                items: run
                    .pieces
                    .into_iter()
                    .filter_map(|piece| slots[piece + start - from])
                    .collect(),
            })
            .filter(|run| !run.items.is_empty())
            .collect();
        Some(runs)
    }
}

impl LayoutContext<'_> {
    /// 行内祖先的 `direction` / `unicode-bidi` 按 CSS Writing Modes 4 §2.4.2 换成控制符。
    fn bidi_chain(
        &self,
        owner: NodeId,
        container: NodeId,
        block: &[BidiContext],
    ) -> Vec<BidiContext> {
        let mut ancestors: Vec<NodeId> = Vec::new();
        let mut cur = Some(owner);
        while let Some(id) = cur.filter(|&id| id != container) {
            // 只有行内盒注入控制符。原子盒与块盒不参与。
            if self
                .styles
                .get(&id)
                .is_some_and(|s| s.display == Display::Inline)
            {
                ancestors.push(id);
            }
            cur = self.dom.node(id).parent;
        }
        let mut chain = block.to_vec();
        for id in ancestors.into_iter().rev() {
            inline_contexts(id, &self.styles[&id], &mut chain);
        }
        chain
    }

    /// 求整个行内项序列的层级。每段从头打开仍在作用域内的控制符。
    pub(super) fn bidi_levels(
        &self,
        items: &[InlineItem],
        container: NodeId,
        style: &ComputedStyle,
    ) -> BidiLevels {
        let mut paragraphs = Vec::new();
        let mut start = 0;
        for (i, item) in items.iter().enumerate() {
            if item.is_forced_break() {
                paragraphs.push(start..i);
                start = i + 1;
            }
        }
        paragraphs.push(start..items.len());
        self.solve_bidi(items, &paragraphs, container, style, true, |start| {
            self.plaintext_line_direction(items, start, style, &mut None)
                .unwrap_or(style.direction)
        })
    }

    fn solve_bidi(
        &self,
        items: &[InlineItem],
        paragraphs: &[std::ops::Range<usize>],
        container: NodeId,
        style: &ComputedStyle,
        inline: bool,
        base: impl Fn(usize) -> Direction,
    ) -> BidiLevels {
        let block = if inline {
            block_contexts(container, style)
        } else {
            Vec::new()
        };
        // 同一父元素的连续项共用一条链。
        let mut chains: Vec<Vec<BidiContext>> = Vec::new();
        let mut chain_of: Vec<usize> = Vec::with_capacity(items.len());
        let mut last = None;
        let mut plain = true;
        for item in items {
            let ruby = match item.payload {
                InlinePayload::RubyColumn { ruby_elem, .. } if inline && by_paragraph() => {
                    Some(ruby_elem)
                }
                _ => None,
            };
            if last != Some((item.owner_elem, ruby)) {
                last = Some((item.owner_elem, ruby));
                let mut chain = if inline {
                    self.bidi_chain(item.owner_elem, container, &block)
                } else {
                    Vec::new()
                };
                plain &= chain.is_empty()
                    && ruby.is_none_or(|id| self.style(id).direction == Direction::Ltr);
                chain.extend(ruby.map(|id| ruby_context(id, self.style(id))));
                chains.push(chain);
            }
            chain_of.push(chains.len() - 1);
        }
        let ltr = plain
            && paragraphs.iter().all(|r| base(r.start) == Direction::Ltr)
            && items
                .iter()
                .all(|it| crate::text::is_pure_ltr_text(bidi_text(it)));
        BidiLevels {
            starts: items.iter().map(|it| it.buf_start).collect(),
            paragraphs: if ltr {
                Vec::new()
            } else {
                paragraphs
                    .iter()
                    .filter(|r| !r.is_empty())
                    .map(|r| {
                        let pieces: Vec<_> = r
                            .clone()
                            .map(|i| (bidi_text(&items[i]), chains[chain_of[i]].as_slice()))
                            .collect();
                        (
                            r.start,
                            r.end,
                            ParagraphLevels::resolve(&pieces, base(r.start)),
                        )
                    })
                    .collect()
            },
        }
    }

    /// 只有一行、没有段落上下文的文字（注音轨），以及归档度量后端沿用的逐行求解。
    fn lone_line_runs(
        &self,
        line: &[InlineItem],
        container: NodeId,
        style: &ComputedStyle,
        inline: bool,
    ) -> Vec<LineVisualRun> {
        let whole = 0..line.len();
        let levels = self.solve_bidi(
            line,
            std::slice::from_ref(&whole),
            container,
            style,
            inline,
            |_| style.direction,
        );
        levels.line_runs(0, line).unwrap_or_default()
    }

    /// 一行（竖排为一列）按 UAX #9 重排后的视觉顺序（Blink `LogicalLineBuilder::BidiReorder`）：
    /// 视觉段从行左到行右排列，各段内的行内项保持逻辑顺序，`rtl` 段由调用方倒序摆放。
    /// 横排的行左是左边；竖排的行左是排版时的上边（Blink 行内排版恒以 LTR 的书写方向换算物理
    /// 坐标，`sideways-lr` 先自上而下排再镜像）。`para` 为 `None` 时本行自成一段。
    pub(super) fn line_visual_runs(
        &self,
        line_items: &[InlineItem],
        para: Option<ParagraphContext<'_>>,
        container_id: NodeId,
        container_style: &ComputedStyle,
    ) -> LineVisualOrder {
        // UAX #9 L1：行尾的 `<br>`（Blink 文本内容里的换行符，段落分隔符）重置为段落嵌入层级，
        // 自成一段落在基础方向的视觉行尾；不能并入行尾那个逻辑段（例如 RTL 段落末尾的拉丁文）。
        let body = match line_items.split_last() {
            Some((last, body))
                if last.is_forced_break() && body.iter().any(|it| !bidi_text(it).is_empty()) =>
            {
                body
            }
            _ => line_items,
        };
        let rtl = container_style.direction == Direction::Rtl;
        let mut has_rtl = false;
        let mut runs = if body.iter().all(|it| bidi_text(it).is_empty()) {
            // 只有零长度项（如单独的 `<br>`）时按基础方向成一段。
            vec![LineVisualRun {
                rtl,
                items: (0..line_items.len()).collect(),
            }]
        } else {
            let runs = para
                .filter(|_| by_paragraph())
                .and_then(|para| {
                    let first = para.before.len();
                    match para.bidi {
                        Some(levels) => levels.line_runs(first, body),
                        None => {
                            let items = [para.before, line_items, para.after].concat();
                            self.bidi_levels(&items, container_id, container_style)
                                .line_runs(first, body)
                        }
                    }
                })
                .unwrap_or_else(|| self.lone_line_runs(body, container_id, container_style, true));
            has_rtl = runs.iter().any(|run| run.rtl);
            runs
        };
        if body.len() < line_items.len() {
            let run = LineVisualRun {
                rtl,
                items: vec![body.len()],
            };
            if rtl {
                runs.insert(0, run);
            } else {
                runs.push(run);
            }
        }
        let order = LineVisualOrder { runs, has_rtl };
        if self.placing_horizontal_line {
            self.record_caret_runs(line_items, &order);
        }
        order
    }

    /// 行内项 `idx` 在行 `range` 里解析出的方向。
    pub(super) fn item_run_rtl(
        &self,
        items: &[InlineItem],
        range: std::ops::Range<usize>,
        idx: usize,
        levels: &BidiLevels,
        container: NodeId,
        style: &ComputedStyle,
    ) -> bool {
        let line = &items[range.clone()];
        let line = match line.split_last() {
            Some((last, body)) if last.is_forced_break() => body,
            _ => line,
        };
        let runs = by_paragraph()
            .then(|| levels.line_runs(range.start, line))
            .flatten()
            .unwrap_or_else(|| self.lone_line_runs(line, container, style, false));
        idx.checked_sub(range.start)
            .and_then(|k| runs.iter().find(|run| run.items.contains(&k)))
            .map_or(style.direction == Direction::Rtl, |run| run.rtl)
    }
}
