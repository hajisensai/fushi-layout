//! CSS Multi-column Layout 1 §6。跨栏盒切断前后两条多栏行，直接以多栏容器为包含块。
//! 在计算样式之后构造排版树，沿用分栏和分页的同一套测量与回溯，不修改源 DOM。
use super::{
    column_layout::Flow, union_rect, BoxSizing, LayoutContext, LengthOrAuto, MaxSize, MinSize, Rect,
};
use crate::dom::{DomNode, DomTree, NodeId, NodeKind};
use crate::scroll_context::ViewportBoxes;
use crate::style::{
    BoxDecorationBreak, BreakBetween, ComputedStyle, Display, FloatSide, TableRole,
};
use std::collections::{BTreeMap, BTreeSet};

type Styles = BTreeMap<NodeId, ComputedStyle>;

/// 只在存在有效跨栏盒时复制排版树。每个跨栏盒只由最近的多栏上下文处理。
#[derive(Default)]
struct Plan {
    spans: BTreeSet<NodeId>,
    split: BTreeSet<NodeId>,
}

fn in_flow(style: &ComputedStyle) -> bool {
    style.float == FloatSide::None && !style.position.out_of_flow()
}

fn may_split(dom: &DomTree, id: NodeId, style: &ComputedStyle, viewport: ViewportBoxes) -> bool {
    if style.display == Display::Contents {
        return true;
    }
    let tag = dom.tag_name(id);
    in_flow(style)
        && matches!(style.display, Display::Block | Display::ListItem)
        && !style.flow_root
        && !style.grid.active
        && !style.column_span_all
        && !style.contains_fixed()
        && !viewport.local_scroll(id, style)
        && style.control.is_none()
        && style.table.role == TableRole::Other
        && !matches!(tag, Some("fieldset" | "button"))
        && !crate::images::is_replaced(tag)
}

fn plans(dom: &DomTree, styles: &Styles, viewport: ViewportBoxes) -> BTreeMap<NodeId, Plan> {
    let mut result = BTreeMap::<NodeId, Plan>::new();
    for (&id, style) in styles {
        if !style.span_context() {
            continue;
        }
        let mut split = Vec::new();
        let mut parent = dom.node(id).parent;
        while let Some(p) = parent {
            let Some(s) = styles.get(&p) else { break };
            if s.columns.active() && s.display != Display::Contents {
                if !s.grid.active
                    && matches!(
                        s.display,
                        Display::Block | Display::ListItem | Display::InlineBlock
                    )
                {
                    let plan = result.entry(p).or_default();
                    plan.spans.insert(id);
                    plan.split.extend(split);
                }
                break;
            }
            if !may_split(dom, p, s, viewport) {
                break;
            }
            parent = dom.node(p).parent;
            if s.display != Display::Contents
                && parent
                    .and_then(|a| styles.get(&a))
                    .is_some_and(|a| s.writing_mode != a.writing_mode)
            {
                break;
            }
            split.push(p);
        }
    }
    result
}

struct Builder<'a> {
    dom: &'a mut DomTree,
    styles: &'a mut Styles,
    plan: &'a Plan,
    root: NodeId,
    flow: Flow,
}

/// 跨栏盒的前后分隔了祖先的块片段。真实首末边只属于相应片段。
fn fragment_style(s: &mut ComputedStyle, flow: Flow, first: bool, last: bool) {
    if !first {
        s.columns.before = BreakBetween::Auto;
        if s.display == Display::ListItem {
            s.display = Display::Block;
        }
    }
    if !last {
        s.columns.after = BreakBetween::Auto;
    }
    for (side, keep) in [(flow.start_side(), first), (flow.end_side(), last)] {
        if keep {
            continue;
        }
        s.margin[side] = 0.;
        s.margin_pct[side] = None;
        s.margin_auto[side] = false;
        if s.columns.decoration == BoxDecorationBreak::Slice {
            s.padding[side] = 0.;
            s.padding_pct[side] = None;
            s.border_width[side] = 0.;
            s.border_radius[side] = [const { crate::style::LengthPercentage::ZERO }; 2];
            s.border_radius[(side + 1) % 4] = [const { crate::style::LengthPercentage::ZERO }; 2];
        }
    }
}

impl Builder<'_> {
    fn attach(&mut self, parent: NodeId, children: Vec<NodeId>) {
        for &child in &children {
            self.dom.nodes[child].parent = Some(parent);
        }
        self.dom.nodes[parent].children = children;
    }

    fn append(&mut self, tag: &str, style: ComputedStyle, lang: Option<&str>) -> NodeId {
        let id = self.dom.nodes.len();
        let mut attrs = BTreeMap::new();
        if let Some(value) = lang {
            attrs.insert("lang".to_owned(), value.to_owned());
        }
        self.dom.nodes.push(DomNode {
            id,
            parent: None,
            children: Vec::new(),
            kind: NodeKind::Element {
                tag: tag.to_owned(),
                attrs,
            },
        });
        self.styles.insert(id, style);
        id
    }

    fn needs_line(&self, members: &[NodeId]) -> bool {
        members.iter().any(|&id| match &self.dom.node(id).kind {
            NodeKind::Element { .. }
                if self
                    .styles
                    .get(&id)
                    .is_some_and(|s| s.display == Display::Contents) =>
            {
                self.needs_line(&self.dom.node(id).children)
            }
            NodeKind::Element { .. } => self
                .styles
                .get(&id)
                .is_some_and(|s| s.display != Display::None && !s.position.out_of_flow()),
            NodeKind::Text(t) => super::page_anon::significant(
                t,
                self.styles[&self.dom.node(id).parent.unwrap_or(self.root)].white_space,
            ),
            _ => false,
        })
    }

    fn row(&mut self, out: &mut Vec<NodeId>, children: Vec<NodeId>, last: bool) {
        // 空栏组不能在相邻跨栏盒之间制造外边距屏障。脱流内容仍保留原来的绘制次序。
        if !self.needs_line(&children) {
            out.extend(children);
            return;
        }
        let root = &self.styles[&self.root];
        let mut style = root.anonymous_flow_block();
        style.columns = root.columns.line(last);
        let id = self.append("::column-line", style, None);
        self.attach(id, children);
        out.push(id);
    }

    /// 每一层只拆穿过跨栏盒的祖先。后续片段仍保留原有继承值、语言和子节点次序。
    fn parts(&mut self, parent: NodeId) -> Vec<NodeId> {
        let mut sequence = Vec::new();
        for child in std::mem::take(&mut self.dom.nodes[parent].children) {
            if self.plan.split.contains(&child) {
                sequence.extend(self.parts(child));
            } else {
                sequence.push(child);
            }
        }
        let source = self.styles[&parent].clone();
        let lang = self.dom.effective_lang(parent);
        let mut out = Vec::new();
        let mut groups = sequence
            .split_inclusive(|c| self.plan.spans.contains(c))
            .peekable();
        let mut first = true;
        while let Some(chunk) = groups.next() {
            let span = chunk
                .last()
                .copied()
                .filter(|id| self.plan.spans.contains(id));
            let members = &chunk[..chunk.len() - usize::from(span.is_some())];
            let last = span.is_none();
            if parent == self.root {
                self.row(&mut out, members.to_vec(), last);
            } else if first || !members.is_empty() || last {
                self.fragment(
                    &mut out,
                    parent,
                    &source,
                    lang.as_deref(),
                    members,
                    first,
                    last,
                );
            }
            if let Some(id) = span {
                out.push(id);
            }
            if parent != self.root && span.is_some() && groups.peek().is_none() {
                self.fragment(&mut out, parent, &source, lang.as_deref(), &[], false, true);
            }
            first = false;
        }
        if parent != self.root {
            // 若末尾恰为跨栏盒，上面同样会补一个空末片。以实际生成的片段串联，
            // 连续跨栏盒、嵌套祖先都不需要在布局时重新扫描兄弟。
            let mut parts = out
                .iter()
                .copied()
                .filter(|id| !self.plan.spans.contains(id));
            if let Some(&last) = out.last() {
                let mut previous = None;
                for id in &mut parts {
                    self.styles
                        .get_mut(&id)
                        .unwrap()
                        .columns
                        .set_part(parent, previous, last);
                    previous = Some(id);
                }
            }
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn fragment(
        &mut self,
        out: &mut Vec<NodeId>,
        parent: NodeId,
        source: &ComputedStyle,
        lang: Option<&str>,
        members: &[NodeId],
        first: bool,
        last: bool,
    ) {
        let mut style = source.clone();
        fragment_style(&mut style, self.flow, first, last);
        let id = if first {
            self.styles.insert(parent, style);
            parent
        } else {
            self.append("::column-part", style, lang)
        };
        self.attach(id, members.to_vec());
        out.push(id);
    }

    fn build(&mut self) {
        for &id in &self.plan.spans {
            // 跨栏后父链跳过中间祖先，文字的实际语言仍来自原文档。
            let from = self.dom.effective_lang(id);
            if from != self.dom.effective_lang(self.root) {
                if let NodeKind::Element { attrs, .. } = &mut self.dom.nodes[id].kind {
                    attrs
                        .entry("lang".into())
                        .or_insert(from.unwrap_or_default());
                }
            }
        }
        let parts = self.parts(self.root);
        self.attach(self.root, parts);
        let outer = self.styles.get_mut(&self.root).unwrap();
        outer.columns.take_lines();
        outer.flow_root = true;
    }
}

pub(super) fn expand(
    dom: &DomTree,
    styles: &Styles,
    viewport: ViewportBoxes,
) -> Option<(DomTree, Styles)> {
    let plans = plans(dom, styles, viewport);
    if plans.is_empty() {
        return None;
    }
    let (mut dom, mut styles) = (dom.clone(), styles.clone());
    for (root, plan) in plans {
        let flow = Flow::of(styles[&root].writing_mode);
        Builder {
            dom: &mut dom,
            styles: &mut styles,
            plan: &plan,
            root,
            flow,
        }
        .build();
    }
    Some((dom, styles))
}

/// CSS Fragmentation 3 §5.3：指定尺寸和上下限约束整个盒。各片共用同一内容区目标，
/// 不把跨栏元素、重复边框和内边距计入已消耗的正文尺寸。
#[derive(Clone, Copy)]
pub(super) struct PartSize {
    pub fixed: Option<f64>,
    min: f64,
    max: f64,
    pub consumed: f64,
    pub natural: f64,
    pub measured: Option<f64>,
}

impl PartSize {
    /// 自动前片只取实际所需。遇到完整的末片后才补齐最小值和指定值。
    pub(super) fn content(self, prior: f64, extra: f64, last: bool) -> f64 {
        let cap = (self.fixed.unwrap_or(self.max) - prior).max(0.);
        let floor = if last {
            (self.fixed.unwrap_or(self.min) - prior).max(0.)
        } else {
            0.
        };
        (self.natural + extra).clamp(floor, cap)
    }
}

impl LayoutContext<'_> {
    /// 只修改本轮流式排版的局部样式。重排同一片时从前一片的进度重算，不能重复累计占用。
    pub(super) fn size_column_part(&mut self, id: NodeId, style: &mut ComputedStyle, inline: f64) {
        let Some(&part) = style.columns.part.as_deref() else {
            return;
        };
        let flow = Flow::of(style.writing_mode);
        let (start, end) = (flow.start_side(), flow.end_side());
        let vertical = flow != Flow::Down;
        let (size, minimum, maximum) = if vertical {
            (&mut style.width, &mut style.min_width, &mut style.max_width)
        } else {
            (
                &mut style.height,
                &mut style.min_height,
                &mut style.max_height,
            )
        };
        if (*size, *minimum, *maximum) == (LengthOrAuto::Auto, MinSize::Auto, MaxSize::None) {
            return;
        }

        let budget = if let Some(previous) = part.previous {
            let Some(mut prior) = self.tracks.part_sizes.get(&previous).copied() else {
                return;
            };
            prior.consumed = prior.measured.take().unwrap_or_else(|| {
                let edges = self.column_insets(previous);
                let extent = flow.size(self.box_rects[&previous]);
                prior.consumed + (extent - edges[start] - edges[end]).max(0.)
            });
            prior
        } else {
            let tail = self.style(part.last);
            let edges = style.padding[start]
                + style.border_width[start]
                + tail.resolved_padding(end, inline)
                + tail.border_width[end];
            // 匿名栏组只划分排版空间。百分比的原始包含块仍是多栏容器。
            let basis = self
                .dom
                .node(id)
                .parent
                .filter(|&p| self.style(p).columns.is_line())
                .unwrap_or(id);
            let base = if vertical {
                self.containing_block_definite_width(basis)
            } else {
                self.containing_block_definite_height(basis)
            };
            let sizing = style.box_sizing;
            let min = self
                .resolve_min_size_content(*minimum, base, edges, sizing, None)
                .unwrap_or(0.);
            let max = self
                .resolve_max_size_content(*maximum, base, edges, sizing, None)
                .unwrap_or(f64::INFINITY)
                .max(min);
            let fixed = self
                .resolve_length_raw(*size, base)
                .map(|v| Self::to_content_size(v, edges, sizing).clamp(min, max));
            PartSize {
                fixed,
                min,
                max,
                consumed: 0.,
                natural: 0.,
                measured: None,
            }
        };
        self.tracks.part_sizes.insert(id, budget);
        let own_edges = if style.box_sizing == BoxSizing::BorderBox {
            style.padding[start]
                + style.padding[end]
                + style.border_width[start]
                + style.border_width[end]
        } else {
            0.
        };
        let remaining = |v: f64| (v - budget.consumed).max(0.) + own_edges;
        // 前片按实际内容占用，末片才补足指定尺寸和最小尺寸。每片都受剩余上限约束。
        let last = id == part.last;
        *size = if let Some(v) = budget.fixed.filter(|_| last) {
            LengthOrAuto::Px(remaining(v))
        } else {
            LengthOrAuto::Auto
        };
        *minimum = if last && budget.min > budget.consumed {
            MinSize::Px(remaining(budget.min))
        } else {
            MinSize::Auto
        };
        let cap = budget.fixed.unwrap_or(budget.max);
        *maximum = if cap.is_finite() {
            MaxSize::Px(remaining(cap))
        } else {
            MaxSize::None
        };
    }

    /// 末栏组本身没有指定尺寸，父容器在前一条多栏行和跨栏盒完成布局后
    /// 给它分配的剩余空间同样是确定尺寸。分页和连续排版必须按同一尺寸分栏。
    pub(super) fn sized_column_line(&self, id: NodeId) -> bool {
        let s = self.style(id);
        s.columns.last_line()
            && if s.writing_mode.is_vertical() {
                self.width_override.contains_key(&id)
            } else {
                self.height_override.contains_key(&id)
            }
    }

    /// 脚本的布局坐标在变换之前求并集。绘制仍使用每个片段独立的边框与裁剪。
    pub(super) fn column_layout_rects(&mut self, source_len: usize) -> BTreeMap<NodeId, Rect> {
        let mut parts = BTreeMap::new();
        for (&id, s) in self.styles.range(source_len..) {
            let source = s
                .columns
                .part
                .as_ref()
                .map(|part| part.source)
                .filter(|&owner| owner != id);
            if s.columns.is_line() || source.is_some() {
                self.tracks.column_parts.push((id, source));
            }
            if let (Some(owner), Some(&rect)) = (source, self.box_rects.get(&id)) {
                let original = self.box_rects.get(&owner).copied().unwrap_or(rect);
                let entry = parts.entry(owner).or_insert(original);
                *entry = union_rect(*entry, rect);
            }
        }
        parts
    }

    /// 完成绘制后把各栏组中的同源片段按序交给 L1、CSSOM 与命中查找。
    /// 匿名栏组本身不应遮挡已经接回源元素的后续片段。
    pub(super) fn join_column_parts(&mut self) {
        for (id, source) in self.tracks.column_parts.drain(..) {
            let Some(owner) = source else {
                self.box_rects.remove(&id);
                self.tracks.fragments.remove(&id);
                continue;
            };
            let Some(rect) = self.box_rects.remove(&id) else {
                continue;
            };
            let parts = self
                .tracks
                .fragments
                .remove(&id)
                .unwrap_or_else(|| vec![rect]);
            let Some(first) = self.box_rects.get_mut(&owner) else {
                continue;
            };
            self.tracks
                .fragments
                .entry(owner)
                .or_insert_with(|| vec![*first])
                .extend(parts);
            *first = union_rect(*first, rect);
        }
    }
}
