//! 分栏试排的输入由外层实际提供的空间决定。重复平衡外栏时，同一内栏往往递归地
//! 遇到相同输入。只在同一碎片化根内共用干排的段末与续排记号，真正安放仍走原过程。
use super::{BreakAt, BreakBetween, Group, NodeId, Row, Rows};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};

/// 按实际查询记录各排的可用空间。只有跨页禁断等需要页边界时才记录页侧。
/// 内层的强制断点会推进外层栏组，同一排的空间须与查询时已有的断点一起记录。
pub(super) struct Observations {
    heights: RefCell<BTreeMap<(usize, usize), (u64, bool)>>,
    edges: RefCell<BTreeMap<usize, Option<usize>>>,
    /// 已遇到的强制断点序列（相对首个外栏），第 0 项为空。
    forces: RefCell<Vec<Vec<usize>>>,
    state: Cell<usize>,
}

impl Default for Observations {
    fn default() -> Self {
        Self {
            heights: RefCell::default(),
            edges: RefCell::default(),
            forces: RefCell::new(vec![Vec::new()]),
            state: Cell::new(0),
        }
    }
}

impl Observations {
    pub(super) fn record_height(&self, n: usize, height: f64, open: bool) {
        self.heights
            .borrow_mut()
            .insert((self.state.get(), n), (height.to_bits(), open));
    }

    pub(super) fn state(&self) -> usize {
        self.state.get()
    }

    pub(super) fn enter(&self, state: usize) {
        self.state.set(state);
    }

    pub(super) fn force(&self, n: usize) {
        let mut forces = self.forces.borrow_mut();
        let mut next = forces[self.state.get()].clone();
        next.push(n);
        let state = forces.iter().position(|f| *f == next).unwrap_or_else(|| {
            forces.push(next);
            forces.len() - 1
        });
        self.state.set(state);
    }
}

struct Trial {
    early: BTreeSet<BreakAt>,
    heights: BTreeMap<(usize, usize), (u64, bool)>,
    forces: Vec<Vec<usize>>,
    /// 求解结束时外层所处的断点序列。
    state: usize,
    edges: BTreeMap<usize, Option<usize>>,
    shortage: Option<f64>,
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
            .insert(outer - self.first.column, edge);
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

    pub(super) fn replay(&self, g: &Group) -> Option<(Vec<Row>, Option<f64>)> {
        let trials = self.trials()?.borrow();
        let records = trials.nodes.get(&g.id)?;
        let first = g.first.column;
        let found = records.iter().rev().find(|r| {
            r.early == g.early
                && self.same_heights(r)
                && r.edges
                    .iter()
                    .all(|(&i, &page)| self.edge(first + i) == page)
        });
        // 未命中的探测也可能触及尚未使用的页。外层只应看到本次实际结果。
        self.reset();
        let found = found?;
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
        Some((bands, found.shortage))
    }

    /// 从求解起点重新施加一串强制断点。连续媒体上只有 `all` 能穿到外层。
    fn enter_forces(&self, forces: &[usize]) {
        self.reset();
        let mut next = 0;
        for &n in forces {
            self.visit(next, n);
            self.force_parent(self.first.column + n, BreakBetween::All);
            next = n + 1;
        }
    }

    /// 高度有上限的外层在排到某一栏时才知道额度是否用完，此后的栏序随之改变。
    /// 重放须按求解时的次序经过同样的外栏。
    fn visit(&self, from: usize, to: usize) {
        for n in from..=to {
            self.unconstrained(self.first.column + n);
        }
    }

    fn same_heights(&self, r: &Trial) -> bool {
        let mut state = 0;
        self.reset();
        r.heights.iter().all(|(&(s, n), &(height, open))| {
            if s != state {
                state = s;
                self.enter_forces(&r.forces[s]);
            }
            let outer = self.first.column + n;
            self.unconstrained(outer).to_bits() == height && self.parent.open(outer) == open
        })
    }

    pub(super) fn remember(&self, g: &Group, bands: &[Row], shortage: Option<f64>) {
        // 分页时强制断点可能插入空白页，不能只凭栏序重放。
        let forces = self.observations.forces.borrow();
        if forces.len() > 1 && self.parent.chain().is_some() {
            return;
        }
        let Some(trials) = self.trials() else {
            return;
        };
        let heights = self.observations.heights.borrow();
        let edges = self.observations.edges.borrow();
        let weight = bands.len()
            + heights.len()
            + edges.len()
            + g.early.len()
            + forces.iter().map(Vec::len).sum::<usize>();
        let mut trials = trials.borrow_mut();
        // 预算仅限制试排结果的驻留。未记录的子树仍逐项完整求解。
        if trials.entries + weight > 65536 {
            return;
        }
        trials.entries += weight;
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
            shortage,
            bands: relative,
        });
    }
}

#[cfg(test)]
thread_local! {
    static SOLVES: Cell<usize> = const { Cell::new(0) };
    static REPLAYS: Cell<usize> = const { Cell::new(0) };
    static BYPASS: Cell<bool> = const { Cell::new(false) };
}

#[cfg(test)]
pub(super) fn record_solve() {
    SOLVES.set(SOLVES.get() + 1);
}

#[cfg(test)]
mod tests {
    use super::{BYPASS, REPLAYS, SOLVES};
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
}
