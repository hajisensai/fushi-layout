//! 分栏试排的输入由外层实际提供的空间决定。重复平衡外栏时，同一内栏往往递归地
//! 遇到相同输入。只在同一碎片化根内共用干排的段末与续排记号，真正安放仍走原过程。
use super::{BreakAt, BreakBetween, Gaps, Group, Needs, NodeId, Row, Rows};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};

/// 强制断点所在的外栏与取值。左右页取值可能插入空白页，重放时须原样交给页链。
type Force = (usize, BreakBetween);

/// 一排的可用空间，以及使各处判断结果不变的范围 `[low, high)`。
#[derive(Clone, Copy)]
pub(super) struct Room {
    size: f64,
    low: f64,
    high: f64,
    open: bool,
}

/// 平移坐标时的舍入误差。离判断的分界太近时不复用。
const ROUNDING: f64 = 1e-6;

impl Room {
    pub(super) fn new(size: f64, low: f64, high: f64, open: bool) -> Self {
        Self {
            size,
            low,
            high,
            open,
        }
    }

    fn admits(self, size: f64, open: bool) -> bool {
        self.open == open
            && (self.size == size || size >= self.low + ROUNDING && size < self.high - ROUNDING)
    }
}

/// 按实际查询记录各排的可用空间。只有跨页禁断等需要页边界时才记录页侧。
/// 内层的强制断点会推进外层栏组，同一排的空间须与查询时已有的断点一起记录。
pub(super) struct Observations {
    heights: RefCell<BTreeMap<(usize, usize), Room>>,
    /// 页侧随前面插入的空白页改变，同样按断点序列区分。
    edges: RefCell<BTreeMap<(usize, usize), Option<usize>>>,
    /// 已遇到的强制断点序列（相对首个外栏的位置与取值），第 0 项为空。
    forces: RefCell<Vec<Vec<Force>>>,
    state: Cell<usize>,
    /// 结果还取决于外层已经选定的断点，不能只按空间与页边界重放。
    sealed: Cell<bool>,
}

impl Default for Observations {
    fn default() -> Self {
        Self {
            heights: RefCell::default(),
            edges: RefCell::default(),
            forces: RefCell::new(vec![Vec::new()]),
            state: Cell::new(0),
            sealed: Cell::new(false),
        }
    }
}

impl Observations {
    pub(super) fn record_height(&self, n: usize, room: Room) {
        self.heights
            .borrow_mut()
            .entry((self.state.get(), n))
            .and_modify(|old| {
                old.low = old.low.max(room.low);
                old.high = old.high.min(room.high);
            })
            .or_insert(room);
    }

    /// 已有记录不宽于 `[low, high)`，外层也已经知道。
    pub(super) fn covers(&self, n: usize, low: f64, high: f64) -> bool {
        self.heights
            .borrow()
            .get(&(self.state.get(), n))
            .is_some_and(|r| r.low == r.high || low != high && low <= r.low && high >= r.high)
    }

    /// 使现有判断都不变的最低高度。
    pub(super) fn lowest(&self, n: usize) -> f64 {
        self.heights
            .borrow()
            .get(&(self.state.get(), n))
            .map_or(f64::INFINITY, |r| r.low)
    }

    pub(super) fn seal(&self) {
        self.sealed.set(true);
    }

    pub(super) fn state(&self) -> usize {
        self.state.get()
    }

    pub(super) fn enter(&self, state: usize) {
        self.state.set(state);
    }

    pub(super) fn force(&self, n: usize, at: BreakBetween) {
        let mut forces = self.forces.borrow_mut();
        let mut next = forces[self.state.get()].clone();
        next.push((n, at));
        let state = forces.iter().position(|f| *f == next).unwrap_or_else(|| {
            forces.push(next);
            forces.len() - 1
        });
        self.state.set(state);
    }
}

struct Trial {
    early: BTreeSet<BreakAt>,
    heights: BTreeMap<(usize, usize), Room>,
    forces: Vec<Vec<Force>>,
    /// 求解结束时外层所处的断点序列。
    state: usize,
    edges: BTreeMap<(usize, usize), Option<usize>>,
    needs: Needs,
    bands: Vec<Row>,
}

#[derive(Default)]
pub(in super::super) struct Trials {
    nodes: BTreeMap<NodeId, Vec<Trial>>,
    entries: usize,
}

impl Rows<'_> {
    pub(super) fn edge(&self, outer: usize) -> Option<usize> {
        let edge = self.parent.page_edge(outer);
        self.observations
            .edges
            .borrow_mut()
            .insert((self.observations.state(), outer - self.first.column), edge);
        edge
    }

    fn trials(&self) -> Option<&RefCell<Trials>> {
        // 有名页和前导段影响页面链的建立，有它们时 `trials` 为空。
        #[cfg(test)]
        if BYPASS.get() {
            return None;
        }
        self.parent.rows?;
        self.parent.trials
    }

    pub(super) fn replay(&self, g: &Group) -> Option<(Vec<Row>, Needs)> {
        let trials = self.trials()?.borrow();
        let records = trials.nodes.get(&g.id)?;
        let first = g.first.column;
        let found = records
            .iter()
            .rev()
            .filter(|r| r.early == g.early && self.same_heights(r) && self.same_edges(r))
            .find_map(|r| self.shifted(r).map(|needs| (r, needs)));
        // 未命中的探测也可能触及尚未使用的页。外层只应看到本次实际结果。
        self.reset();
        let (found, needs) = found?;
        // 外层的试排同样依赖这些判断。
        self.each_room(found, |outer, room| {
            self.constrain(outer, room.low, room.high);
            true
        });
        self.enter_forces(&found.forces[found.state]);
        let mut bands = found.bands.clone();
        if let Some(last) = bands.last() {
            self.visit(0, last.outer);
        }
        for row in &mut bands {
            row.outer += first;
            self.parent.claim(row.outer, None);
        }
        #[cfg(test)]
        REPLAYS.set(REPLAYS.get() + 1);
        Some((bands, needs))
    }

    /// 从求解起点重新施加一串强制断点。断点前的外栏与断点取值都相同，页链插入的空白页也相同。
    fn enter_forces(&self, forces: &[Force]) {
        self.reset();
        let mut next = 0;
        for &(n, at) in forces {
            self.visit(next, n);
            self.force_parent(self.first.column + n, at);
            next = n + 1;
        }
    }

    /// 高度有上限的外层在排到某一栏时才知道额度是否用完，此后的栏序随之改变。
    /// 重放须按求解时的次序经过同样的外栏。
    fn visit(&self, from: usize, to: usize) {
        for n in from..=to {
            self.room(self.first.column + n);
        }
    }

    fn same_heights(&self, r: &Trial) -> bool {
        self.each_room(r, |outer, room| {
            room.admits(self.room(outer), self.parent.open(outer))
        })
    }

    fn each_room(&self, r: &Trial, mut check: impl FnMut(usize, Room) -> bool) -> bool {
        let mut state = 0;
        self.reset();
        r.heights.iter().all(|(&(s, n), &room)| {
            if s != state {
                state = s;
                self.enter_forces(&r.forces[s]);
            }
            check(self.first.column + n, room)
        })
    }

    /// 缺口随栏高增减，断点不变。同一外栏在不同断点序列下高度不同时无从换算。
    fn shifted(&self, r: &Trial) -> Option<Needs> {
        let mut grown = BTreeMap::new();
        let known = self.each_room(r, |outer, room| {
            let d = self.room(outer) - room.size;
            // 不限高的栏里没有缺口。
            let d = if d.is_nan() { 0. } else { d };
            *grown.entry(outer).or_insert(d) == d
        });
        let shift = |gaps: &Gaps| -> Gaps {
            gaps.iter()
                .map(|(&n, &s)| {
                    let outer = n + self.first.column;
                    (outer, s - grown.get(&outer).copied().unwrap_or(0.))
                })
                .collect()
        };
        known.then(|| Needs {
            gaps: shift(&r.needs.gaps),
            cuts: shift(&r.needs.cuts),
        })
    }

    fn same_edges(&self, r: &Trial) -> bool {
        let mut state = None;
        r.edges.iter().all(|(&(s, n), &page)| {
            if state != Some(s) {
                state = Some(s);
                self.enter_forces(&r.forces[s]);
            }
            self.edge(self.first.column + n) == page
        })
    }

    pub(super) fn remember(&self, g: &Group, bands: &[Row], needs: &Needs) {
        if self.observations.sealed.get() {
            return;
        }
        let forces = self.observations.forces.borrow();
        let Some(trials) = self.trials() else {
            return;
        };
        let heights = self.observations.heights.borrow();
        let edges = self.observations.edges.borrow();
        let weight = bands.len()
            + heights.len()
            + edges.len()
            + g.early.len()
            + needs.gaps.len()
            + needs.cuts.len()
            + forces.iter().map(Vec::len).sum::<usize>();
        let mut trials = trials.borrow_mut();
        // 预算仅限制试排结果的驻留。未记录的子树仍逐项完整求解。
        if trials.entries + weight > 65536 {
            return;
        }
        trials.entries += weight;
        let shift = |gaps: &Gaps| -> Gaps {
            gaps.iter()
                .map(|(&n, &s)| (n - g.first.column, s))
                .collect()
        };
        let needs = Needs {
            gaps: shift(&needs.gaps),
            cuts: shift(&needs.cuts),
        };
        let mut relative = bands.to_vec();
        for row in &mut relative {
            row.outer -= g.first.column;
        }
        trials.nodes.entry(g.id).or_default().push(Trial {
            early: g.early.clone(),
            heights: heights.clone(),
            forces: forces.clone(),
            state: self.observations.state(),
            edges: edges.clone(),
            needs,
            bands: relative,
        });
    }
}

#[cfg(test)]
thread_local! {
    static SOLVES: Cell<usize> = const { Cell::new(0) };
    static REPLAYS: Cell<usize> = const { Cell::new(0) };
    static PASSES: Cell<usize> = const { Cell::new(0) };
    static BYPASS: Cell<bool> = const { Cell::new(false) };
}

/// 一遍完整或中止的碎片化。平衡与回退都由它组成，计入每层自己的全部试排。
#[cfg(test)]
pub(in super::super) fn record_pass() {
    PASSES.set(PASSES.get() + 1);
}

#[cfg(test)]
pub(super) fn record_solve() {
    SOLVES.set(SOLVES.get() + 1);
}

#[cfg(test)]
mod tests {
    use super::{BYPASS, PASSES, REPLAYS, SOLVES};
    use crate::{
        paged::{PageOptions, PagedOutput},
        render_html, render_html_paged,
        style::MatrixInjection,
        RenderOptions,
    };
    use fl_tree::BoxNode;
    use std::path::Path;

    fn options() -> RenderOptions {
        RenderOptions {
            case_id: "column-trials".into(),
            viewport_width: 200.,
            viewport_height: 100.,
            device_pixel_ratio: 1.,
            font_size_px: 16.,
            line_height: "normal".into(),
            matrix_injection: MatrixInjection::Layer,
            hyphen_data_dir: None,
            resource_root: None,
        }
    }

    fn layout(levels: usize, count: usize, extra: &str, bypass: bool) -> PagedOutput {
        let opts = options();
        let html=format!("<!doctype html><style>body{{margin:0}}section{{columns:2;column-gap:0}}div{{height:20px;break-inside:avoid}}{extra}</style><body>{}{}{}",
            "<section>".repeat(levels),"<div></div>".repeat(count),"</section>".repeat(levels));
        SOLVES.set(0);
        REPLAYS.set(0);
        BYPASS.set(bypass);
        let out = render_html_paged(&html, Path::new("."), &opts, &PageOptions::default());
        BYPASS.set(false);
        out.unwrap()
    }

    #[test]
    fn same_pages_and_fragments_with_and_without_trial_sharing() {
        for css in [
            "",
            "section{column-fill:balance-all}",
            "div:nth-child(3n){height:12.5px}",
            "section{padding:3px;box-decoration-break:clone}",
            "div:nth-child(6){break-before:page}",
            "div:nth-child(6){break-before:all}",
            "div:nth-child(3){break-before:all}div:nth-child(9){break-before:left}",
            "div:nth-child(4n){break-before:right}@page:left{size:200px 80px}",
            "div:nth-child(7n){break-before:avoid-page}",
            "@page:left{size:200px 80px}",
            "section{max-height:1000px}",
            "section section{max-height:130px}",
            "section section{height:150px}",
        ] {
            let reused = layout(3, 43, css, false);
            if css.is_empty() {
                assert!(REPLAYS.get() > 0);
            }
            let fresh = layout(3, 43, css, true);
            assert_eq!(reused.pages, fresh.pages, "{css}");
            assert_eq!(reused.output.layout_dump, fresh.output.layout_dump, "{css}");
        }
    }

    #[test]
    fn repeated_nested_balancing_has_a_bounded_number_of_solves() {
        for (levels, count) in [(5, 6), (12, 200), (15, 10)] {
            let out = layout(levels, count, "", false);
            assert_eq!(out.pages.len(), 1);
            let mut node = &out.output.layout_dump.root.children[1];
            for _ in 0..levels {
                node = &node.children[0];
            }
            assert_eq!(node.children.len(), count);
            let solves = SOLVES.get();
            assert!(
                REPLAYS.get() > 0 && solves <= levels * 24,
                "{levels} 层试排了 {solves} 次"
            );
        }
    }

    fn continuous(levels: usize, before: usize, after: usize, css: &str, bypass: bool) -> BoxNode {
        let html = format!(
            "<!doctype html><style>body{{margin:0}}section{{columns:2;column-gap:0}}\
             div{{height:20px}}i{{display:block;height:20px;break-before:all}}{css}</style>\
             <body>{}{}<i></i>{}{}",
            "<section>".repeat(levels),
            "<div></div>".repeat(before),
            "<div></div>".repeat(after),
            "</section>".repeat(levels)
        );
        SOLVES.set(0);
        REPLAYS.set(0);
        BYPASS.set(bypass);
        let out = render_html(&html, Path::new("."), &options());
        BYPASS.set(false);
        out.unwrap().layout_dump.root
    }

    #[test]
    fn continuous_forced_breaks_replay_to_the_same_geometry() {
        for (levels, before, after) in [(2, 3, 5), (3, 1, 9), (3, 8, 7), (4, 5, 6)] {
            for css in [
                "",
                "div:nth-child(3n){break-inside:avoid;height:35px}",
                "div:nth-child(4n){break-before:all}",
                "section{padding:3px;box-decoration-break:clone}",
                "section section{min-height:70px}",
                "section{max-height:90px}",
                "section section{height:55px}",
                "section{max-height:1000px}section section{max-height:45px}",
            ] {
                let reused = continuous(levels, before, after, css, false);
                let fresh = continuous(levels, before, after, css, true);
                assert_eq!(reused, fresh, "{levels} {before} {after} {css}");
            }
        }
    }

    #[test]
    fn unlimited_height_balancing_does_not_multiply_with_nesting_depth() {
        for css in ["", "section{max-height:5000px}", "section{min-height:50px}"] {
            for levels in [4, 8, 12] {
                continuous(levels, 6, 9, css, false);
                let solves = SOLVES.get();
                assert!(
                    solves <= levels * levels * 5,
                    "{css} {levels} 层试排了 {solves} 次"
                );
            }
        }
    }

    /// 由内向外交替套三栏与两栏，返回求解次数与试排遍数。
    fn text_solves(levels: usize, body: &str, paged: bool) -> (usize, usize) {
        let mut html = body.to_owned();
        for level in 0..levels {
            html = format!(
                "<section style='columns:{}'>{html}</section>",
                3 - level % 2
            );
        }
        let html = format!(
            "<!doctype html><style>body{{margin:0}}p{{margin:0;font-size:10px;line-height:20px}}\
             section{{column-gap:4px}}</style><body>{html}"
        );
        let opts = RenderOptions {
            viewport_width: 360.,
            viewport_height: 130.,
            ..options()
        };
        SOLVES.set(0);
        PASSES.set(0);
        if paged {
            render_html_paged(&html, Path::new("."), &opts, &PageOptions::default()).unwrap();
        } else {
            render_html(&html, Path::new("."), &opts).unwrap();
        }
        (SOLVES.get(), PASSES.get())
    }

    #[test]
    fn forced_breaks_in_text_do_not_multiply_solves_with_nesting_depth() {
        let body = |css: &str| {
            format!(
                "<p>x<br>x</p><p style='break-before:all;{css}'>x<br>x<br>x<br>x</p><p>x<br>x<br>x</p>"
            )
        };
        for (body, name) in [
            (body(""), "文字行"),
            (body("break-inside:avoid"), "避免断开"),
            (
                format!("{}<div style='height:30px'></div>", body("")),
                "空块",
            ),
        ] {
            for paged in [false, true] {
                // 每多一层只多出常数个不同的断点布局，各层都要向上传，总数至多随层数平方增长。
                for levels in [3, 5, 7] {
                    let (solves, passes) = text_solves(levels, &body, paged);
                    assert!(
                        solves <= levels * levels * 5 && passes <= levels * levels * 25,
                        "{name}，分页 {paged}，{levels} 层求解 {solves} 次、试排 {passes} 遍"
                    );
                }
            }
        }
    }

    #[test]
    fn a_gap_in_another_row_does_not_slow_the_height_search() {
        // 分页时 30px 与 1/64px 的缺口分属不同的页。逐页平衡只按本页的缺口推进。
        let p = "<p style='break-before:all'>x<br>x<br>x<br>x</p>x<br>x<br>x";
        let html = format!(
            "<!doctype html><style>p{{line-height:20px;font-size:10px;margin:0}}</style>\
             <main style='display:block;columns:2'><section style='columns:3'>\
             <section style='columns:2'><div></div><section style='columns:3'>{p}</section>\
             </section></section></main>"
        );
        let opts = RenderOptions {
            viewport_width: 360.,
            viewport_height: 130.,
            ..options()
        };
        SOLVES.set(0);
        PASSES.set(0);
        render_html_paged(&html, Path::new("."), &opts, &PageOptions::default()).unwrap();
        assert!(SOLVES.get() <= 60 && PASSES.get() <= 300);
    }
}
