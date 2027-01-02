//! CSS Fragmentation 3 §2.2：多栏在外层分页时，每个外层碎片有自己的一排栏。
//! 排版坐标仍以单栏长条为准。分片只负责选择断点、传递续排记号和安放几何。
//! 因而段落不会因换栏被重新断行，换到另一行宽的页仍由 page_reflow 续排。
use super::{
    ceil_layout_unit, union_rect, BoxDecorationBreak, BreakAt, BreakBetween, Columns,
    ComputedStyle, Display, Flow, FragmentationKind, Gaps, LayoutContext, NodeId, Offset,
    PageChain, Pass, Probe, Rect, ResumeAt, Root, Stride, WritingMode, EPSILON,
};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

#[path = "column_trials.rs"]
mod column_trials;
#[cfg(test)]
pub(super) use column_trials::record_pass;
pub(super) use column_trials::Trials;
use column_trials::{Observations, Room};

#[derive(Clone, Copy)]
struct Location {
    outer: usize,
    rank: usize,
}

/// 只记录强制换页跳过的空栏。实际栏号保持稠密，超大的 column-count 不产生空数组。
pub(super) struct Rows<'p> {
    parent: Columns<'p>,
    first: Offset,
    observations: Observations,
    source: f64,
    head: f64,
    foot: f64,
    count: usize,
    bounds: Bounds,
    consumed: RefCell<Vec<f64>>,
    /// 不限高的外栏里各排实际用到的高度，只在一排定下之后改写。
    used: RefCell<BTreeMap<usize, f64>>,
    /// 各排里不可分内容的最大高度，由不限高的试排得出。
    solid: RefCell<BTreeMap<usize, f64>>,
    base: Ancestors,
    terminal: std::cell::Cell<Option<usize>>,
    seed: usize,
    breaks: RefCell<BTreeMap<usize, usize>>,
    limits: RefCell<BTreeMap<usize, f64>>,
}

/// 外层给出的空间耗尽时另起一排。作者给出的高度上限耗尽时则在本排沿行内轴溢出。
/// 可用空间来自页面区域或父栏，两者不能用连续布局的平衡栏高代替。
#[derive(Clone, Copy)]
struct Bounds {
    max: Option<f64>,
    min: Option<f64>,
    definite: bool,
}

/// 本层开始求解时各外层栏组的状态，由近及远。内层每次重排都从这里重新推进外层。
struct Ancestors(Vec<Ancestor>);

struct Ancestor {
    breaks: BTreeMap<usize, usize>,
    terminal: Option<usize>,
    state: usize,
}

impl Ancestors {
    fn capture(parent: Columns<'_>) -> Self {
        let mut list = Vec::new();
        let mut cursor = parent.rows;
        while let Some(rows) = cursor {
            list.push(Ancestor {
                breaks: rows.breaks.borrow().clone(),
                terminal: rows.terminal.get(),
                state: rows.observations.state(),
            });
            cursor = rows.parent.rows;
        }
        Self(list)
    }

    fn restore(&self, parent: Columns<'_>) {
        let mut cursor = parent.rows;
        for saved in &self.0 {
            let Some(rows) = cursor else { return };
            rows.breaks.borrow_mut().clone_from(&saved.breaks);
            rows.consumed.borrow_mut().clear();
            rows.terminal.set(saved.terminal);
            rows.observations.enter(saved.state);
            cursor = rows.parent.rows;
        }
    }
}

impl<'p> Columns<'p> {
    pub(super) fn applicable(self, at: BreakBetween) -> BreakBetween {
        at.applicable(self.kind, self.chain().is_some())
    }

    /// CSS Fragmentation 3 §2.1。浮动内的强制分页不能截断主流页链或改写已占用的栏。
    /// 以真实页侧寻找下一张正文页，再逐层映射回该页的第一栏。
    pub(super) fn parallel_target(self, current: usize, at: BreakBetween, last: usize) -> usize {
        if let Some(rows) = self.rows {
            let outer = rows.position(current).outer;
            let end = rows.position(last).outer;
            let target = rows.parent.parallel_target(outer, at, end);
            // 此次求解依赖外层已经选定的断点，不能仅按可用高度重放。
            rows.observations.seal();
            if target > end {
                // 末排以后的空栏不分配序号。即使 column-count 很大，也只为新排各留一栏。
                let mut breaks = rows.breaks.borrow_mut();
                for n in 1..=target - end {
                    breaks.insert(last + n, end + n);
                }
                return last + (target - end);
            }
            let (mut lo, mut hi) = (current + 1, last);
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                if rows.position(mid).outer < target {
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            }
            return lo;
        }
        let mut next = current + 1;
        if let Some(chain) = self.pages {
            if let Some(left) = at.required_left(chain.rtl) {
                while super::is_left_page(chain.real(next), chain.first_left) != left {
                    next += 1;
                }
            }
        }
        next
    }

    /// 同一个栏目断点是否也是页尾。返回真实页号以便区分对页的两侧。
    pub(super) fn page_edge(self, index: usize) -> Option<usize> {
        if let Some(chain) = self.pages {
            return Some(chain.real(index));
        }
        let rows = self.rows?;
        let here = rows.position(index);
        if here.outer == rows.position(index + 1).outer {
            return None;
        }
        rows.edge(here.outer)
    }

    pub(super) fn avoid_break(self, at: BreakBetween, index: usize) -> bool {
        at.avoids(self.kind)
            || (at.avoids(FragmentationKind::Page) && self.page_edge(index).is_some())
    }

    pub(super) fn avoid_inside(self, style: &ComputedStyle, index: usize) -> bool {
        let rule = style.columns.inside;
        rule.avoids(self.kind)
            || (rule.avoids(FragmentationKind::Page) && self.page_edge(index).is_some())
    }

    /// 栏高尚未确定：外层正在用不限高的试排量内容，只有强制断点会换栏。
    pub(super) fn open(self, index: usize) -> bool {
        match self.rows {
            Some(rows) => {
                let outer = rows.position(index).outer;
                !rows.limits.borrow().contains_key(&outer) && rows.parent.open(outer)
            }
            None => self.pages.is_none() && self.height.is_infinite(),
        }
    }

    /// 第 `index` 栏缺 `gap` 时外栏值得加高多少。各排共用作者给出的高度上限，加高外栏会让前面
    /// 各排多占额度，超出这一排能分到的最大空间没有意义。额度已经用尽时没有缺口可报。
    pub(super) fn stretch(self, index: usize, gap: f64) -> Option<f64> {
        match self.rows {
            Some(rows) => rows.stretch(index, gap),
            None => Some(gap),
        }
    }

    /// 栏 `index` 所在的一排，以外栏序号表示。
    pub(super) fn row_of(self, index: usize) -> usize {
        self.rows.map_or(index, |rows| rows.position(index).outer)
    }

    fn chain(self) -> Option<&'p PageChain<'p>> {
        self.pages.or_else(|| self.rows?.parent.chain())
    }
}

impl Rows<'_> {
    /// 作者给出的块向尺寸未用完时，留白也要续到后面的外栏或页，不能把后继兄弟提前到
    /// 最后一个有字的栏底。自动高度只补到最小高度。
    fn extend_sized(&self, bands: &mut Vec<Row>) {
        let target = if self.bounds.definite {
            self.bounds.max
        } else {
            self.bounds.min
        };
        let Some(target) = target else {
            return;
        };
        while let Some(last) = bands.last_mut() {
            if self.parent.in_preamble(last.outer) {
                break;
            }
            let room = self.space(last.outer);
            // 留白放得下时只与剩余量有关，否则续到后面多少取决于这一栏的高度。
            let rest = target - self.used_before(last.outer);
            let end = self.start(last.outer) + rest + self.foot;
            if self.bounds.definite || self.parent.over(last.outer, end) > 0. {
                self.parent.end_at(last.outer);
            }
            if self.bounds.definite {
                last.used = room;
                last.reach = room;
                if self.terminal.get().is_some() {
                    break;
                }
            } else {
                last.used = last.used.max(room.min(rest));
                last.reach = last.reach.max(room.min(rest));
                if last.used + EPSILON >= rest {
                    break;
                }
            }
            if self.parent.open(last.outer) {
                // 不限高的外栏按实际用量扣减，续出的留白同样消耗总量。
                self.settle_used(last.outer, last.used);
            }
            let outer = last.outer + 1;
            bands.push(Row {
                outer,
                rules: Vec::new(),
                used: 0.,
                sum: 0.,
                reach: 0.,
                filled: false,
                solid: 0.,
                columns: 0,
                at: None,
            });
        }
    }

    /// 定下不限高外栏里一排的高度。返回后面各排的额度是否随之改变。
    fn settle_used(&self, outer: usize, used: f64) -> bool {
        let changed = self.used.borrow_mut().insert(outer, used) != Some(used);
        if changed {
            self.consumed.borrow_mut().clear();
        }
        changed
    }

    /// 高度有上限时，加高外栏会让前面各排多占额度，第 n 排能分到的空间先增后减。
    /// 返回它的最大值，内容超出这个值也不应要求外栏继续加高。
    fn widest_space(&self, outer: usize) -> f64 {
        let Some(limit) = self.bounds.max else {
            return f64::INFINITY;
        };
        let n = (outer - self.first.column) as f64;
        let edges = self.head + self.foot;
        let lead = self.source + self.first.dy - self.parent.top + self.foot;
        if n == 0. {
            limit
        } else {
            (limit + lead + n * edges) / (n + 1.) - edges
        }
    }

    pub(super) fn reset(&self) {
        if let Some(chain) = self.parent.chain() {
            chain.truncate(self.seed);
        }
        self.base.restore(self.parent);
        self.observations.enter(0);
        self.consumed.borrow_mut().clear();
        self.terminal.set(None);
        let mut breaks = self.breaks.borrow_mut();
        breaks.clear();
        // 重排时第 0 段只用于定位起始断点，第一次断开即进入参照页。
        if self.parent.in_preamble(self.first.column) {
            breaks.insert(1, self.first.column + 1);
        }
    }

    fn position(&self, index: usize) -> Location {
        let (begin, outer) = self
            .breaks
            .borrow()
            .range(..=index)
            .next_back()
            .map_or((0, self.first.column), |(&i, &p)| (i, p));
        let offset = index - begin;
        let target = outer + offset / self.count;
        let band = self
            .terminal
            .get()
            .map_or(target, |last| target.min(last.max(outer)));
        Location {
            outer: band,
            rank: offset - (band - outer) * self.count,
        }
    }

    pub(super) fn force_page(&self, current: usize, at: BreakBetween) {
        let outer = self.position(current).outer;
        self.force_parent(outer, at);
        self.breaks.borrow_mut().insert(current + 1, outer + 1);
    }

    fn force_parent(&self, outer: usize, at: BreakBetween) {
        self.parent.force_page(outer, at);
        self.observations.force(outer - self.first.column, at);
    }

    pub(super) fn in_preamble(&self, index: usize) -> bool {
        self.parent.in_preamble(self.position(index).outer)
    }

    pub(super) fn claim(&self, index: usize, name: Option<&str>) {
        self.parent.claim(self.position(index).outer, name);
    }

    fn start(&self, outer: usize) -> f64 {
        if outer == self.first.column {
            self.source + self.first.dy
        } else {
            self.parent.top + self.head
        }
    }

    fn space(&self, outer: usize) -> f64 {
        let room = self.room(outer);
        let Some(limit) = self.bounds.max else {
            return room;
        };
        if self.parent.in_preamble(outer) {
            return room;
        }
        let remaining = (limit - self.used_before(outer)).max(0.);
        if remaining <= room + EPSILON {
            // 强制断点可以越过它继续往后排，此前的栏仍须按最先用尽的一排定位。
            let first = self.terminal.get().map_or(outer, |t| t.min(outer));
            self.terminal.set(Some(first));
        }
        room.min(remaining).max(1.)
    }

    fn stretch(&self, index: usize, gap: f64) -> Option<f64> {
        let outer = self.position(index).outer;
        let Some(limit) = self.bounds.max else {
            return Some(gap);
        };
        if self.parent.in_preamble(outer) {
            return Some(gap);
        }
        let room = self.room(outer);
        let remaining = (limit - self.used_before(outer)).max(0.);
        // 本层平衡时自行压低的栏高，缺口只与本层有关。
        if self
            .limits
            .borrow()
            .get(&outer)
            .is_some_and(|&test| test + EPSILON < room.min(remaining))
        {
            return Some(gap);
        }
        (remaining > room + EPSILON).then(|| gap.min(self.widest_space(outer) - room))
    }

    fn used_before(&self, outer: usize) -> f64 {
        let mut cache = self.consumed.borrow_mut();
        let mut used = cache.last().copied().unwrap_or_default();
        while cache.len() < outer - self.first.column {
            let current = self.first.column + cache.len();
            if !self.parent.in_preamble(current) {
                let room = self.room(current);
                used += if self.parent.open(current) {
                    self.used.borrow().get(&current).copied().unwrap_or(0.)
                } else {
                    room
                };
            }
            cache.push(used);
        }
        if outer == self.first.column {
            0.
        } else {
            cache[outer - self.first.column - 1]
        }
    }

    /// 外栏里可用的空间，不计本组的高度上限。
    fn room(&self, outer: usize) -> f64 {
        // CSS Fragmentation 3 §5.1：零高的碎片容器也须保证向前推进。
        self.raw_room(outer).max(1.)
    }

    fn raw_room(&self, outer: usize) -> f64 {
        self.parent.peek_end(outer) - self.start(outer) - self.foot
    }

    pub(super) fn height(&self, index: usize) -> f64 {
        let outer = self.position(index).outer;
        let space = self.space(outer);
        self.limits
            .borrow()
            .get(&outer)
            .map_or(space, |&test| test.min(space))
    }

    /// 本栏的判断要求栏高不小于 `low` 且小于 `high`。两者相等表示用到了栏高的值。
    pub(super) fn observe(&self, index: usize, low: f64, high: f64) {
        self.observe_row(self.position(index).outer, low, high);
    }

    fn observe_row(&self, outer: usize, low: f64, high: f64) {
        if self.bounds.max.is_some() {
            // 高度上限由前面各排共同消耗，各排的空间都参与计算。
            for n in self.first.column..=outer {
                self.constrain(n, f64::INFINITY, f64::INFINITY);
            }
            return;
        }
        let limit = self.limits.borrow().get(&outer).copied();
        match limit {
            // 本层自行压低的栏高只要求外栏放得下它。
            Some(test) if test <= self.room(outer) => self.constrain(outer, test, f64::INFINITY),
            _ => self.constrain(outer, low, high),
        }
    }

    pub(super) fn observe_exact(&self, index: usize) {
        self.observe(index, f64::INFINITY, f64::INFINITY);
    }

    fn constrain(&self, outer: usize, low: f64, high: f64) {
        let n = outer - self.first.column;
        if self.observations.covers(n, low, high) {
            return;
        }
        let raw = self.raw_room(outer);
        let room = raw.max(1.);
        let (low, high) = if low == high {
            (room, room)
        } else {
            (low.min(room), high.max(room))
        };
        self.observations
            .record_height(n, Room::new(room, low, high, self.parent.open(outer)));
        let Some(rows) = self.parent.rows else {
            return;
        };
        if raw < 1. || low == high {
            rows.observe_exact(outer);
        } else {
            let shift = self.start(outer) + self.foot - self.parent.top + self.parent.shrink;
            rows.observe(outer, low + shift, high + shift);
        }
    }

    pub(super) fn origin(&self, index: usize, stride: Stride) -> (f64, f64) {
        let Location { outer, rank } = self.position(index);
        let (x, y) = self.parent.origin(outer);
        let (bx, by) = self
            .parent
            .flow
            .block_delta(self.start(outer) - self.source);
        let (cx, cy) = stride.at(rank);
        (x + bx + cx, y + by + cy)
    }

    /// 外栏 `outer` 里的一排因放不下而续到下一外栏。
    fn continues(&self, pass: &Pass, outer: usize) -> bool {
        let last = pass
            .end
            .column
            .max(pass.probe.extents.len().saturating_sub(1));
        (1..=last).any(|index| {
            self.position(index - 1).outer == outer
                && self.position(index).outer != outer
                && !self.breaks.borrow().contains_key(&index)
        })
    }

    /// 末排与外栏高度未定时的各排按用到的高度上报。嵌套栏组撑满的一排随外栏伸缩，
    /// 上报的高度不能用于其他栏高。
    fn observe_used(&self, bands: &[Row], all: bool) {
        for (i, row) in bands.iter().enumerate() {
            let reported = all || i + 1 == bands.len() || self.parent.open(row.outer);
            if reported && row.filled {
                self.observe_row(row.outer, f64::INFINITY, f64::INFINITY);
            }
        }
    }

    fn placed(&self, pass: &Pass) -> Vec<Row> {
        let mut rows: Vec<Row> = Vec::new();
        let last = pass
            .end
            .column
            .max(pass.probe.extents.len().saturating_sub(1));
        for index in 0..=last {
            let Location { outer, rank } = self.position(index);
            if rank == 0 {
                rows.push(Row {
                    outer,
                    rules: Vec::new(),
                    at: pass.starts.get(&index).copied().flatten(),
                    used: 0.,
                    sum: 0.,
                    reach: 0.,
                    filled: false,
                    solid: 0.,
                    columns: 0,
                });
            }
            let extent = pass.probe.extents.get(index).copied().unwrap_or_default();
            let row = rows.last_mut().expect("首栏开启一排");
            if rank > 0 && pass.separates(index) {
                row.rules.push(rank);
            }
            let reach = pass.probe.reach.get(index).copied().unwrap_or_default();
            row.sum += reach;
            row.reach = row.reach.max(reach);
            row.columns = rank + 1;
            row.used = row.used.max(extent);
            row.solid = row
                .solid
                .max(pass.probe.solid.get(index).copied().unwrap_or_default());
        }
        let mut known = self.solid.borrow_mut();
        for row in &mut rows {
            // 压低栏高的试排里量不到整盒，不限高时以首次试排的结果为准。
            if !self.parent.open(row.outer) {
                continue;
            }
            let solid = known.entry(row.outer).or_default();
            *solid = solid.max(row.solid);
            row.solid = *solid;
        }
        rows
    }
}

/// 本层交给外层的两种缺口，含义见 [`super::Probe`]。
#[derive(Clone)]
struct Needs {
    gaps: Gaps,
    cuts: Gaps,
}

#[derive(Clone)]
struct Row {
    outer: usize,
    /// 间隙后方一栏的逻辑序号。强制换页前未使用的栏不生成分隔线。
    rules: Vec<usize>,
    at: Option<ResumeAt>,
    used: f64,
    /// 各栏内容高度之和与最大值。不计嵌套栏组续到下一栏时撑满的部分。
    sum: f64,
    reach: f64,
    /// 高度随外栏伸缩。
    filled: bool,
    solid: f64,
    columns: usize,
}

struct Group {
    id: NodeId,
    root: Root,
    available: f64,
    content_start: f64,
    before: f64,
    after: f64,
    first: Offset,
    early: BTreeSet<BreakAt>,
}

/// 先试理论下界。放得下就无需再二分；其余试排在有限的 1/64 px 整数区间内推进。
struct HeightSearch {
    low: u64,
    high: u64,
    trial: Option<u64>,
    best: Option<f64>,
}

impl HeightSearch {
    fn new(low: f64, high: f64) -> Self {
        Self {
            low: (low * 64.).ceil() as u64,
            high: (high * 64.).floor() as u64,
            trial: None,
            best: None,
        }
    }
    fn next(&mut self) -> Option<f64> {
        if self.low > self.high {
            return None;
        }
        let tick = if self.trial.is_none() {
            self.low
        } else {
            self.low + (self.high - self.low) / 2
        };
        self.trial = Some(tick);
        Some(tick as f64 / 64.)
    }
    fn observe(&mut self, fits: bool, shortage: Option<f64>) {
        let tick = self.trial.expect("已给出试排栏高");
        if fits {
            self.best = Some(tick as f64 / 64.);
            self.high = tick - 1;
        } else if tick == u64::MAX {
            self.high = tick - 1;
        } else if let Some(gap) = shortage.filter(|value| value.is_finite() && *value >= 1. / 64.) {
            self.low = tick.saturating_add((gap * 64.).ceil() as u64);
            self.trial = None;
        } else {
            self.low = tick + 1;
        }
    }
}

impl LayoutContext<'_> {
    /// CSS Fragmentation 3 §3.1.1。栏级指令止于最近的栏容器，页级指令继续传播。
    pub(super) fn propagate_break(&self, id: NodeId, at: BreakBetween) -> BreakBetween {
        if self.style(id).columns.active() {
            at.through_columns()
        } else {
            at
        }
    }

    pub(super) fn forces_page(
        &self,
        a: NodeId,
        b: NodeId,
        cols: Columns<'_>,
        at: BreakBetween,
    ) -> bool {
        // all 还会穿过连续媒体中的嵌套栏。always 由最近一层的 forces 处理。
        if at == BreakBetween::All && cols.rows.is_some() {
            return true;
        }
        cols.chain().is_some()
            && ((at != BreakBetween::Always && at.forces(FragmentationKind::Page))
                || self.page_name_changes(a, b, FragmentationKind::Page))
    }

    pub(super) fn column_box(&self, id: NodeId, wm: WritingMode) -> bool {
        let s = self.style(id);
        s.columns.active()
            && s.writing_mode == wm
            && matches!(s.display, Display::Block | Display::ListItem)
            && !s.grid.active
            && !self.is_float(id)
            && self.column_blocks(id).is_some()
            && !self.local_scroll_container(id, s)
    }

    /// 只有分页遍历可达的同轴多栏才延迟分栏。行内原子、滚动面及正交子树仍独立布局。
    pub(super) fn page_column_path(&self, id: NodeId, wm: WritingMode) -> bool {
        if !self.column_box(id, wm) {
            return false;
        }
        let mut cursor = self.dom.node(id).parent;
        while let Some(parent) = cursor {
            if parent == self.dom.document {
                break;
            }
            let style = self.style(parent);
            if style.display != Display::Contents
                && (self.is_float(parent)
                    || (self.is_monolithic(parent, wm) && !self.column_box(parent, wm))
                    || self.column_blocks(parent).is_none())
            {
                return false;
            }
            cursor = self.dom.node(parent).parent;
        }
        true
    }

    pub(super) fn needs_page_columns(&self, id: NodeId, cols: Columns<'_>) -> bool {
        if cols.chain().is_some() {
            // 只有 fragment_columns 为分页保留的栏组才能交给外层页分片。
            // 浮动等独立上下文内部的栏已单独排好，不能因检查内部强制断点而再次分栏。
            self.page_column_path(id, cols.wm)
        } else {
            self.tracks.through.contains(&id) && self.column_box(id, cols.wm)
        }
    }

    /// CSS Fragmentation 4 §3.1。沿 all 所在的流向上寻找同轴多栏。只让确有外层
    /// 栏容器的内层盒延迟到外层分片，正常的独立多栏仍由原路径处理。
    pub(in crate::layout) fn link_nested_columns(&mut self) {
        for (&id, style) in self.styles {
            if style.columns.before != BreakBetween::All && style.columns.after != BreakBetween::All
            {
                continue;
            }
            if style.display == Display::None || style.position.out_of_flow() || self.is_float(id) {
                continue;
            }
            let Some(wm) = self
                .dom
                .node(id)
                .parent
                .filter(|&n| n != self.dom.document)
                .map(|n| self.style(n).writing_mode)
            else {
                continue;
            };
            let before = (style.columns.before == BreakBetween::All)
                .then(|| self.break_scope(id, wm, true))
                .flatten();
            let after = (style.columns.after == BreakBetween::All)
                .then(|| self.break_scope(id, wm, false))
                .flatten();
            for scope in [before, after].into_iter().flatten() {
                self.link_scope(scope, wm);
            }
        }
    }

    /// `parent` 的两个子盒之间有 `all`，它切开由此向上的各层同轴多栏。
    fn link_scope(&mut self, parent: NodeId, wm: WritingMode) {
        let mut cursor = Some(parent);
        let mut inner = None;
        let mut path = Vec::new();
        while let Some(parent) = cursor.filter(|&n| n != self.dom.document) {
            if self.column_box(parent, wm) {
                if let Some(nested) = inner.replace(parent) {
                    self.tracks.through.insert(nested);
                    self.tracks.split.extend(path.drain(..));
                }
            } else if self.style(parent).display != Display::Contents
                && self.is_monolithic(parent, wm)
            {
                break;
            }
            path.push(parent);
            cursor = self.dom.node(parent).parent;
        }
    }

    /// CSS Fragmentation 3 §4.1：首个子盒之前与末个子盒之后的断点传播到父盒，直到前后有兄弟才
    /// 成为兄弟之间的断点。返回断点所在的父盒。传到碎片化根仍没有兄弟的断点不起作用。
    fn break_scope(&self, id: NodeId, wm: WritingMode, before: bool) -> Option<NodeId> {
        let mut child = id;
        loop {
            let mut parent = self.dom.node(child).parent?;
            while parent != self.dom.document && self.style(parent).display == Display::Contents {
                parent = self.dom.node(parent).parent?;
            }
            if parent == self.dom.document {
                return None;
            }
            let blocks = self.column_blocks(parent)?;
            let edge = if before {
                blocks.first()
            } else {
                blocks.last()
            };
            if *edge? != child {
                return blocks.contains(&child).then_some(parent);
            }
            if self.is_monolithic(parent, wm) && !self.column_box(parent, wm) {
                return None;
            }
            child = parent;
        }
    }

    pub(super) fn first_column_extent(&self, id: NodeId, cols: Columns<'_>) -> f64 {
        let flow = cols.flow;
        let wm = cols.wm;
        let Some(&r) = self.box_rects.get(&id) else {
            return 0.;
        };
        let style = self.style(id);
        if (!style.columns.active() && self.is_monolithic(id, wm))
            || !style.columns.active()
                && !flow.block_size_auto(style)
                && style.columns.part.is_none()
            || style.columns.inside.avoids(FragmentationKind::Column)
        {
            return flow.size(r);
        }
        if let Some(blocks) = self.column_blocks(id) {
            // §2.2：零块尺寸的空盒（包括跨栏祖先的空末片）没有占用首排。
            // 沿流查找实际起排的内容，保留其原始偏移，遇强制分页则本排到此为止。
            let mut previous = None;
            for child in blocks {
                let Some(&rect) = self.box_rects.get(&child) else {
                    continue;
                };
                if let Some(prev) = previous.replace(child) {
                    let at = self
                        .break_after(prev, cols)
                        .join(self.break_before(child, cols));
                    if self.forces_page(prev, child, cols, at) || at == BreakBetween::All {
                        break;
                    }
                }
                let extent = self.first_column_extent(child, cols);
                if flow.size(rect) > 0. || extent > 0. {
                    return flow.start(rect) - flow.start(r) + extent;
                }
            }
        }
        let first = self
            .tracks
            .lines
            .get(&id)
            .and_then(|lines| lines.get(1))
            .map_or(0., |v| v.0);
        self.box_start_inset(flow, id) + first
    }

    fn bounds(&self, group: &Group, flow: Flow) -> Bounds {
        let style = self.style(group.id);
        let edges = group.before + group.after;
        let auto = flow.block_size_auto(style) && !self.sized_column_line(group.id);
        let (max, min) = if auto {
            let (limit, floor, base) = if flow == Flow::Down {
                (
                    style.max_height,
                    style.min_height,
                    self.containing_block_definite_height(group.id),
                )
            } else {
                (
                    style.max_width,
                    style.min_width,
                    self.containing_block_definite_width(group.id),
                )
            };
            let sizing = style.box_sizing;
            let min = self
                .resolve_min_size_content(floor, base, edges, sizing, None)
                .filter(|&v| v > 0.);
            // 两者冲突时最小尺寸优先（CSS 2 §10.7）。
            let max = self
                .resolve_max_size_content(limit, base, edges, sizing, None)
                .map(|v| v.max(min.unwrap_or(0.)));
            (max, min)
        } else {
            let size = flow.size(self.box_rects[&group.id]);
            (Some((size - edges).max(0.)), None)
        };
        Bounds {
            max,
            min,
            definite: !auto,
        }
    }

    fn group(&self, id: NodeId, parent: Columns<'_>, first: Offset, pass: &Pass) -> Group {
        let flow = parent.flow;
        let rect = self.box_rects[&id];
        let insets = self.column_insets(id);
        let edge = |i: usize| insets[i];
        let available = if flow == Flow::Down {
            rect.width - edge(1) - edge(3)
        } else {
            rect.height - edge(0) - edge(2)
        };
        let before = edge(flow.start_side());
        let root = if self.column_blocks(id).is_some_and(|b| b.is_empty()) {
            Root::Lines(id)
        } else {
            Root::Children(id)
        };
        Group {
            id,
            root,
            available: available.max(0.),
            content_start: flow.start(rect) + before,
            before,
            after: edge(flow.end_side()),
            first,
            early: pass
                .early
                .iter()
                .copied()
                .filter(|&at| self.early_within(id, at))
                .collect(),
        }
    }

    pub(super) fn fragment_page_columns(
        &mut self,
        id: NodeId,
        parent: Columns<'_>,
        pos: &mut Offset,
        pass: &mut Pass,
    ) {
        let group = self.group(id, parent, *pos, pass);
        let style = &self.styles[&id];
        let repeat = style.columns.decoration == BoxDecorationBreak::Clone;
        let rows = Rows {
            parent,
            observations: Observations::default(),
            first: *pos,
            source: group.content_start,
            bounds: self.bounds(&group, parent.flow),
            consumed: RefCell::default(),
            used: RefCell::default(),
            solid: RefCell::default(),
            base: Ancestors::capture(parent),
            terminal: std::cell::Cell::new(None),
            head: if repeat { group.before } else { 0. },
            foot: if repeat { group.after } else { 0. },
            count: style
                .columns
                .used_count(group.available, style.font_size)
                .max(1),
            seed: parent.chain().map_or(0, |c| c.frames.borrow().len()),
            breaks: RefCell::default(),
            limits: RefCell::default(),
        };
        let cols = Columns {
            rows: Some(&rows),
            trials: parent.trials,
            ..Self::column_context(
                style,
                parent.wm,
                group.available,
                group.content_start,
                rows.space(pos.column),
            )
        };
        // 跨栏片的剩余尺寸还取决于前一栏组的实际断点，不能仅凭可用栏高重放。
        let track_parts = style.columns.is_line() && !self.tracks.part_sizes.is_empty();
        if pass.dry && !track_parts {
            if let Some((bands, needs)) = rows.replay(&group) {
                Self::note_needs(&needs, parent, pass);
                self.place_rows(&group, &rows, bands, pos, pass);
                return;
            }
        }
        #[cfg(test)]
        column_trials::record_solve();
        let mut settled = self.settle_from(group.root, cols, group.early.clone());
        // 只有排满外栏而自然断开时，加高外栏才可能少占一栏。强制断点和本层平衡时
        // 自行压低的栏高所产生的缺口与外层无关。
        let mut gaps = std::mem::take(&mut settled.probe.gaps);
        gaps.retain(|&outer, _| rows.continues(&settled, outer));
        let mut cuts = settled.probe.cuts.clone();
        // 整组要求避免断开时，自然换到另一排就是切开了它。
        if parent.avoid_inside(style, pos.column) || pass.levels.iter().any(|l| l.avoid) {
            for (&outer, &s) in &gaps {
                Probe::note_least(&mut cuts, outer, s);
            }
        }
        let needs = Needs { gaps, cuts };
        let balance = !style.columns.sequential() && rows.count > 1;
        if balance || rows.bounds.max.is_some() {
            settled = self.settle_rows(&group, cols, &rows, settled, balance);
        }
        let done = if pass.dry {
            settled
        } else {
            self.run_pass(group.root, cols, false, false, settled.early)
        };
        let mut bands = rows.placed(&done);
        for row in &mut bands {
            row.filled =
                row.used > row.reach + EPSILON && !rows.limits.borrow().contains_key(&row.outer);
        }
        if pass.dry {
            rows.observe_used(&bands, style.columns.balance_all());
        }
        if track_parts {
            self.accept_part_progress(&done);
        } else if pass.dry {
            rows.remember(&group, &bands, &needs);
        }
        Self::note_needs(&needs, parent, pass);
        self.place_rows(&group, &rows, bands, pos, pass);
    }

    /// 逐层传递下一处实际可用断点所缺的最小空间。
    fn note_needs(needs: &Needs, parent: Columns<'_>, pass: &mut Pass) {
        for (&outer, &s) in &needs.gaps {
            pass.note_gap(s, parent, outer);
        }
        for (&outer, &s) in &needs.cuts {
            pass.note_cut(s, parent, outer);
        }
    }

    /// 平衡嵌套栏时，最低可用栏高由最深处的行或不可分的盒决定。
    /// 不能把在连续页面上已经平衡过的整排高度当作子树的最小高度。
    fn minimum_row(&self, id: NodeId, wm: WritingMode) -> f64 {
        let size = self
            .box_rects
            .get(&id)
            .map_or(0., |r| Flow::of(wm).size(*r));
        if !self.column_box(id, wm) && self.unsplit(id, wm) {
            return size;
        }
        match self.column_blocks(id) {
            Some(blocks) if !blocks.is_empty() => blocks
                .into_iter()
                .map(|child| self.minimum_row(child, wm))
                .fold(0., f64::max),
            Some(_) => self.tallest_line(id).unwrap_or(0.),
            None => size,
        }
    }

    /// §7.1：先用完整的剩余空间求出分页位置，再在不改变分页位置的前提下平衡。
    /// 保留每页起始的块或行记号，不能只看总页数。外栏高度未定时没有可用的剩余空间，
    /// 每排都按平衡后的高度上报，并依次从高度上限里扣减。
    fn settle_rows(
        &mut self,
        g: &Group,
        cols: Columns<'_>,
        rows: &Rows<'_>,
        initial: Pass,
        balance: bool,
    ) -> Pass {
        let all = self.style(g.id).columns.balance_all();
        let mut layout = rows.placed(&initial);
        let cuts = initial.probe.cuts.clone();
        if balance && layout.len() == 1 {
            let edges = self.line_edge_minimum(g.id, cols.wm, g.content_start);
            layout[0].solid = layout[0]
                .solid
                .max(self.minimum_row(g.id, cols.wm))
                .max(edges);
        }
        let mut last = Some(initial);
        let mut n = 0;
        while n < layout.len() {
            let open = rows.parent.open(layout[n].outer);
            let end = n + 1 == layout.len();
            if balance && (all || end || open) {
                last = self.balance_row(g, cols, &layout, &cuts, n, last);
            }
            if open && !end && rows.bounds.max.is_some() {
                let pass = last
                    .take()
                    .unwrap_or_else(|| self.settle_from(g.root, cols, g.early.clone()));
                let used = rows.placed(&pass).get(n).map_or(0., |row| row.used);
                last = if rows.settle_used(layout[n].outer, used) {
                    let pass = self.settle_from(g.root, cols, g.early.clone());
                    layout = rows.placed(&pass);
                    Some(pass)
                } else {
                    Some(pass)
                };
            }
            n += 1;
        }
        last.unwrap_or_else(|| self.settle_from(g.root, cols, g.early.clone()))
    }

    /// 求第 n 排的最小栏高并写入 `rows.limits`。`last` 是与当前限高一致的末次试排，没有则为空。
    fn balance_row(
        &mut self,
        g: &Group,
        cols: Columns<'_>,
        layout: &[Row],
        cuts: &Gaps,
        n: usize,
        mut last: Option<Pass>,
    ) -> Option<Pass> {
        let rows = cols.rows?;
        let row = &layout[n];
        if rows.parent.in_preamble(row.outer) {
            return last;
        }
        let target = ceil_layout_unit(row.sum / rows.count as f64)
            .max(row.solid)
            .max(1.);
        if target + EPSILON >= row.used {
            return last;
        }
        // 栏高降到各处判断的分界仍是同样的断点，撑满外栏的部分随之缩短。
        let lowest = rows.observations.lowest(row.outer - rows.first.column);
        let mut search = HeightSearch::new(target, lowest.max(target).min(row.used));
        while let Some(test) = search.next() {
            rows.limits.borrow_mut().insert(row.outer, test);
            let trial = self.settle_from(g.root, cols, g.early.clone());
            let actual = rows.placed(&trial);
            // 高度上限用尽的一排会沿行内轴溢出，不能靠多出溢出栏来压低栏高。
            // 整排放得下时没有切开的盒，也不能为压低栏高去切。
            let cut = trial.probe.cuts.get(&row.outer).copied();
            let fits = actual.len() == layout.len()
                && (cut.is_none() || cuts.contains_key(&row.outer))
                && actual[n].columns <= row.columns.max(rows.count)
                && actual[n].used <= test + EPSILON
                && actual.iter().zip(layout).all(|(a, b)| a.at == b.at);
            let gap = trial.probe.gaps.get(&row.outer).copied();
            search.observe(fits, [gap, cut].into_iter().flatten().reduce(libm::fmin));
            last = fits.then_some(trial);
        }
        let mut limits = rows.limits.borrow_mut();
        if let Some(height) = search.best {
            limits.insert(row.outer, height);
        } else {
            limits.remove(&row.outer);
        }
        last
    }

    /// 先记录内容自身的高度需求，再按作者给出的尺寸补齐留白。
    /// 补出的空排参与定位，但不能反过来增加外层平衡排版时的最小内容高度。
    fn finalize_row_sizes(
        &self,
        g: &Group,
        rows: &Rows<'_>,
        bands: &mut Vec<Row>,
        pass: &mut Pass,
    ) {
        let parent = rows.parent;
        let open = parent.open(bands[0].outer);
        let avoid = parent.avoid_inside(self.style(g.id), bands[0].outer);
        let mut needs = Vec::new();
        if open {
            let lead = self.lead_extent(g.id, parent.wm);
            pass.probe.note_solid(bands[0].outer, lead + rows.foot);
            for row in bands.iter() {
                rows.settle_used(row.outer, row.used);
                needs.push(row.used.min(rows.widest_space(row.outer)));
            }
        } else if pass.dry {
            for row in bands.iter() {
                pass.probe
                    .note_solid(row.outer, row.solid + rows.head + rows.foot);
            }
        }
        rows.extend_sized(bands);
        for (row, need) in bands.iter().zip(needs) {
            pass.probe.note_slack(row.outer, row.used - need);
            let solid = if avoid {
                need
            } else {
                row.solid.min(need) + rows.head
            };
            pass.probe.note_solid(row.outer, solid + rows.foot);
        }
    }

    fn place_rows(
        &mut self,
        g: &Group,
        rows: &Rows<'_>,
        mut bands: Vec<Row>,
        pos: &mut Offset,
        pass: &mut Pass,
    ) {
        let parent = rows.parent;
        let flow = parent.flow;
        let rect = self.box_rects[&g.id];
        let mut pieces = Vec::new();
        self.finalize_row_sizes(g, rows, &mut bands, pass);
        for (i, row) in bands.iter().enumerate() {
            let last = i + 1 == bands.len();
            let top = if i == 0 {
                flow.start(rect) + g.first.dy
            } else {
                parent.top
            };
            let end = if last {
                let end = rows.start(row.outer) + row.used + g.after;
                // 结束侧的边框与内边距不能伸出外栏。
                if pass.dry {
                    pass.note_cut(parent.over(row.outer, end), parent, row.outer);
                }
                end
            } else {
                // 平衡外层栏高的首次试排不限高，强制断点前的一段只占实际用到的高度。
                let end = parent.peek_end(row.outer);
                if end.is_infinite() || parent.open(row.outer) {
                    rows.start(row.outer) + row.used + rows.foot
                } else {
                    end
                }
            };
            // 只有最后一排确定整个多栏盒之后的源坐标变换。浮动在主流之后定位，
            // 需要和普通兄弟使用完全相同的末页、块向偏移。
            if last {
                let next = Offset {
                    column: row.outer,
                    dy: end - flow.start(rect) - flow.size(rect),
                };
                pass.relocate(pos, flow.start(rect) + flow.size(rect), next);
            }
            if i > 0 {
                pass.mark_start(row.outer, row.at);
            }
            if last {
                pass.note_extent(row.outer, end);
                pass.filled = row.filled.then_some(row.outer);
            } else {
                let reach = rows.start(row.outer) + row.reach + rows.foot;
                pass.note_filled(row.outer, end, reach.min(end));
            }
            if !pass.dry {
                let r = flow.with_range(rect, top, end.max(top));
                let (x, y) = parent.origin(row.outer);
                let piece = Rect {
                    x: r.x + x,
                    y: r.y + y,
                    ..r
                };
                if !row.rules.is_empty() {
                    let before = rows.start(row.outer) - top;
                    let after = if last { g.after } else { rows.foot };
                    self.record_rules(g.id, (i, piece), [before, after], row.rules.iter().copied());
                }
                pieces.push(piece);
            }
        }
        if let Some(bounding) = pieces.iter().copied().reduce(union_rect) {
            self.box_rects.insert(g.id, bounding);
            if pieces.len() > 1 {
                self.tracks.fragments.insert(g.id, pieces);
            } else {
                self.tracks.fragments.remove(&g.id);
            }
        }
    }
}
