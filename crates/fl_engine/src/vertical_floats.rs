//! 竖排书写模式（`vertical-rl` / `vertical-lr`）中的浮动（CSS Writing Modes 3 §7.1：
//! 浮动、清除与行盒避让都按逻辑方向进行；对应 Blink 在任意书写模式下共用的
//! `ExclusionSpace`，它本身就以 BFC 逻辑坐标工作）。
//!
//! 竖排的块流与行内列在本引擎里是另一条排版路径（`layout_vertical_block*`、
//! `layout_inline_vertical`），子盒先以 x = 0 排好，块向位置在整列排完后才换算成物理 x。
//! 因此竖排的浮动用逻辑坐标登记在独立的 [`ExclusionSpace`]（`vertical_exclusions`）里：
//! - 块向：距所属竖排 BFC 根内容区块起始边（rl 为右缘、lr 为左缘）的距离；
//!   `vertical_flow_base` 是当前容器内容区块起始边在这个坐标系里的偏移；
//! - 行内向：物理 y，与横排的行内坐标一样是绝对坐标，嵌套容器的内边距不会使浮动与行、块
//!   错位。`float: left` 是 line-left，竖排里就是上方。
//!
//! 块级浮动、`clear`、行内浮动与列（竖排的行盒）的逐列可用高度都在这里处理；
//! 列宽的逐列区间与横排一样经由 `line_width_at` 交给断行。

use super::floats::{
    anchor_on_line, first_segment_end, line_capacity, ExclusionSpace, LineSlot, SlotRounds,
};
use super::{line_indent, rejoin_cluster_fragments, trim_trailing_spaces};
use super::{
    ComputedStyle, InlineItem, LayoutContext, LengthOrAuto, LineInfo, VerticalBlockResult,
    VerticalInlineSpace,
};
use crate::dom::{NodeId, NodeKind};
use crate::style::{Display, FloatSide, WritingMode};

const EPS: f64 = 1e-9;

/// 避让浮动的重排最多嵌套的层数。每层格式化上下文都重试时，总次数会随嵌套深度指数增长；
/// 到达上限后不再试排，独立格式化上下文直接放到能容纳整个包含块宽度的位置
/// （CSS 2.1 §9.5 允许改放到浮动之下），总次数因此是深度的多项式。
pub(super) const MAX_VERTICAL_RETRIES: usize = 2;

/// 进入竖排块容器前保存的外层排除区与块向基准。
pub(super) struct SavedVerticalSpace(Option<(ExclusionSpace, f64)>);

/// 竖排行内内容排完后已放置的浮动：（浮动, 边框盒块起始距容器内容区块起始边的偏移,
/// 边框盒块向尺寸），由调用方在总宽确定后换算成物理 x。
pub(super) type PlacedVerticalFloats = Vec<(NodeId, f64, f64)>;

/// 由已排的列求各列（列前注解间隙, 列宽）。
type ColumnWidthsFn<'a, T> = &'a dyn Fn(&mut T, &[LineInfo], &[InlineItem]) -> Vec<(f64, f64)>;

impl LayoutContext<'_> {
    /// 建立独立格式化上下文的竖排盒子使用自己的排除区，块向基准归零；返回外层状态。
    pub(super) fn enter_vertical_bfc(&mut self, owns_space: bool) -> SavedVerticalSpace {
        SavedVerticalSpace(owns_space.then(|| {
            (
                std::mem::take(&mut self.vertical_exclusions),
                std::mem::replace(&mut self.vertical_flow_base, 0.),
            )
        }))
    }

    pub(super) fn leave_vertical_bfc(&mut self, saved: SavedVerticalSpace) {
        if let Some((space, base)) = saved.0 {
            self.vertical_exclusions = space;
            self.vertical_flow_base = base;
        }
    }

    /// 竖排 BFC 根的自动块尺寸要包含其中全部浮动的外边距盒（同横排 CSS 2.1 §10.6.7）。
    pub(super) fn vertical_floats_extent(&self) -> Option<f64> {
        self.vertical_exclusions.max_bottom()
    }

    /// 浮动在竖排中的行内尺寸（物理高度）：内容高度与外边距盒高度。auto 时按收缩包裹
    /// `min(max-content, max(min-content, 可用空间))`（CSS 2.1 §10.3.5 的逻辑对应）。
    fn vertical_float_sizes(&mut self, id: NodeId, inline_size: f64) -> (f64, f64) {
        let mut s = self.style(id).clone();
        s.resolve_box_percentages(inline_size);
        if s.writing_mode.is_vertical() {
            self.resolve_inline_keywords(id, &mut s, Some(inline_size));
        }
        let [mt, _, mb, _] = s.margin;
        let vp = s.padding[0] + s.padding[2] + s.border_width[0] + s.border_width[2];
        let specified = self.resolve_length_raw(s.height, Some(inline_size));
        if specified.is_none() && !s.writing_mode.is_vertical() {
            // 正交横排浮动的行内占用是它的块尺寸，按实际宽度排版后才知道。
            let outer = self
                .with_resolved_box(id, &s, |ctx| ctx.measure_orthogonal_block(id))
                .height;
            return ((outer - vp).max(0.), mt + outer + mb);
        }
        let content = match specified {
            Some(h) => Self::to_content_size(h, vp, s.box_sizing),
            None => {
                let (min, max) = self.vertical_intrinsic_heights(id);
                (inline_size - mt - mb - vp).max(min).min(max)
            }
        };
        let content = self
            .clamp_content_height(content, &s, Some(inline_size), vp)
            .max(0.);
        (content, mt + content + vp + mb)
    }

    /// 竖排的 CSS 2.1 §9.5.1：在块向 `block_start`（BFC 逻辑坐标）起放置浮动并登记排除区。
    /// `content_y` / `inline_size` 是包含块内容区的顶边与高度。返回边框盒块起始（BFC 逻辑
    /// 坐标）与边框盒块向尺寸（物理宽度）；物理 x 由调用方在容器总宽确定后换算。
    pub(super) fn place_vertical_float(
        &mut self,
        id: NodeId,
        block_start: f64,
        content_y: f64,
        inline_size: f64,
        writing_mode: WritingMode,
    ) -> (f64, f64) {
        let mut s = self.style(id).clone();
        s.resolve_box_percentages(inline_size);
        let is_lr = writing_mode == WritingMode::VerticalLr;
        // 块向起止外边距：rl 的块起始在右，lr 在左。
        let (ms, me) = if is_lr {
            (s.margin[3], s.margin[1])
        } else {
            (s.margin[1], s.margin[3])
        };
        let vertical = s.writing_mode.is_vertical();
        // 正交横排浮动先排版再定位：行内占用是排出的高度；上外边距由
        // `layout_orthogonal_horizontal_block` 加上。
        let layout = |ctx: &mut Self, y: f64, fixed: Option<f64>| {
            ctx.layout_vertical_block(
                id,
                0.,
                y,
                VerticalInlineSpace::definite(inline_size).with_fixed(fixed),
                true,
                false,
                writing_mode,
            )
            .border_width
        };
        let (laid, content_h, outer_inline) = if vertical {
            let (content_h, outer) = self.vertical_float_sizes(id, inline_size);
            (None, content_h, outer)
        } else {
            let width = layout(self, content_y, None);
            let height = self.box_rects.get(&id).map_or(0., |r| r.height);
            (Some(width), height, s.margin[0] + height + s.margin[2])
        };
        let mut top = block_start;
        if let Some(t) = self.vertical_exclusions.last_float_top() {
            top = top.max(t);
        }
        if let Some(c) = self.vertical_exclusions.clearance_offset(s.clear) {
            top = top.max(c);
        }
        let opp = self.vertical_exclusions.find_opportunity(
            top,
            content_y,
            content_y + inline_size,
            outer_inline,
            0.,
        );
        let inline_start = if s.float == FloatSide::Left {
            opp.left
        } else {
            opp.right - outer_inline
        };
        let border_width = match laid {
            Some(width) => {
                self.shift_subtree_y(id, inline_start - content_y);
                width
            }
            None => {
                let fixed = matches!(s.height, LengthOrAuto::Auto).then_some(content_h);
                layout(self, inline_start + s.margin[0], fixed)
            }
        };
        let outer_block = (ms + border_width + me).max(0.);
        self.vertical_exclusions.push_box(
            id,
            s.float,
            (inline_start, inline_start + outer_inline.max(0.)),
            (opp.top, opp.top + outer_block),
        );
        (opp.top + ms, border_width)
    }

    /// 竖排流内块的清除位置（BFC 逻辑坐标）：被清除一侧浮动外边距盒块结束边的最大值。
    pub(super) fn vertical_clearance(&self, id: NodeId) -> Option<f64> {
        self.vertical_exclusions
            .clearance_offset(self.style(id).clear)
    }

    /// CSS 2.1 §9.5：竖排中建立独立格式化上下文的流内块，边框盒不能与本 BFC 中浮动的外边距盒
    /// 重叠。与横排 `place_beside_floats` 相同，自 `top`（边框盒块起始的假设位置，BFC 逻辑坐标）
    /// 起逐个机会试排，直到边框盒在整个块向范围内都不碰到浮动。
    ///
    /// `cb` 是包含块内容区的（顶边, 行内尺寸）。百分比仍相对包含块，自动尺寸、对齐与自动外边距
    /// 只用机会内的空间；正的相邻外边距可以与浮动区域重叠。采用的那次试排直接作为最终结果，
    /// 嵌套的格式化上下文不会逐层重复排版。
    ///
    /// 返回排版结果、对齐所用的行内区间（起点, 尺寸）与被浮动推后的边框盒块起始。
    pub(super) fn layout_beside_vertical_floats(
        &mut self,
        child: NodeId,
        cb: (f64, f64),
        top: f64,
        rtl: bool,
        writing_mode: WritingMode,
    ) -> (VerticalBlockResult, (f64, f64), Option<f64>) {
        let (content_y, inline_size) = cb;
        let style = self.vertical_child_style(child, inline_size);
        let vp =
            style.padding[0] + style.padding[2] + style.border_width[0] + style.border_width[2];
        let fixed = self.resolve_length_raw(style.height, Some(inline_size));
        let required = Self::to_content_size(fixed.unwrap_or(0.), vp, style.box_sizing);
        let required = self.clamp_content_height(required, &style, Some(inline_size), vp) + vp;
        let mut min_size = required.max(1. / 64.);
        let limit = content_y + inline_size;
        let (before, after) = (style.margin[0].max(0.), style.margin[2].max(0.));
        let annotation = (self.vertical_annotation_space, self.vertical_annotation_end);
        let outer_retries = self.vertical_retries;
        let (mut rounds, block_size) = if outer_retries < MAX_VERTICAL_RETRIES {
            (2 * self.vertical_exclusions.len() + 1, 0.)
        } else {
            min_size = min_size.max(inline_size);
            (0, f64::INFINITY)
        };
        let mut opp = self
            .vertical_exclusions
            .find_opportunity(top, content_y, limit, min_size, block_size);
        loop {
            let inset = (opp.left - content_y - before).max(0.);
            let inset_end = (limit - opp.right - after).max(0.);
            let band = (content_y + inset, (inline_size - inset - inset_end).max(0.));
            let checkpoint = self.flow_checkpoint();
            let space = VerticalInlineSpace {
                available: band.1,
                ..VerticalInlineSpace::definite(inline_size)
            };
            let res = self.with_resolved_box(child, &style, |ctx| {
                ctx.layout_vertical_block(child, 0., band.0, space, false, false, writing_mode)
            });
            let pushed = (opp.top > top + EPS).then_some(opp.top);
            let size = self.box_rects.get(&child).map_or(0., |r| r.height);
            let start =
                band.0 + Self::flow_inline_offset(&style, [0, 2], band.1, inline_size, size, rtl);
            let extent = res.border_width;
            let (l, r) = self
                .vertical_exclusions
                .band(opp.top, opp.top + extent, content_y, limit);
            // 边框盒按 1/64 px 取整，允许同样大小的误差。
            let slack = 1. / 64.;
            if l <= start + slack && start + size <= r + slack || rounds == 0 {
                self.vertical_retries = outer_retries;
                return (res, band, pushed);
            }
            rounds -= 1;
            min_size = min_size.max(size.min(inline_size));
            let next = self
                .vertical_exclusions
                .find_opportunity(opp.top, content_y, limit, min_size, extent);
            if next == opp {
                // 已没有浮动可以让开：就地放下（溢出）。
                self.vertical_retries = outer_retries;
                return (res, band, pushed);
            }
            self.vertical_retries = outer_retries + 1;
            self.restore_flow(checkpoint);
            (self.vertical_annotation_space, self.vertical_annotation_end) = annotation;
            opp = next;
        }
    }

    /// 竖排流内子盒的样式，四边百分比已按包含块的行内尺寸解析（CSS Writing Modes 4 §7.2）。
    pub(super) fn vertical_child_style(&self, child: NodeId, inline_size: f64) -> ComputedStyle {
        let mut style = self.style(child).clone();
        style.resolve_box_percentages(inline_size);
        style.padding_pct = Default::default();
        style.margin_pct = Default::default();
        style
    }

    /// 竖排块排版前可知的块起始外边距：没有边框、内边距隔断时，与首个流内块级子盒的外边距折叠
    /// （CSS 2.1 §8.3.1）。浮动与独立格式化上下文须在最终的块向位置求交，不能等子盒排完再平移。
    pub(super) fn vertical_start_margin(
        &self,
        id: NodeId,
        inline_size: f64,
        writing_mode: WritingMode,
    ) -> f64 {
        let side = if writing_mode == WritingMode::VerticalLr {
            3
        } else {
            1
        };
        let mut chain = vec![self.style(id).resolved_margin(side, inline_size)];
        let mut current = id;
        loop {
            let style = self.style(current);
            if self.independent_fc_in(current, writing_mode)
                || style.border_width[side] > 0.
                || style.resolved_padding(side, inline_size) > 0.
            {
                break;
            }
            let Some(child) = self.first_vertical_block_child(current) else {
                break;
            };
            // 有清除间隙的子盒不与父盒折叠。
            if self.vertical_clearance(child).is_some() {
                break;
            }
            chain.push(self.style(child).resolved_margin(side, inline_size));
            current = child;
        }
        // 与排版相同，自内向外逐层折叠。
        chain
            .into_iter()
            .rev()
            .reduce(|inner, own| super::collapse_margins(own, inner))
            .unwrap_or(0.)
    }

    /// 首个流内内容是块级盒时返回它；先遇到行内内容时返回 `None`。
    fn first_vertical_block_child(&self, id: NodeId) -> Option<NodeId> {
        let mut stack: Vec<NodeId> = self.dom.node(id).children.iter().rev().copied().collect();
        while let Some(child) = stack.pop() {
            match &self.dom.node(child).kind {
                NodeKind::Text(text) if !text.trim().is_empty() => return None,
                NodeKind::Element { .. } => {
                    let style = self.style(child);
                    match style.display {
                        Display::None => {}
                        Display::Contents => {
                            stack.extend(self.dom.node(child).children.iter().rev().copied());
                        }
                        _ if style.position.out_of_flow() || self.is_float_box(child) => {}
                        Display::Block | Display::ListItem | Display::Flex => return Some(child),
                        _ => return None,
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// 竖排行内内容在浮动旁断列：与横排 `break_lines_around_floats` 相同的不动点迭代，
    /// 只是块向沿列推进（列宽为列的块向尺寸），可用区间是列的可用高度。
    ///
    /// `column_width(lines)` 给出各列的（列前注解间隙, 列宽），与调用方最终定位列时的
    /// 计算一致。返回断列结果、逐列区间与本段放下的浮动。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn break_columns_around_floats(
        &mut self,
        container: NodeId,
        items: &mut Vec<InlineItem>,
        text: &str,
        style: &ComputedStyle,
        content_y: f64,
        max_height: f64,
        default_width: f64,
        writing_mode: WritingMode,
        anchors: &[(NodeId, usize)],
        first_line: Option<&super::inline_lines::FirstLine>,
        column_width: ColumnWidthsFn<'_, Self>,
    ) -> (Vec<LineInfo>, Vec<LineSlot>, PlacedVerticalFloats) {
        let base = self.vertical_flow_base;
        let start = self.flow_checkpoint();
        let space_len = self.vertical_exclusions.len();
        let leading = anchors.iter().take_while(|a| a.1 == 0).count();
        let mut placed: PlacedVerticalFloats = Vec::new();
        let place = |this: &mut Self, f: NodeId, b: f64, placed: &mut PlacedVerticalFloats| {
            let (border_start, size) =
                this.place_vertical_float(f, b, content_y, max_height, writing_mode);
            placed.push((f, border_start - base, size));
        };
        for &(f, _) in &anchors[..leading] {
            place(self, f, base, &mut placed);
        }
        // 外推的假设列宽（与横排的支柱行高同理），至少一个 LayoutUnit 以保证前进。
        let column = default_width.max(1. / 64.);
        let mut rounds = SlotRounds::default();
        let capacity = line_capacity(items);
        let mut slots = self.vertical_exclusions.extrapolate_slots(
            Vec::new(),
            base,
            column,
            content_y..content_y + max_height,
            capacity,
            &rounds,
        );
        let original = items.clone();
        loop {
            self.line_slots = Some(slots.clone());
            let lines = self.with_first_line(first_line, |ctx| {
                ctx.wrap_inline_lines(
                    container,
                    items,
                    text,
                    max_height,
                    true,
                    &mut [],
                    Some(max_height),
                )
            });
            self.line_slots = None;
            let anchors = super::floats::remap_float_anchors(anchors, &original, items);
            let widths = column_width(self, &lines, items);
            let first_ends = self.first_segment_ends(container, items, text, style, true);
            if anchors.len() > leading {
                // 撤销上一轮放下的段内浮动，按本轮的列重新放置。
                self.restore_flow(start);
                self.vertical_exclusions.truncate(space_len);
                placed.clear();
                for &(f, _) in &anchors[..leading] {
                    place(self, f, base, &mut placed);
                }
            }
            let mut next = Vec::with_capacity(lines.len());
            let mut b = base;
            let mut a = leading;
            for (i, line) in lines.iter().enumerate() {
                let (gap, width) = widths.get(i).copied().unwrap_or((0., default_width));
                b += gap;
                let indent = line_indent(style, max_height, i == 0);
                let first_end = first_segment_end(&first_ends, line);
                let prefix = |ctx: &mut Self, end| {
                    ctx.with_line_style(first_line.filter(|_| i == 0), |ctx| {
                        ctx.column_content_height(items, line.range.start, end) + indent
                    })
                };
                let used = prefix(self, first_end);
                let skip = rounds.clearance(i, b, &self.vertical_exclusions);
                let mut slot = self.vertical_exclusions.line_slot(
                    b + skip,
                    width,
                    content_y,
                    content_y + max_height,
                    Some(used),
                );
                slot.skip += skip;
                let col_b = b + slot.skip;
                let is_last = i + 1 == lines.len();
                let mut deferred = Vec::new();
                while a < anchors.len() && anchor_on_line(anchors[a].1, line, items, is_last) {
                    let (f, k) = anchors[a];
                    a += 1;
                    let k = k.clamp(line.range.start, line.range.end);
                    let before = prefix(self, k);
                    let (_, outer) = self.vertical_float_sizes(f, max_height);
                    let clear = self.style(f).clear;
                    let fits = !rounds.clears(i)
                        && deferred.is_empty()
                        && before + outer <= slot.width + 1. / 64.
                        && self
                            .vertical_exclusions
                            .last_float_top()
                            .is_none_or(|t| t <= col_b + EPS)
                        && self
                            .vertical_exclusions
                            .clearance_offset(clear)
                            .is_none_or(|c| c <= col_b + EPS);
                    if fits {
                        place(self, f, col_b, &mut placed);
                        let narrowed = self.vertical_exclusions.line_slot(
                            col_b,
                            width,
                            content_y,
                            content_y + max_height,
                            None,
                        );
                        slot = LineSlot {
                            skip: slot.skip,
                            ..narrowed
                        };
                    } else {
                        deferred.push(f);
                    }
                }
                next.push(rounds.constrain(i, slot, used));
                b = col_b + width;
                for f in deferred {
                    place(self, f, b, &mut placed);
                }
            }
            for &(f, _) in &anchors[a.min(anchors.len())..] {
                place(self, f, b, &mut placed);
            }
            let next = self.vertical_exclusions.extrapolate_slots(
                next,
                b,
                column,
                content_y..content_y + max_height,
                capacity,
                &rounds,
            );
            if !rounds.advance(&mut slots, next, max_height) {
                return (lines, slots, placed);
            }
            items.clone_from(&original);
        }
    }

    /// 行内项 [start, end) 去掉列尾可折叠空格后的竖排行内尺寸。
    fn column_content_height(&self, items: &[InlineItem], start: usize, end: usize) -> f64 {
        if end <= start {
            return 0.;
        }
        let trim_end = trim_trailing_spaces(items, start, end);
        let merged = rejoin_cluster_fragments(&items[start..trim_end]);
        let para = super::ParagraphContext::around(items, start, trim_end);
        self.measure_line_inline_size(merged.as_ref(), true, para)
    }
}
