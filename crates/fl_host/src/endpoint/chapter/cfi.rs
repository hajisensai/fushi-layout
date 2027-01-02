//! 原生分页和连续阅读共用的 EPUB 内容文档定位。路径在源 DOM 上解析，落点以同代的
//! 元素片段和字素为准。不可见的目标不借用相邻段，空锚点则按正文顺序选择邻接片段。
mod assertions;
mod embedded;
mod source;
mod syntax;

use crate::{text::Model, Error};
use fl_engine::{
    dom::{DomTree, NodeId},
    layout::LayoutOutput,
    style::{ComputedStyle, Display, Visibility},
};
use fl_tree::{BoxNode, Rect};
use source::{Destination, Key, Point, Source};
use std::collections::HashMap;
use syntax::Bias;

const INVALID: Error = Error::InvalidRange;

/// 外层盒和字素分开记录。连续流在卷动后重新验证同一位置，分页用它回查学习单位。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Origin {
    Box(NodeId),
    Body(usize),
    Ruby(usize),
}

#[derive(Clone, Copy)]
pub(super) struct Mark<T> {
    pub origin: Origin,
    pub location: T,
}

pub(super) struct Hit<T> {
    pub mark: Mark<T>,
    pub seconds: Option<f64>,
    pub percent: Option<[f64; 2]>,
    pub path: Option<String>,
    pub nested: Option<embedded::Target>,
}

impl<T> Hit<T> {
    pub(super) fn write_media(&self, metadata: &mut serde_json::Value) {
        if let Some(path) = self.path.as_ref() {
            metadata["media_path"] = serde_json::json!(path);
        }
        if let Some(seconds) = self.seconds {
            metadata["media_seconds"] = serde_json::json!(seconds);
        }
        if let Some(percent) = self.percent {
            metadata["media_percent"] = serde_json::json!(percent);
        }
    }
    fn plain(mark: Mark<T>) -> Self {
        Self {
            mark,
            seconds: None,
            percent: None,
            path: None,
            nested: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum BoxKind {
    #[default]
    Normal,
    Contents,
    Suppressed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct State {
    kind: BoxKind,
    invisible: bool,
    hidden_contents: bool,
}

/// 强制布局能为折叠内容产生矩形，但这些矩形不能参与查找、朗读和书签。
/// 索引只统计直接元素子节点，与 fl-tree 的路径编号一致。
pub(crate) struct ChildSlots {
    pub(crate) all: bool,
    summary: Option<usize>,
}

impl ChildSlots {
    pub(crate) fn includes(&self, index: usize) -> bool {
        self.all || self.summary == Some(index)
    }
}

impl State {
    fn slots(self, dom: &DomTree, id: NodeId, node: &BoxNode) -> ChildSlots {
        let closed = node.tag == "details"
            && dom.attr(id, "open").is_none()
            && self.kind != BoxKind::Contents;
        let shown = self.kind != BoxKind::Suppressed && !self.hidden_contents;
        ChildSlots {
            all: shown && !closed,
            summary: (shown && closed)
                .then(|| node.children.iter().position(|n| n.tag == "summary"))
                .flatten(),
        }
    }
}

/// display、visibility 与 content-visibility 独立作用。后代可覆盖继承的 visibility，
/// 但不能越过祖先的 display:none 或跳过内容的包含盒。只记录非默认状态。
#[derive(Debug, Default, Clone)]
pub(crate) struct States(HashMap<NodeId, State>);

impl States {
    pub(crate) fn record(
        &mut self,
        dom: &DomTree,
        id: NodeId,
        node: &BoxNode,
        style: Option<&ComputedStyle>,
    ) -> ChildSlots {
        let state = style.map_or_else(State::default, |s| State {
            kind: match s.display {
                Display::None => BoxKind::Suppressed,
                Display::Contents => BoxKind::Contents,
                _ => BoxKind::Normal,
            },
            invisible: s.visibility != Visibility::Visible,
            hidden_contents: s.hides_contents(),
        });
        if state != State::default() {
            self.0.insert(id, state);
        }
        state.slots(dom, id, node)
    }
}

/// 空的实体盒也有位置。只为定位将没有长度的轴投影到一个 CSS 像素，
/// 区分未建盒的占位矩形和实际位于 (0, 0) 的空锚点。绝不扩张字形或变换压平的轴。
pub(super) fn anchor_box(layout: &LayoutOutput, id: NodeId, node: &BoxNode) -> Option<Rect> {
    let mut r = node.rect;
    let before = layout.script_geometry.layout_rects.get(&id)?;
    if !node.fragments.is_empty() || (r.width > 0. && r.height > 0.) {
        return None;
    }
    if r.width == 0. && before.width == 0. {
        r.width = 1.;
    }
    if r.height == 0. && before.height == 0. {
        r.height = 1.;
    }
    (r.width > 0. && r.height > 0.).then_some(r)
}

/// 可达元素自身的落点。不可达的元素（未建盒、不可见或位于隐藏内容中）不登记。
#[derive(Clone, Copy)]
enum Landing<T> {
    At(Mark<T>),
    /// 空锚点或 display:contents，没有自己的盒，可以顺着正文找位置。
    Empty,
    /// 实体盒完全在页带外或被变换压平。元素本身没有落点，溢出到页内的自身文字仍可定位。
    Outside,
}

impl<T: Copy> Landing<T> {
    fn mark(self) -> Option<Mark<T>> {
        match self {
            Self::At(mark) => Some(mark),
            Self::Empty | Self::Outside => None,
        }
    }
}

pub(super) struct Fragments<T> {
    pub(super) clips: Option<Box<[fl_script::scroll_view::Context; 2]>>,
    names: HashMap<String, NodeId>,
    elements: HashMap<NodeId, Landing<T>>,
    hidden_contents: std::collections::HashSet<NodeId>,
    frames: HashMap<NodeId, fl_engine::transform3d::HitRegion>,
}

fn project<T>(
    origin: Origin,
    rects: &[Rect],
    position: &impl Fn(&Rect) -> Option<T>,
) -> Option<Mark<T>> {
    rects.iter().find_map(|rect| {
        Some(Mark {
            origin,
            location: position(rect)?,
        })
    })
}

impl<T: Copy> Fragments<T> {
    pub(super) fn build(
        dom: &DomTree,
        model: &Model,
        layout: &LayoutOutput,
        position: impl Fn(&Rect) -> Option<T>,
    ) -> Self {
        let ids: HashMap<_, _> = model
            .paths
            .iter()
            .map(|(&id, path)| (path.as_str(), id))
            .collect();
        let mut result = Self {
            clips: None,
            names: HashMap::new(),
            elements: HashMap::new(),
            hidden_contents: Default::default(),
            frames: layout
                .hit_map
                .regions()
                .iter()
                .filter(|r| r.embedded_view().is_some())
                .map(|r| (r.node, r.clone()))
                .collect(),
        };
        let mut named = Vec::new();
        let mut stack = vec![(&layout.layout_dump.root, true)];
        while let Some((node, ancestor)) = stack.pop() {
            let Some(&id) = ids.get(node.path.as_str()) else {
                continue;
            };
            if let Some(key) = dom
                .attr(id, "id")
                .or_else(|| dom.attr(id, "xml:id"))
                .filter(|s| !s.is_empty())
            {
                result.names.entry(key.to_owned()).or_insert(id);
            }
            if node.tag == "a" {
                if let Some(name) = dom.attr(id, "name").filter(|s| !s.is_empty()) {
                    named.push((name, id));
                }
            }
            let state = model
                .fragment_states
                .0
                .get(&id)
                .copied()
                .unwrap_or_default();
            let shown = ancestor && state.kind != BoxKind::Suppressed;
            let slots = state.slots(dom, id, node);
            if !slots.all {
                result.hidden_contents.insert(id);
            }
            stack.extend(
                node.children
                    .iter()
                    .enumerate()
                    .rev()
                    .map(|(i, child)| (child, shown && slots.includes(i))),
            );
            // visibility 与 display 不同，后代可以自行恢复 visible。
            if !shown || state.invisible {
                continue;
            }
            let mark = if state.kind == BoxKind::Contents {
                None
            } else {
                project(Origin::Box(id), node.fragment_rects(), &position).or_else(|| {
                    let rect = anchor_box(layout, id, node)?;
                    project(Origin::Box(id), &[rect], &position)
                })
            };
            // 只有空锚点和无盒容器可以顺着正文找位置。实体盒完全在页带外或被变换
            // 压平时，不能借用前后可见的字素伪造此目标的落点。
            let solid = || {
                state.kind == BoxKind::Normal
                    && (node
                        .fragment_rects()
                        .iter()
                        .any(|r| r.width > 0. && r.height > 0.)
                        || layout
                            .script_geometry
                            .layout_rects
                            .get(&id)
                            .is_some_and(|r| r.width > 0. && r.height > 0.))
            };
            let landing = match mark {
                Some(mark) => Landing::At(mark),
                None if solid() => Landing::Outside,
                None => Landing::Empty,
            };
            result.elements.insert(id, landing);
        }
        for (name, id) in named {
            result.names.entry(name.to_owned()).or_insert(id);
        }
        result
    }

    pub(super) fn locate(
        &self,
        dom: &DomTree,
        model: &Model,
        fragment: &str,
        position: impl Fn(&Rect) -> Option<T>,
    ) -> Result<Hit<T>, Error> {
        // 普通带面积的片段无需建立文字索引。
        let id = self.names.get(fragment).copied();
        if let Some(key) = id {
            if let Some(page) = self.elements.get(&key).ok_or(INVALID)?.mark() {
                return Ok(Hit::plain(page));
            }
        } else if !fragment.starts_with("epubcfi(") {
            return Err(INVALID);
        }
        let source = Source::new(dom);
        if let Some(key) = id {
            let point = source.element(key, Bias::Auto);
            return self.local(&source, model, point, position);
        }
        let reference = syntax::parse(fragment)?;
        let (hit, first) = self.resolve_path(
            &source,
            model,
            &reference.start,
            &reference.start.via,
            &position,
        )?;
        if let Some(end) = reference.end {
            let (_, last) = self.resolve_path(&source, model, &end, &end.via, &position)?;
            if !first.precedes(&last) {
                return Err(INVALID);
            }
        }
        Ok(hit)
    }

    fn local(
        &self,
        source: &Source<'_>,
        model: &Model,
        point: Point,
        position: impl Fn(&Rect) -> Option<T>,
    ) -> Result<Hit<T>, Error> {
        let landing = *self.elements.get(&point.owner).ok_or(INVALID)?;
        let direct = landing.mark();
        if let Destination::Media { seconds, percent } = point.dest {
            let mark = direct.ok_or(INVALID)?;
            return Ok(Hit {
                mark,
                path: Some(model.paths.get(&point.owner).ok_or(INVALID)?.clone()),
                nested: None,
                seconds,
                percent,
            });
        }
        if point.dest == Destination::Element && point.bias != Bias::Before {
            if let Some(page) = direct {
                return Ok(Hit::plain(page));
            }
        }
        // 盒在页外时只有文本偏移可以落在自身的可见字素上，不借用其他元素的内容。
        let own = match landing {
            Landing::Outside if point.dest == Destination::Text => Some(point.owner),
            Landing::Outside => return Err(INVALID),
            _ => None,
        };
        if self.hidden_contents.contains(&point.owner) && point.dest != Destination::Element {
            return Err(INVALID);
        }
        let mut marks = Markers::new(point.key);
        self.collect(source, model, &mut marks, own, position);
        let mark = marks.choose(point.bias).unwrap_or(direct).ok_or(INVALID)?;
        Ok(Hit::plain(mark))
    }

    /// 收集候选落点。`own` 有值时只取直接属于该元素的字素。
    fn collect(
        &self,
        source: &Source<'_>,
        model: &Model,
        marks: &mut Markers<Option<Mark<T>>>,
        own: Option<NodeId>,
        position: impl Fn(&Rect) -> Option<T>,
    ) {
        let dom = source.dom;
        let ids: HashMap<_, _> = model
            .paths
            .iter()
            .map(|(&id, path)| (path.as_str(), id))
            .collect();
        let body = model
            .body
            .spans
            .iter()
            .enumerate()
            .map(|(i, s)| (Origin::Body(i), s, &model.body));
        let ruby = model
            .ruby
            .spans
            .iter()
            .enumerate()
            .map(|(i, s)| (Origin::Ruby(i), s, &model.ruby));
        for (origin, span, track) in body.chain(ruby) {
            let Some(&id) = ids.get(span.source.path.as_str()) else {
                continue;
            };
            let Some(&text) = dom.node(id).children.get(span.source.node_index as usize) else {
                continue;
            };
            if own.is_some_and(|owner| owner != id) {
                continue;
            }
            if !self.elements.contains_key(&id) || self.hidden_contents.contains(&id) {
                continue;
            }
            let rects = track.reading_rects(span);
            let pos = source.key(text, span.source.offset as usize);
            let visible = project(origin, rects, &|r| {
                let Some(clips) = &self.clips else {
                    return position(r);
                };
                let mut part = crate::reveal::bounds(r);
                for clip in clips.iter() {
                    part = clip.within_ancestors(&span.source.path, part, clip.viewport.offset)?;
                }
                position(&Rect {
                    x: part.x,
                    y: part.y,
                    width: part.width,
                    height: part.height,
                })
            });
            if visible.is_some() {
                marks.add(pos, span.range.len(), visible);
            } else if pos.0 == marks.needle.0
                && self.clips.is_some()
                && project(origin, rects, &position).is_some()
            {
                // 目标文本原本落在页内却被裁掉。保留源序占位，避免借用邻字或元素盒。
                marks.add(pos, span.range.len(), None);
            }
        }
        // 相邻内容可能只有图，没有字素。不能把包含块本身误当成空锚点前的一段内容。
        if own.is_some() {
            return;
        }
        for (&id, &n) in &self.elements {
            if let Some(page) = n.mark() {
                if matches!(
                    dom.tag_name(id),
                    Some(
                        "img"
                            | "video"
                            | "audio"
                            | "object"
                            | "iframe"
                            | "hr"
                            | "br"
                            | "input"
                            | "canvas"
                            | "svg"
                    )
                ) {
                    marks.add(source.key(id, 0), 0, Some(page));
                }
            }
        }
    }
}

/// 从内向外记录经过的各文档源序。比较时从最外层开始；不同框架的节点号不能相互比较。
struct Order {
    keys: Vec<Key>,
    dest: Destination,
}

impl Order {
    fn precedes(&self, end: &Self) -> bool {
        let start = self;
        match (start.dest, end.dest) {
            (
                Destination::Media {
                    seconds: s,
                    percent: p,
                },
                Destination::Media {
                    seconds: t,
                    percent: q,
                },
            ) => {
                start.keys == end.keys
                    && s.is_some() == t.is_some()
                    && p.is_some() == q.is_some()
                    && (s, p.map(|[x, y]| [y, x])) <= (t, q.map(|[x, y]| [y, x]))
            }
            (Destination::Media { .. }, _) | (_, Destination::Media { .. }) => false,
            _ => start.keys.iter().rev().cmp(end.keys.iter().rev()).is_le(),
        }
    }
}

struct Markers<T> {
    needle: Key,
    before: Option<(Key, T)>,
    after: Option<(Key, T)>,
    inside: Option<T>,
}

impl<T: Copy> Markers<T> {
    fn new(needle: Key) -> Self {
        Self {
            needle,
            before: None,
            after: None,
            inside: None,
        }
    }

    fn add(&mut self, key: Key, len: usize, mark: T) {
        let needle = self.needle;
        if key < needle {
            if key.0 == needle.0 && needle.1 - key.1 < len {
                self.inside = Some(mark);
            }
            if self.before.is_none_or(|(k, _)| key > k) {
                self.before = Some((key, mark));
            }
        } else if self.after.is_none_or(|(k, _)| key < k) {
            self.after = Some((key, mark));
        }
    }

    fn choose(&self, bias: Bias) -> Option<T> {
        let nearest = if bias == Bias::Before {
            self.before.or(self.after)
        } else {
            self.after.or(self.before)
        };
        self.inside.or_else(|| nearest.map(|(_, mark)| mark))
    }
}
