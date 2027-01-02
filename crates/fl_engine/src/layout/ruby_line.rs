//! 横排注音行与分栏定位。
use super::*;

/// 含注音行按视觉顺序排列的一个单元：连续的正文、一个非文字项或行尾断字符。
struct RubyLineUnit {
    items: std::ops::Range<usize>,
    rtl: bool,
    /// 正文与制表符的整形结果，下标相对 `items.start`。
    run: Option<RubyRun>,
    hyphen: Option<(NodeId, Vec<crate::text::ShapedRun>)>,
}

impl RubyLineUnit {
    fn hyphen(hyphen: (NodeId, Vec<crate::text::ShapedRun>)) -> Self {
        Self {
            items: 0..0,
            rtl: false,
            run: None,
            hyphen: Some(hyphen),
        }
    }
}

impl<'a> LayoutContext<'a> {
    /// 注音行的正文、控制项、原子盒与柱共用普通行的祖先边框计算。柱自身
    /// 的几何由基文和注音决定，挂在柱项上的边属于包裹它的行内祖先。
    #[allow(clippy::too_many_arguments)]
    fn record_ruby_line_edges(
        &self,
        bounds: &mut BTreeMap<NodeId, Rect>,
        fragments: &mut Option<client_rects::LineFragments>,
        item: &InlineItem,
        container: NodeId,
        range: [f64; 2],
        geom: LineGeom,
    ) {
        if item.edges.is_empty() {
            return;
        }
        let owner = if matches!(item.payload, InlinePayload::RubyColumn { .. }) {
            self.box_parent(item.owner_elem).unwrap_or(container)
        } else {
            item.owner_elem
        };
        let mut boxes = BTreeMap::new();
        self.record_inline_ancestors(&mut boxes, owner, container, range, geom, &item.edges);
        for (id, rect) in boxes {
            record_inline_bound(bounds, id, rect);
            if let Some(frags) = fragments {
                frags.widen_box(id, rect);
            }
        }
    }

    /// 排布包含 `<ruby>` 列的水平行（依次处理普通文本片段、原子盒、盒边与 Ruby 列，支持 overhang 与连字符）。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn place_single_line_with_ruby(
        &mut self,
        line_items: &[InlineItem],
        para: ParagraphContext<'_>,
        next_item: Option<&InlineItem>,
        container_id: NodeId,
        container_style: &ComputedStyle,
        origin_x: f64,
        geom: LineGeom,
        max_width: f64,
        is_last_line: bool,
        trim_start: bool,
        hyphen_owner: Option<NodeId>,
        inline_elem_bounds: &mut BTreeMap<NodeId, Rect>,
    ) -> (f64, f64) {
        // 复合柱参与整行调整，柱内字形和注音仍在各自的轨道上独立对齐。
        let exact =
            crate::glyph_metrics::backend() == crate::glyph_metrics::GlyphMetricsBackend::Exact;
        let has_edges = line_items.iter().any(|item| !item.edges.is_empty());
        let order = (exact || has_edges)
            .then(|| self.line_visual_runs(line_items, Some(para), container_id, container_style));
        let relocated = order
            .as_ref()
            .filter(|_| has_edges)
            .and_then(|order| self.edges_at_visual_extremes(line_items, order, container_id));
        let line_items = relocated.as_deref().unwrap_or(line_items);
        // 归档后端按逻辑顺序摆放整行，柱间文字各自解双向。
        let order = order.filter(|_| exact);
        let hyphen_rtl = order.as_ref().is_some_and(|order| {
            order.rtl_at(line_items.iter().rposition(|it| !it.is_forced_break()))
        });
        let tab_distances = self.line_tab_distances(line_items, para, trim_start);
        // 断字片段由断点决定。空连字符串没有字形，仍需向两侧范围暴露零宽矩形；
        // 未找到字体的非空串不能据此伪造片段（与普通横排行保持一致）。
        let hyphen = hyphen_owner
            .map(|owner| (owner, self.shaped_hyphen(owner, hyphen_rtl)))
            .filter(|(owner, runs)| {
                !runs.is_empty() || self.hyphen_text(self.style(*owner)).0.is_empty()
            });
        let has_hyphen_glyph = hyphen.as_ref().is_some_and(|(_, runs)| !runs.is_empty());
        let hyphen_width = hyphen.as_ref().map_or(0., |(_, runs)| {
            ceil_layout_unit(runs.iter().map(|r| r.total_advance).sum::<f64>())
        });
        let compress_end =
            exact && self.end_trim(line_items, para, None, max_width, false, trim_start);
        let mut units =
            self.ruby_line_units(line_items, para, order.as_ref(), trim_start, compress_end);
        // 对齐用的行宽取自将要绘制的同一批字形，不另行测量。
        let mut line_width = hyphen_width
            + if exact {
                self.ruby_line_width(line_items, para, &units, &tab_distances)
            } else {
                self.measure_line_inline_size_at(line_items, false, para, trim_start)
            };
        let (first, end, body_start, body_end) = if exact {
            self.horizontal_hanging(
                container_id,
                container_style,
                line_items,
                para,
                origin_x,
                max_width,
                line_width,
                is_last_line,
                trim_start,
                hyphen.is_some(),
                |i| {
                    units
                        .iter()
                        .find(|unit| unit.items.contains(&i))
                        .and_then(|unit| unit.run.as_ref()?.advances.get(i - unit.items.start))
                        .copied()
                        .unwrap_or(0.)
                },
            )
        } else {
            (0., 0., 0, line_items.len())
        };
        line_width = (line_width - first - end).max(0.);
        let align = if exact && is_last_line {
            container_style
                .text_align_last
                .unwrap_or(container_style.text_align)
        } else {
            container_style.text_align
        };
        let justify = exact
            && align == TextAlign::Justify
            && (!is_last_line || container_style.text_align_last.is_some());
        let has_room = justify && max_width.is_finite() && max_width > line_width;
        let spacing = self
            .compression_plan(line_items, container_style, line_width - max_width)
            .unwrap_or_else(|| {
                let slots = if has_room {
                    self.body_slots(line_items, body_start, body_end, has_hyphen_glyph)
                } else {
                    Vec::new()
                };
                cjk_spacing_layout::spread_justification(
                    &slots,
                    max_width - line_width,
                    line_items.len(),
                    container_style.font_size,
                    &|i| i,
                )
            });
        if let Some(hyphen) = hyphen {
            // 断字符在断开处所在视觉段的行尾侧，与普通行一致。
            let last = line_items.iter().rposition(|it| !it.is_forced_break());
            let at = last
                .filter(|_| exact)
                .and_then(|last| units.iter().position(|unit| unit.items.contains(&last)))
                .map_or(units.len(), |at| at + usize::from(!hyphen_rtl));
            units.insert(at, RubyLineUnit::hyphen(hyphen));
        }
        let spacing = match &order {
            Some(order) => order.physical_spacing(&spacing),
            None => spacing,
        };
        // 行内盒被双向重排隔开时，每个视觉段各是一个盒片段。
        let mut fragments = order
            .as_ref()
            .filter(|order| order.runs.len() > 1)
            .map(|_| client_rects::LineFragments::default());
        self.last_line_hung_inline = first + end;
        let line_width = line_width + spacing.iter().map(|(a, b)| a + b).sum::<f64>();
        let align = alignment_after_justification(container_style, align, max_width, line_width);
        let start_x = compute_horizontal_start_x(
            origin_x,
            max_width,
            line_width,
            align,
            container_style.direction,
        ) - if container_style.direction == Direction::Rtl {
            end
        } else {
            first
        };

        // 先记方向再摆放：记录会清除旧的合字标记，摆放时重新记下。
        if let Some(order) = &order {
            self.record_caret_runs(line_items, order);
        }
        let mut cursor_x = start_x;
        let mut hyphen_rect = None;
        for unit in units {
            let RubyLineUnit {
                items,
                rtl,
                run,
                hyphen,
            } = unit;
            if let Some((owner, runs)) = hyphen {
                let (end_x, rect) = self.paint_ruby_line_hyphen(
                    line_items,
                    container_id,
                    owner,
                    runs,
                    cursor_x,
                    geom,
                    inline_elem_bounds,
                    &mut fragments,
                );
                hyphen_rect = Some(rect);
                cursor_x = end_x;
                continue;
            }
            let i = items.start;
            let slice = &line_items[items.clone()];
            if let Some(mut run) = run {
                // RTL 段从逻辑末项开始摆放。
                let slots: Vec<usize> = if rtl {
                    (0..slice.len()).rev().collect()
                } else {
                    (0..slice.len()).collect()
                };
                let (left, right) = (slots[0], slots[slots.len() - 1]);
                let is_tab = tab_stops::is_preserved_tab(&slice[0]);
                if is_tab {
                    // 制表符独立成项，按制表位前进，不绘制字形。
                    run.advances = vec![ceil_layout_unit(tab_distances[i])];
                }
                // 盒边改变相邻正文的起笔位置，必须在这一处推进，不能等到整段文字排完才合计。
                cursor_x += slice[left].edge_width(3);
                if !is_tab {
                    for (k, &slot) in slots.iter().enumerate() {
                        let (before, after) = spacing[i + slot];
                        if k == 0 {
                            cursor_x += before;
                        } else {
                            run.advances[slots[k - 1]] += before;
                        }
                        run.advances[slot] += after;
                    }
                }
                let line_top = (!is_tab).then_some(geom.top);
                let (end, origins) = self.place_ruby_run_on_line(
                    slice,
                    &run,
                    cursor_x,
                    geom.baseline,
                    line_top,
                    false,
                    inline_elem_bounds,
                    &mut fragments,
                );
                if !is_tab {
                    self.paint_ruby_emphasis(slice, &run, &origins, geom.baseline, false, 0.0, 0.0);
                }
                for (k, item) in slice
                    .iter()
                    .enumerate()
                    .filter(|(_, it)| !it.edges.is_empty())
                {
                    let x = origins[k];
                    self.record_ruby_line_edges(
                        inline_elem_bounds,
                        &mut fragments,
                        item,
                        container_id,
                        [x, x + run.advances[k]],
                        geom,
                    );
                }
                cursor_x = ceil_layout_unit(end) + slice[right].edge_width(1);
                continue;
            }
            // 非文字项各占一个视觉槽，其祖先盒链决定行内盒片段是否连续。
            if let Some(frags) = &mut fragments {
                let owner = match line_items[i].payload {
                    // 同一 `<ruby>` 的各柱相接，合成一个盒片段。
                    InlinePayload::RubyColumn { ruby_elem, .. } => ruby_elem,
                    _ => line_items[i].owner_elem,
                };
                frags.enter_slot(&self.inline_chain(owner, container_id), false);
            }
            match &line_items[i].payload {
                InlinePayload::RubyColumn { .. } => {
                    cursor_x += line_items[i].edge_width(3) + spacing[i].0;
                    let mut m = self.measure_ruby_column(line_items, i, false, para.after);
                    if rtl {
                        // 探出量按逻辑首尾求得，RTL 段的首端在右。
                        std::mem::swap(&mut m.start_overhang, &mut m.end_overhang);
                    }
                    let metrics = self.resolve_font_metrics(self.style(line_items[i].owner_elem));
                    let mut column = BTreeMap::new();
                    self.place_ruby_column_horizontal(
                        &line_items[i],
                        &m,
                        cursor_x,
                        geom,
                        metrics,
                        &mut column,
                    );
                    for (id, rect) in column {
                        record_inline_bound(inline_elem_bounds, id, rect);
                        if let Some(frags) = &mut fragments {
                            frags.record_box(id, rect);
                        }
                    }
                    let item = &line_items[i];
                    self.record_ruby_line_edges(
                        inline_elem_bounds,
                        &mut fragments,
                        item,
                        container_id,
                        [cursor_x, cursor_x + m.advance],
                        geom,
                    );
                    cursor_x =
                        snap_layout_unit(cursor_x + m.advance + item.edge_width(1) + spacing[i].1);
                }
                InlinePayload::ListMarker { width } => {
                    cursor_x = snap_layout_unit(cursor_x + *width);
                }
                InlinePayload::ForcedBreak { .. } => {
                    let item = &line_items[i];
                    cursor_x += item.edge_width(3);
                    self.place_horizontal_break(
                        line_items,
                        i,
                        container_id,
                        container_style,
                        geom,
                        cursor_x,
                    );
                    self.record_ruby_line_edges(
                        inline_elem_bounds,
                        &mut fragments,
                        item,
                        container_id,
                        [cursor_x; 2],
                        geom,
                    );
                    cursor_x += item.edge_width(1);
                }
                InlinePayload::Atomic { elem_id } => {
                    cursor_x += line_items[i].edge_width(3) + spacing[i].0;
                    if let Some(atom) = self.placing_atomic(elem_id) {
                        let s = self.style(*elem_id);
                        let m = self.resolved_margin(*elem_id);
                        let item_x = cursor_x + m[3];
                        let item_y = if s.align_top {
                            geom.top + m[0]
                        } else if s.align_bottom {
                            geom.bottom - atom.margin_height + m[0]
                        } else {
                            let owner = self.dom.node(*elem_id).parent.unwrap_or(container_id);
                            let shift = self.inline_shift(owner, container_id, None);
                            geom.baseline - atom.baseline - shift + m[0]
                        };
                        if let Some(&r) = self.box_rects.get(elem_id) {
                            let dx = item_x - r.x;
                            let dy = item_y - r.y;
                            if dx.abs() > 1e-9 || dy.abs() > 1e-9 {
                                self.shift_atomic(*elem_id, dx, dy);
                            }
                        }
                        let item = &line_items[i];
                        self.record_ruby_line_edges(
                            inline_elem_bounds,
                            &mut fragments,
                            item,
                            container_id,
                            [cursor_x, cursor_x + atom.margin_width],
                            geom,
                        );
                        cursor_x = snap_layout_unit(
                            cursor_x
                                + atom.margin_width
                                + line_items[i].edge_width(1)
                                + spacing[i].1,
                        );
                    }
                }
                InlinePayload::Text { .. }
                | InlinePayload::WordBreakOpportunity { .. }
                | InlinePayload::TextCombine { .. } => {}
            }
        }
        // 断点前后两个字素簇的 `Range.getClientRects()` 都包含断字符。它排在字素自身的矩形之后，
        // 与摆放的先后无关（与普通横排行 `place_single_line` 保持一致）。
        if let Some(rect) = hyphen_rect {
            for it in [line_items.last(), next_item].into_iter().flatten() {
                if let InlinePayload::Text {
                    text_node_id,
                    cluster_idx,
                    ..
                } = it.payload
                {
                    if let Some(tc) = self.text_clusters.get_mut(&text_node_id) {
                        tc.rects[cluster_idx].push(rect);
                    }
                }
            }
        }
        if let Some(frags) = fragments {
            self.ruby_fragments
                .extend(frags.boxes.into_iter().filter(|(_, parts)| parts.len() > 1));
        }
        (start_x, cursor_x)
    }

    /// 含注音行的断字符：绘制字形、登记外层行内祖先边界，并返回其右端与命中矩形。
    #[allow(clippy::too_many_arguments)]
    fn paint_ruby_line_hyphen(
        &mut self,
        line_items: &[InlineItem],
        container_id: NodeId,
        owner: NodeId,
        runs: Vec<crate::text::ShapedRun>,
        cursor_x: f64,
        geom: LineGeom,
        inline_elem_bounds: &mut BTreeMap<NodeId, Rect>,
        fragments: &mut Option<client_rects::LineFragments>,
    ) -> (f64, Rect) {
        let total_advance: f64 = runs.iter().map(|r| r.total_advance).sum();
        let w = ceil_layout_unit(total_advance);
        let style = self.style(owner).clone();
        let m = self.resolve_font_metrics(&style);
        let baseline_y =
            snap_layout_unit(geom.baseline - self.inline_shift(owner, container_id, Some(geom)));
        let paint_owner = line_items.last().map_or(owner, InlineItem::paint_owner);
        let paint_start = self.display_items.len();
        let mut pen = cursor_x;
        for run in runs {
            let mut glyphs = Vec::with_capacity(run.glyphs.len());
            for g in &run.glyphs {
                glyphs.push(PositionedGlyph {
                    glyph_id: g.glyph_id,
                    x: pen + g.x_offset,
                    y: baseline_y - g.y_offset,
                    x_advance: g.x_advance,
                    y_advance: g.y_advance,
                });
                pen += g.inline_advance(false);
            }
            if !glyphs.is_empty() {
                let eff_size = self.subrun_effective_font_size(&style, &run.font_family);
                let linear = self.glyph_transform(&style, &run.font_family, IDENTITY);
                self.display_items.push_linear(
                    paint_owner,
                    linear,
                    DisplayItem::GlyphRun {
                        font_family: run.font_family,
                        font_size: eff_size,
                        font_weight: style.font_weight,
                        color: style.glyph_color(),
                        baseline_y,
                        glyphs,
                        source: style.glyph_paint().source,
                    },
                );
            }
        }
        if self.display_items.len() > paint_start {
            let offset = self.horizontal_paint_offset(owner, container_id, geom, baseline_y);
            self.display_items.record_horizontal(paint_start, offset);
        }
        let rect = Rect {
            x: snap_layout_unit(cursor_x),
            y: snap_layout_unit(baseline_y - m.ascent),
            width: snap_layout_unit(total_advance),
            height: snap_layout_unit(m.ascent + m.descent),
        };
        if let Some(frags) = fragments.as_mut() {
            frags.enter_slot(&self.inline_chain(owner, container_id), false);
        }
        let mut boxes = BTreeMap::new();
        self.record_inline_ancestors(
            &mut boxes,
            owner,
            container_id,
            [cursor_x, cursor_x + w],
            geom,
            &[],
        );
        for (id, part) in boxes {
            record_inline_bound(inline_elem_bounds, id, part);
            if let Some(frags) = fragments.as_mut() {
                frags.record_box(id, part);
            }
        }
        (ceil_layout_unit(cursor_x + total_advance), rect)
    }

    /// 把一行拆成按视觉顺序排列的单元。`order` 为 `None`（归档后端）时沿用逻辑顺序，
    /// 每段文字单独解双向。
    fn ruby_line_units(
        &self,
        items: &[InlineItem],
        para: ParagraphContext<'_>,
        order: Option<&LineVisualOrder>,
        trim_start: bool,
        compress_end: bool,
    ) -> Vec<RubyLineUnit> {
        let whole = LineVisualOrder {
            runs: vec![LineVisualRun {
                rtl: false,
                items: (0..items.len()).collect(),
            }],
            has_rtl: false,
        };
        let mut units = Vec::new();
        for run in &order.unwrap_or(&whole).runs {
            let from = units.len();
            // 盒边两侧分开整形。边按物理左右记录，RTL 段内逻辑前一项在右。
            let (end_side, start_side) = if run.rtl { (3, 1) } else { (1, 3) };
            let joined = |&a: &usize, &b: &usize| {
                a + 1 == b
                    && items[a].is_shape_text()
                    && items[b].is_shape_text()
                    && !tab_stops::is_preserved_tab(&items[a])
                    && !tab_stops::is_preserved_tab(&items[b])
                    && items[a].edge_width(end_side) == 0.
                    && items[b].edge_width(start_side) == 0.
            };
            for group in run.items.chunk_by(joined) {
                let range = group[0]..group[group.len() - 1] + 1;
                let slice = &items[range.clone()];
                let shaped = slice[0].is_shape_text().then(|| {
                    if tab_stops::is_preserved_tab(&slice[0]) {
                        RubyRun::default()
                    } else if order.is_some() {
                        self.shape_ruby_line_run(
                            items,
                            range.clone(),
                            run.rtl,
                            para,
                            trim_start,
                            compress_end,
                        )
                    } else {
                        self.shape_ruby_run_with_trim(slice, false, trim_start && range.start == 0)
                    }
                });
                units.push(RubyLineUnit {
                    items: range,
                    rtl: run.rtl,
                    run: shaped,
                    hyphen: None,
                });
            }
            if run.rtl {
                units[from..].reverse();
            }
        }
        units
    }

    /// 各单元的自然行宽，与摆放时的取整一致。
    fn ruby_line_width(
        &self,
        items: &[InlineItem],
        para: ParagraphContext<'_>,
        units: &[RubyLineUnit],
        tab_distances: &[f64],
    ) -> f64 {
        let mut width = 0.;
        for unit in units {
            let i = unit.items.start;
            for item in &items[unit.items.clone()] {
                width += item.edge_width(3) + item.edge_width(1);
            }
            if tab_stops::is_preserved_tab(&items[i]) {
                width += ceil_layout_unit(tab_distances[i]);
            } else if let Some(run) = &unit.run {
                let mut pen = 0.;
                let mut previous = None;
                for slot in 0..run.advances.len() {
                    let at = run.slot_item(slot);
                    let owner = items[i + at].paint_owner();
                    if previous.is_some_and(|last| last != owner) {
                        pen = ceil_layout_unit(pen);
                    }
                    previous = Some(owner);
                    pen += run.advances[at];
                }
                width += ceil_layout_unit(pen);
            } else {
                width += match &items[i].payload {
                    InlinePayload::RubyColumn { .. } => {
                        self.measure_ruby_column(items, i, false, para.after)
                            .advance
                    }
                    InlinePayload::Atomic { elem_id } => {
                        self.line_atomic(elem_id).map_or(0., |a| a.margin_width)
                    }
                    InlinePayload::ListMarker { width } => *width,
                    _ => 0.,
                };
            }
        }
        width
    }

    /// `<ruby>` 在本柱内的行内起点与尺寸（`cursor` 为扣除探出前的柱起点）。
    ///
    /// Blink 只在需要时为行内盒生成盒片段；被裁剪（culled）的行内盒的 `getClientRects`
    /// 是其后代片段的并集，注音不在其中，于是取基文片段（含均分内缩、探出后的位置）。
    /// 有盒片段时，起止由首尾 `RubyLinePlaceholder` 的探出边距决定，即扣除首尾探出量。
    pub(super) fn ruby_inline_span(
        &self,
        ruby: NodeId,
        cursor: f64,
        m: &MeasuredRuby,
    ) -> (f64, f64) {
        if m.base.advances.is_empty() || self.inline_has_box_fragment(ruby) {
            (cursor, m.advance)
        } else {
            (
                cursor - m.start_overhang,
                m.base.advances.iter().sum::<f64>(),
            )
        }
    }

    /// 行内盒（`<ruby>` 与包着它的 `<span>` 等）是否生成自己的盒片段，对齐 Blink
    /// `LayoutInline::ComputeInitialShouldCreateBoxFragment` 与
    /// `InlineItemsBuilder::BoxInfo::ShouldCreateBoxFragmentForChild`：自身有背景、边框、
    /// 内外边距或定位 / 变换时生成；子行内盒（`rt`、`rb`、`ruby` 等）有外边距、`vertical-align`
    /// 不是 `baseline`、或字体高度（主字体 ascent + descent）与父盒不同时，父盒同样生成；
    /// 直接含原子行内盒时也生成。默认样式下 `rt` 是 50% 字号，字体高度不同，所以 ruby 通常
    /// 都有盒片段；`rt { font-size: 100% }` 且字体相同的 ruby 被裁剪。
    pub(super) fn inline_has_box_fragment(&self, elem: NodeId) -> bool {
        let style = self.style(elem);
        let any = |v: &[f64; 4]| v.iter().any(|x| *x != 0.0);
        if style.background_color[3] != 0
            || any(&style.border_width)
            || any(&style.padding)
            || any(&style.margin)
            || style.position != crate::style::Position::Static
            || !style.transforms.is_empty()
        {
            return true;
        }
        let height = |s: &ComputedStyle| {
            let metrics = self.resolve_font_metrics(s);
            (metrics.ascent, metrics.descent)
        };
        let own = height(style);
        self.dom.node(elem).children.iter().any(|&child| {
            if self.dom.tag_name(child).is_none() || self.is_out_of_flow(child) {
                return false;
            }
            let cs = self.style(child);
            match cs.display {
                Display::None | Display::Contents => false,
                Display::Inline | Display::Ruby | Display::RubyText
                    if !crate::images::is_replaced(self.dom.tag_name(child)) =>
                {
                    let shifted = cs.baseline_shift != 0.0
                        || cs.align_middle
                        || cs.align_top
                        || cs.align_bottom
                        || cs.align_text_bottom;
                    any(&cs.margin) || shifted || height(cs) != own
                }
                _ => true,
            }
        })
    }

    /// 把 ruby 柱登记到外层行内盒，向上到最近的非行内祖先为止。
    ///
    /// 有盒片段的祖先取自身字体高度、行内跨度同 `rect`（`<ruby>` 的矩形）。被裁剪的祖先按
    /// Blink `LayoutInline::QuadsForSelfInternal` 取其后代片段的并集
    /// （`InlineCursor::CulledInlineTraversal`）：子行内盒有盒片段时取该片段，被裁剪时再下探到
    /// 孙辈，所以被裁剪的 ruby 的注音片段也在其中。只有 `<ruby>` 自己排除子 `<rt>`
    /// （`IsInChildRubyText`），`descendants` 为这一层的后代片段并集。
    pub(super) fn record_ruby_ancestors(
        &self,
        owner: NodeId,
        rect: Rect,
        descendants: Rect,
        baseline: Option<f64>,
        bounds: &mut BTreeMap<NodeId, Rect>,
    ) {
        let mut contribution = descendants;
        let mut node = Some(owner);
        while let Some(id) = node {
            match self.style(id).display {
                Display::Inline => {
                    if self.inline_has_box_fragment(id) {
                        contribution = if let Some(y) = baseline {
                            let metrics = self.resolve_font_metrics(self.style(id));
                            Rect {
                                y: y - metrics.ascent,
                                height: metrics.line_height_normal,
                                ..rect
                            }
                        } else {
                            rect
                        };
                    }
                    record_inline_bound(bounds, id, contribution);
                }
                Display::Contents => {}
                _ => break,
            }
            node = self.dom.node(id).parent;
        }
    }

    /// 横排以字母基线、竖排以中央基线为原点。首字形的内缩不应改变首字素的选择范围。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn place_ruby_run(
        &mut self,
        items: &[InlineItem],
        run: &RubyRun,
        start: f64,
        baseline: f64,
        vertical: bool,
        bounds: &mut BTreeMap<NodeId, Rect>,
    ) -> f64 {
        self.place_ruby_run_with_origins(items, run, start, baseline, vertical, bounds)
            .0
    }

    /// 同 [`Self::place_ruby_run`]，同时返回各字素簇实际字形起笔原点，供基文着重号精确定位。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn place_ruby_run_with_origins(
        &mut self,
        items: &[InlineItem],
        run: &RubyRun,
        start: f64,
        baseline: f64,
        vertical: bool,
        bounds: &mut BTreeMap<NodeId, Rect>,
    ) -> (f64, Vec<f64>) {
        self.place_ruby_track(items, run, start, baseline, None, vertical, bounds)
    }

    /// 判断行内项所属元素是否位于注音轨道（`<rt>` / `<rtc>`）内部。
    fn in_ruby_text(&self, elem: NodeId) -> bool {
        let mut cur = Some(elem);
        while let Some(id) = cur {
            let style = self.style(id);
            if style.display == Display::RubyText || self.dom.tag_name(id) == Some("rtc") {
                return true;
            }
            if !matches!(style.display, Display::Inline | Display::Contents) {
                break;
            }
            cur = self.dom.node(id).parent;
        }
        false
    }

    /// 独立求解双向的一条轨：自行记录光标方向，并保留被重排隔开的行内盒片段。
    #[allow(clippy::too_many_arguments)]
    fn place_ruby_track(
        &mut self,
        items: &[InlineItem],
        run: &RubyRun,
        start: f64,
        baseline: f64,
        line_top: Option<f64>,
        vertical: bool,
        bounds: &mut BTreeMap<NodeId, Rect>,
    ) -> (f64, Vec<f64>) {
        if let Some(visual) = &run.visual {
            self.record_caret_runs(items, &visual.order);
        }
        let mut fragments = run
            .visual
            .as_ref()
            .map(|_| client_rects::LineFragments::default());
        let placed = self.place_ruby_run_on_line(
            items,
            run,
            start,
            baseline,
            line_top,
            vertical,
            bounds,
            &mut fragments,
        );
        if let Some(frags) = fragments {
            self.ruby_fragments
                .extend(frags.boxes.into_iter().filter(|(_, parts)| parts.len() > 1));
        }
        placed
    }

    #[allow(clippy::too_many_arguments)]
    fn place_ruby_run_on_line(
        &mut self,
        items: &[InlineItem],
        run: &RubyRun,
        start: f64,
        baseline: f64,
        line_top: Option<f64>,
        vertical: bool,
        bounds: &mut BTreeMap<NodeId, Rect>,
        fragments: &mut Option<client_rects::LineFragments>,
    ) -> (f64, Vec<f64>) {
        let mut pen = start;
        for (i, group) in &run.ligatures {
            self.record_ligature(items, &run.shaped[*i].0, group.clone());
        }
        let mut origins = vec![0.; run.advances.len()];
        let mut previous_owner = None;
        for slot in 0..run.advances.len() {
            let i = run.slot_item(slot);
            let it = &items[i];
            // 沿视觉顺序摆放，字形、DOM 和断点继续用逻辑下标。
            let owner = it.paint_owner();
            if !vertical && previous_owner.is_some_and(|last| last != owner) {
                pen = ceil_layout_unit(pen);
            }
            previous_owner = Some(owner);
            origins[i] = pen + if slot == 0 { run.inset } else { 0. };
            let a = floor_layout_unit(pen);
            pen += run.advances[i];
            let width = ceil_layout_unit(pen) - a;
            if let InlinePayload::Atomic { elem_id } = it.payload {
                // 基文 / 注音轨里的原子盒：首项的对齐内缩在盒前（Blink `ApplyLeftAndRightExpansion`），
                // 横排以外边距盒基线对齐基文基线，竖排按列主基线（central / alphabetic）对齐块轴位置、
                // 沿行内轴落在 `origins[i]` 处；所属行内盒按字体高度覆盖该项的行内跨度。
                if let Some(atom) = self.placing_atomic(&elem_id) {
                    if vertical {
                        if let Some(&r) = self.box_rects.get(&elem_id) {
                            let margin = self.resolved_margin(elem_id);
                            let owner_style = self.style(it.owner_elem);
                            let over_is_right =
                                crate::writing_modes::sideways_over_is_right(owner_style);
                            let in_annotation = self.in_ruby_text(it.owner_elem);
                            let alphabetic = (!in_annotation)
                                .then_some(self.vertical_alphabetic_baseline)
                                .flatten();
                            let desired_x = match alphabetic {
                                None => {
                                    let over = self.vertical_atomic_over(
                                        elem_id,
                                        atom.margin_width,
                                        owner_style.writing_mode,
                                    );
                                    baseline + over - atom.margin_width + margin[3]
                                }
                                Some(ab) if over_is_right => ab + margin[3],
                                Some(ab) => ab - atom.margin_width + margin[3],
                            };
                            let desired_y = origins[i] + margin[0];
                            self.shift_atomic(elem_id, desired_x - r.x, desired_y - r.y);
                        }
                        let metrics = self.resolve_font_metrics(self.style(it.owner_elem));
                        let height = metrics.line_height_normal;
                        let rect = Rect {
                            x: baseline - height / 2.0,
                            y: a,
                            width: height,
                            height: width,
                        };
                        self.ruby_slot(it.owner_elem, rect, None, bounds, fragments);
                    } else {
                        self.shift_atomic(elem_id, origins[i], baseline - atom.baseline);
                        let metrics = self.resolve_font_metrics(self.style(it.owner_elem));
                        let rect = Rect {
                            x: a,
                            y: baseline - metrics.ascent,
                            width,
                            height: metrics.line_height_normal,
                        };
                        self.ruby_slot(it.owner_elem, rect, Some(baseline), bounds, fragments);
                    }
                }
                continue;
            }
            let InlinePayload::Text {
                text_node_id,
                cluster_idx,
                is_soft_hyphen,
                ..
            } = it.payload
            else {
                continue;
            };
            let metrics = self.resolve_font_metrics(self.style(it.owner_elem));
            let height = metrics.line_height_normal;
            if is_soft_hyphen {
                // 软连字符自身始终占零行内宽度；若在此处断行，生成的断字符矩形由行末单独追加。
                let rect = if vertical {
                    Rect {
                        x: baseline - height / 2.0,
                        y: a,
                        width: height,
                        height: 0.0,
                    }
                } else {
                    Rect {
                        x: a,
                        y: snap_layout_unit(baseline - metrics.ascent),
                        width: 0.0,
                        height: snap_layout_unit(metrics.ascent + metrics.descent),
                    }
                };
                if let Some(tc) = self.text_clusters.get_mut(&text_node_id) {
                    tc.rects[cluster_idx].push(rect);
                }
                continue;
            }
            let rect = if vertical {
                Rect {
                    x: baseline - height / 2.0,
                    y: a,
                    width: height,
                    height: width,
                }
            } else {
                Rect {
                    x: a,
                    y: baseline - metrics.ascent,
                    width,
                    height,
                }
            };
            if let Some(tc) = self.text_clusters.get_mut(&text_node_id) {
                tc.rects[cluster_idx].push(rect);
            }
            self.ruby_slot(
                it.owner_elem,
                rect,
                (!vertical).then_some(baseline),
                bounds,
                fragments,
            );
        }
        for (sub, shaped) in &run.shaped {
            if vertical {
                self.paint_vertical_run(items, sub, shaped, baseline, start, Some(&origins));
                continue;
            }
            let mut glyphs = Vec::with_capacity(shaped.glyphs.len());
            let mut previous = None;
            let mut fragment = &items[sub.item_indices[0]];
            let mut active_font_size = self
                .subrun_effective_font_size(self.style(fragment.owner_elem), &shaped.font_family);
            let mut origin = start;
            let rtl = shaped.is_rtl();
            let mut group_end = sub.item_indices.len();
            for g in &shaped.glyphs {
                if previous != Some(g.cluster_byte) {
                    let i = sub
                        .local_ranges
                        .partition_point(|&(_, end)| end <= g.cluster_byte);
                    // RTL 连字从它覆盖的逻辑末项起笔。
                    let lead = if rtl { group_end.max(i + 1) - 1 } else { i };
                    group_end = i;
                    if let Some(&idx) = sub.item_indices.get(i) {
                        let next_item = &items[idx];
                        let next_base = self.subrun_effective_font_size(
                            self.style(next_item.owner_elem),
                            &shaped.font_family,
                        );
                        let next_size = g.synthetic_size.unwrap_or(next_base);
                        if fragment.paint_owner() != next_item.paint_owner()
                            || (next_size - active_font_size).abs() > 1e-6
                        {
                            self.emit_ruby_glyphs(
                                fragment,
                                &shaped.font_family,
                                active_font_size,
                                baseline,
                                line_top,
                                std::mem::take(&mut glyphs),
                            );
                            fragment = next_item;
                            active_font_size = next_size;
                        }
                        origin = origins[sub.item_indices[lead]];
                    }
                    previous = Some(g.cluster_byte);
                } else if let Some(sz) = g.synthetic_size {
                    if (sz - active_font_size).abs() > 1e-6 {
                        self.emit_ruby_glyphs(
                            fragment,
                            &shaped.font_family,
                            active_font_size,
                            baseline,
                            line_top,
                            std::mem::take(&mut glyphs),
                        );
                        active_font_size = sz;
                    }
                }
                // 字素簇矩形按 LayoutUnit 量化，字形原点仍须保留整形器的分数精度。
                // 在乘设备像素比之前取整会让字形落到错误的子像素相位。
                glyphs.push(PositionedGlyph {
                    glyph_id: g.glyph_id,
                    x: origin + g.x_offset,
                    y: baseline - g.y_offset,
                    x_advance: g.x_advance,
                    y_advance: g.y_advance,
                });
                origin += g.inline_advance(false);
            }
            self.emit_ruby_glyphs(
                fragment,
                &shaped.font_family,
                active_font_size,
                baseline,
                line_top,
                glyphs,
            );
        }
        (pen, origins)
    }

    /// 按 `RubyRun` 的字形起笔原点与自然前进宽度，为每个带有 `text-emphasis` 的基文或普通文本字素簇
    /// 绘制着重号（JLREQ §3.3.8）；当同侧存在非空注音层时，按 `over_shift` / `under_shift` 向外避让。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn paint_ruby_emphasis(
        &mut self,
        items: &[InlineItem],
        run: &RubyRun,
        origins: &[f64],
        baseline: f64,
        vertical: bool,
        over_shift: f64,
        under_shift: f64,
    ) {
        if !items
            .iter()
            .any(|it| it.is_plain_text() && self.style(it.owner_elem).emphasis_mark().is_some())
        {
            return;
        }
        // 由整形结果还原每个字素簇的自然前进宽度，避免 space-around 均分空隙带偏着重号中心。
        let mut nat_advs = vec![0.0_f64; items.len()];
        for (sub, shaped) in &run.shaped {
            let shape_vert = vertical && sub.upright;
            let advs = distribute_glyph_advances(
                |pos| items[sub.item_indices[pos]].paint_owner(),
                &shaped.glyphs,
                &sub.local_ranges,
                shaped.is_rtl(),
                shape_vert,
            );
            for (&li, adv) in sub.item_indices.iter().zip(advs) {
                if li < nat_advs.len() {
                    nat_advs[li] = adv;
                }
            }
        }
        let emphasis_starts = self.emphasis_starts(items);
        for (i, it) in items.iter().enumerate().take(origins.len()) {
            if !it.is_plain_text() {
                continue;
            }
            let style = self.style(it.owner_elem);
            if style.emphasis_mark().is_none() {
                continue;
            }
            let under = if vertical {
                style.emphasis_left
            } else {
                style.emphasis_under
            };
            let shift = if under { under_shift } else { over_shift };
            let metrics = self.resolve_font_metrics(style);
            let box_cross = metrics.line_height_normal;
            let nat = if nat_advs[i] > 0.0 {
                nat_advs[i]
            } else {
                run.advances.get(i).copied().unwrap_or(0.0)
            };
            let rect = if vertical {
                Rect {
                    x: baseline - box_cross / 2.0,
                    y: origins[i],
                    width: box_cross,
                    height: nat,
                }
            } else {
                Rect {
                    x: origins[i],
                    y: baseline - metrics.ascent,
                    width: nat,
                    height: box_cross,
                }
            };
            if emphasis_starts.get(i) == Some(&true) {
                self.paint_emphasis_with_offset(it, rect, vertical, shift);
            }
        }
    }

    /// 记录注音轨道的父 `<rtc>` 盒以及合并复合柱内次级 `<rt>` 元素的盒边界。
    pub(super) fn record_annotation_extra_bounds(
        &self,
        ann_id: NodeId,
        ann_rect: Rect,
        vis_items: &[InlineItem],
        inline_elem_bounds: &mut BTreeMap<NodeId, Rect>,
    ) {
        if let Some(parent_rtc) = self
            .dom
            .node(ann_id)
            .parent
            .filter(|&p| self.dom.tag_name(p) == Some("rtc"))
        {
            record_inline_bound(inline_elem_bounds, parent_rtc, ann_rect);
        }
        for it in vis_items {
            if it.owner_elem == ann_id || self.dom.tag_name(it.owner_elem).is_none() {
                continue;
            }
            if self.style(it.owner_elem).display == Display::RubyText {
                if let InlinePayload::Text {
                    text_node_id,
                    cluster_idx,
                    ..
                } = it.payload
                {
                    if let Some(r) = self
                        .text_clusters
                        .get(&text_node_id)
                        .and_then(|tc| tc.rects.get(cluster_idx))
                        .and_then(|v| v.last())
                        .copied()
                    {
                        record_inline_bound(inline_elem_bounds, it.owner_elem, r);
                        if let Some(parent_rtc) = self
                            .dom
                            .node(it.owner_elem)
                            .parent
                            .filter(|&p| self.dom.tag_name(p) == Some("rtc"))
                        {
                            record_inline_bound(inline_elem_bounds, parent_rtc, r);
                        }
                    }
                }
            }
        }
    }

    /// 以实际文本节点归属与实际整形字号绘制命令，避免共享整形结果或跨字体协调时字号与步进错配。
    pub(super) fn emit_ruby_glyphs(
        &mut self,
        item: &InlineItem,
        family: &str,
        font_size: f64,
        baseline: f64,
        line_top: Option<f64>,
        glyphs: Vec<PositionedGlyph>,
    ) {
        if glyphs.is_empty() {
            return;
        }
        let style = self.style(item.owner_elem);
        let paint_start = self.display_items.len();
        self.display_items.push_linear(
            item.paint_owner(),
            self.glyph_transform(style, family, IDENTITY),
            DisplayItem::GlyphRun {
                font_family: family.to_owned(),
                font_size,
                font_weight: style.font_weight,
                color: style.glyph_color(),
                baseline_y: baseline,
                glyphs,
                source: style.glyph_paint().source,
            },
        );
        let local_baseline = line_top.map_or(0.0, |top| baseline - top);
        self.display_items
            .record_horizontal(paint_start, local_baseline);
    }

    /// 横排放置单条注音轨道（主 `<rt>` 或副 `<rtc>`），返回 `(轨道盒矩形, 轨道基线, 注音 em 盒, 着重号外推高度)`。
    #[allow(clippy::too_many_arguments)]
    fn place_horizontal_annotation_track(
        &mut self,
        ruby_elem: NodeId,
        base_items: &[InlineItem],
        ann_id: NodeId,
        ann_items: &[InlineItem],
        ann_run: &RubyRun,
        col_start_x: f64,
        col_size: f64,
        text_top_y: f64,
        geom: LineGeom,
        base_metrics: FontMetrics,
        under: bool,
        stacked_from: Option<(f64, VExtent)>,
        inline_elem_bounds: &mut BTreeMap<NodeId, Rect>,
    ) -> (Rect, f64, VExtent, f64) {
        let ann_style = self.style(ann_id).clone();
        let ann_metrics = self.resolve_font_metrics(&ann_style);
        let vis = visible_ruby_text(ann_items);
        let ann_em = self.ruby_run_extent(vis, ann_id);

        let (ann_y, ann_h, ann_baseline) = if let Some((prev_baseline, prev_em)) = stacked_from {
            let baseline = if under {
                prev_baseline + prev_em.descent + ann_em.ascent
            } else {
                prev_baseline - prev_em.ascent - ann_em.descent
            };
            if ann_items.is_empty() {
                (baseline, 0.0, baseline)
            } else {
                (
                    baseline - ann_metrics.ascent,
                    ann_metrics.line_height_normal,
                    baseline,
                )
            }
        } else if let Some(baseline) = geom.under_rt_baseline.filter(|_| under) {
            if ann_items.is_empty() {
                (baseline, 0.0, baseline)
            } else {
                (
                    baseline - ann_metrics.ascent,
                    ann_metrics.line_height_normal,
                    baseline,
                )
            }
        } else if !under {
            // 上置注音的 em 下沿紧贴基文 em 上沿；同行上置注音共用一条基线（见 `annotation_overflow`）。
            let baseline = geom.over_rt_baseline.unwrap_or_else(|| {
                let base = self.ruby_run_extent(base_items, ruby_elem);
                geom.baseline - base.ascent - ann_em.descent
            });
            if ann_items.is_empty() {
                (baseline, 0.0, baseline)
            } else {
                (
                    baseline - ann_metrics.ascent,
                    ann_metrics.line_height_normal,
                    baseline,
                )
            }
        } else {
            let (y, h) = horizontal_rt_vertical_span(
                text_top_y,
                base_metrics,
                ann_metrics,
                ann_items.is_empty(),
                true,
            );
            let baseline = if ann_items.is_empty() {
                y
            } else {
                y + ann_metrics.ascent
            };
            (y, h, baseline)
        };

        let ann_y = snap_layout_unit(ann_y);
        let ann_h = snap_layout_unit(ann_h);
        let ann_x0 = snap_layout_unit(col_start_x);
        let ann_x1 = snap_layout_unit(col_start_x + col_size);
        // 断行处的注音空格在行尾和下行行首各有一个零宽光标矩形。
        for (boundary, x) in [(ann_items.first(), ann_x0), (ann_items.last(), ann_x1)] {
            if let Some(InlineItem {
                payload:
                    InlinePayload::Text {
                        text_node_id,
                        cluster_idx,
                        is_space: true,
                        ..
                    },
                ..
            }) = boundary
            {
                if let Some(tc) = self.text_clusters.get_mut(text_node_id) {
                    tc.rects[*cluster_idx].push(Rect {
                        x,
                        y: ann_y,
                        width: 0.0,
                        height: ann_h,
                    });
                }
            }
        }
        self.place_ruby_track(
            vis,
            ann_run,
            col_start_x,
            ann_y + ann_metrics.ascent,
            Some(geom.top),
            false,
            inline_elem_bounds,
        );
        let rect = Rect {
            x: ann_x0,
            y: ann_y,
            width: snap_layout_unit((ann_x1 - ann_x0).max(0.0)),
            height: ann_h,
        };
        record_inline_bound(inline_elem_bounds, ann_id, rect);
        self.record_annotation_extra_bounds(ann_id, rect, vis, inline_elem_bounds);

        // 着重号外推高度与 `annotation_overflow.rs` 中 `rt_height` 对齐；空注音不产生外推。
        let shift = if vis.is_empty() {
            0.0
        } else {
            let em_h = ann_em.ascent + ann_em.descent;
            if stacked_from.is_some() {
                em_h
            } else {
                let base_em = self.ruby_run_extent(base_items, ruby_elem);
                let actual = if under {
                    (ann_baseline + ann_em.descent) - (geom.baseline + base_em.descent)
                } else {
                    (geom.baseline - base_em.ascent) - (ann_baseline - ann_em.ascent)
                };
                actual.max(em_h)
            }
        };
        (rect, ann_baseline, ann_em, shift)
    }

    fn record_empty_base_tail(
        &self,
        ruby_elem: NodeId,
        rt_elem: Option<NodeId>,
        ruby_x1: f64,
        base_baseline: f64,
        inline_elem_bounds: &mut BTreeMap<NodeId, Rect>,
    ) {
        // 基文末尾的空行内容器本身仍产生零宽字体盒，脱流后代在这里取得静态位置。
        if let Some(rt) = &rt_elem {
            let siblings = &self.dom.node(ruby_elem).children;
            if let Some(end) = siblings.iter().position(|id| id == rt) {
                for &child in siblings[..end].iter().rev() {
                    if self.is_out_of_flow(child) {
                        continue;
                    }
                    match &self.dom.node(child).kind {
                        NodeKind::Text(t) if t.trim().is_empty() => continue,
                        NodeKind::Element { .. }
                            if self.style(child).display == Display::Inline
                                && self
                                    .dom
                                    .node(child)
                                    .children
                                    .iter()
                                    .all(|&c| self.is_out_of_flow(c)) =>
                        {
                            let metrics = self.resolve_font_metrics(self.style(child));
                            record_inline_bound(
                                inline_elem_bounds,
                                child,
                                Rect {
                                    x: ruby_x1,
                                    y: base_baseline - metrics.ascent,
                                    width: 0.,
                                    height: metrics.ascent + metrics.descent,
                                },
                            );
                        }
                        _ => break,
                    }
                }
            }
        }
    }

    pub(super) fn place_ruby_column_horizontal(
        &mut self,
        item: &InlineItem,
        m: &MeasuredRuby,
        cursor_x: f64,
        geom: LineGeom,
        base_metrics: FontMetrics,
        inline_elem_bounds: &mut BTreeMap<NodeId, Rect>,
    ) {
        let InlinePayload::RubyColumn {
            ruby_elem,
            base_items,
            rt_elem,
            rt_items,
            rtc_elem,
            rtc_items,
            ..
        } = &item.payload
        else {
            return;
        };

        let text_top_y = snap_layout_unit(geom.baseline - base_metrics.ascent);
        let base_h = snap_layout_unit(base_metrics.line_height_normal);
        let col_start_x = cursor_x - m.start_overhang;
        let base_baseline = text_top_y + base_metrics.ascent;

        // 放置基文字素簇。
        let (_, base_origins) = self.place_ruby_track(
            base_items,
            &m.base,
            col_start_x,
            base_baseline,
            Some(geom.top),
            false,
            inline_elem_bounds,
        );
        // 记录 `<ruby>` 元素的行内占用框：有盒片段时为扣除 overhang 后的行内前进跨度，
        // 被裁剪时为基文片段的并集（见 `ruby_inline_span`）。
        let (ruby_start, ruby_size) = self.ruby_inline_span(*ruby_elem, cursor_x, m);
        let ruby_x0 = snap_layout_unit(ruby_start);
        let ruby_x1 = snap_layout_unit(ruby_start + ruby_size);
        let ruby_rect = Rect {
            x: ruby_x0,
            y: text_top_y,
            width: snap_layout_unit((ruby_x1 - ruby_x0).max(0.0)),
            height: base_h,
        };
        record_inline_bound(inline_elem_bounds, *ruby_elem, ruby_rect);
        self.record_empty_base_tail(
            *ruby_elem,
            *rt_elem,
            ruby_x1,
            base_baseline,
            inline_elem_bounds,
        );
        let (rt_under, rtc_side) = self.ruby_annotation_sides(*ruby_elem, *rt_elem, *rtc_elem);
        let mut over_shift = 0.0_f64;
        let mut under_shift = 0.0_f64;

        // 放置主 `<rt>` 盒与其注音字素簇。
        let mut rt_rect = None;
        let mut rt_layer: Option<(f64, VExtent)> = None;
        if let Some(rt_id) = rt_elem {
            if self
                .inter_character_width(base_items, Some(*rt_id), rt_items)
                .is_some()
            {
                let em = self.style(*ruby_elem).font_size;
                let rt_em = self.style(*rt_id).font_size;
                let main_width = self
                    .resolve_font_metrics(self.style(*rt_id))
                    .line_height_normal;
                // 把专列的实际左边缘定位在基文盒右侧，抵消竖排基线的半行距。
                let x = col_start_x + m.col_size - em / 2. - (em / 2.).ceil() + main_width / 2.
                    - (rt_em / 2.).ceil();
                let top = text_top_y + (base_h - em) / 2.;
                let (rect, _) = self.place_vertical_annotation_track(
                    *rt_id,
                    base_items,
                    rt_items,
                    &m.rt,
                    em,
                    x,
                    em,
                    top,
                    em,
                    false,
                    0.,
                    inline_elem_bounds,
                );
                rt_rect = Some(rect);
            } else {
                let (rect, bl, em, shift) = self.place_horizontal_annotation_track(
                    *ruby_elem,
                    base_items,
                    *rt_id,
                    rt_items,
                    &m.rt,
                    col_start_x,
                    m.col_size,
                    text_top_y,
                    geom,
                    base_metrics,
                    rt_under,
                    None,
                    inline_elem_bounds,
                );
                rt_rect = Some(rect);
                if !visible_ruby_text(rt_items).is_empty() {
                    rt_layer = Some((bl, em));
                    if rt_under {
                        under_shift += shift;
                    } else {
                        over_shift += shift;
                    }
                }
            }
        }
        // 放置副 `<rtc>` 盒与其注音字素簇（默认对侧；显式同侧时向外叠放第二层）。
        let mut rtc_rect = None;
        if let (Some(rtc_id), Some((rtc_under, stacked_same_side))) = (rtc_elem, rtc_side) {
            let stacked_from = rt_layer.filter(|_| stacked_same_side);
            let (rect, _, _, shift) = self.place_horizontal_annotation_track(
                *ruby_elem,
                base_items,
                *rtc_id,
                rtc_items,
                &m.rtc,
                col_start_x,
                m.col_size,
                text_top_y,
                geom,
                base_metrics,
                rtc_under,
                stacked_from,
                inline_elem_bounds,
            );
            rtc_rect = Some(rect);
            if rtc_under {
                under_shift += shift;
            } else {
                over_shift += shift;
            }
        }

        // JLREQ §3.3.8：为基文绘制着重号，与同侧注音自动分层外推避让。
        self.paint_ruby_emphasis(
            base_items,
            &m.base,
            &base_origins,
            base_baseline,
            false,
            over_shift,
            under_shift,
        );

        if let Some(parent) = self.dom.node(*ruby_elem).parent {
            self.record_ruby_ancestors(
                parent,
                ruby_rect,
                self.ruby_descendant_rect(*ruby_elem, ruby_rect, rt_rect, rtc_rect),
                Some(base_baseline),
                inline_elem_bounds,
            );
        }
    }

    /// 外层被裁剪的行内盒从 `<ruby>` 这一层得到的片段并集：ruby 有盒片段时只有该片段；
    /// 被裁剪时为基文片段并集（`ruby_rect`）与主/副注音片段。
    pub(super) fn ruby_descendant_rect(
        &self,
        ruby: NodeId,
        ruby_rect: Rect,
        rt_rect: Option<Rect>,
        rtc_rect: Option<Rect>,
    ) -> Rect {
        if self.inline_has_box_fragment(ruby) {
            return ruby_rect;
        }
        let mut out = ruby_rect;
        if let Some(rt) = rt_rect {
            out = union_rect(out, rt);
        }
        if let Some(rtc) = rtc_rect {
            out = union_rect(out, rtc);
        }
        out
    }
}
