//! 浮动直接子盒的收缩包裹、相向放置、清除及自动高度。
use fl_engine::{render_html, style::MatrixInjection, RenderOptions};
use fl_tree::BoxNode;
use std::path::Path;

fn container(html: &str) -> BoxNode {
    let options = RenderOptions {
        case_id: "test/floats.html".into(),
        viewport_width: 360.,
        viewport_height: 640.,
        device_pixel_ratio: 2.,
        font_size_px: 16.,
        line_height: "normal".into(),
        matrix_injection: MatrixInjection::Layer,
        hyphen_data_dir: None,
        resource_root: Some(std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../.."
        ))),
    };
    let html=format!("<!DOCTYPE html><style>body{{margin:0}} section{{display:flow-root;width:100px}}</style><section>{html}</section>");
    let output = render_html(&html, Path::new("."), &options).unwrap();
    output.layout_dump.root.children[1].children[0].clone()
}

#[test]
fn shrink_wrap_and_non_floating_block_keep_their_own_geometry() {
    let flow = container(
        r#"<div style="float:left;height:40px"><div style="width:20px"></div></div>
        <div style="float:right;width:30px;height:20px"></div>
        <div style="width:100px;height:5px"></div>"#,
    );
    let boxes = &flow.children;
    assert_eq!(boxes[0].rect.width, 20.);
    assert_eq!(boxes[1].rect.x, 70.);
    assert_eq!(boxes[2].rect.y, 0.);
    assert_eq!(flow.rect.height, 40.);
}

#[test]
fn clear_and_collision_respect_margin_edges() {
    let flow = container(
        r#"<div style="float:left;width:60px;height:40px;margin:5px"></div>
        <div style="float:right;width:31px;height:20px"></div>
        <div style="clear:both;height:3px"></div>"#,
    );
    let boxes = &flow.children;
    assert_eq!(boxes[0].rect.x, 5.);
    assert_eq!(boxes[0].rect.y, 5.);
    assert_eq!(boxes[1].rect.x, 69.);
    assert_eq!(boxes[1].rect.y, 50.);
    assert_eq!(boxes[2].rect.y, 70.);
    assert_eq!(flow.rect.height, 73.);
}

#[test]
fn clearfix_empty_block_grows_its_parent_past_the_float() {
    let flow = container(
        r#"<div><div style="float:left;width:10px;height:30px"></div><div style="clear:both"></div></div><div style="height:2px"></div>"#,
    );
    let boxes = &flow.children;
    assert_eq!(boxes[0].rect.height, 30.);
    assert_eq!(boxes[1].rect.y, 30.);
}

#[test]
fn float_hanging_out_of_its_parent_is_avoided_and_cleared_by_later_siblings() {
    // 浮动属于整个 BFC：父块高度为 0，后续的新格式化上下文从旁边让开，clear 推到浮动下方。
    let flow = container(
        r#"<div><div style="float:left;width:40px;height:30px"></div></div><div style="overflow:hidden;height:10px"></div><div style="clear:left;height:5px"></div>"#,
    );
    let boxes = &flow.children;
    assert_eq!(boxes[0].rect.height, 0.);
    assert_eq!((boxes[1].rect.x, boxes[1].rect.y), (40., 0.));
    assert_eq!(boxes[1].rect.width, 60.);
    assert_eq!(boxes[2].rect.y, 30.);
}

#[test]
fn fixed_width_formatting_context_moves_below_floats_it_cannot_fit_beside() {
    let flow = container(
        r#"<div style="float:right;width:50px;height:20px"></div><div style="display:flow-root;width:70px;height:4px"></div>"#,
    );
    let boxes = &flow.children;
    assert_eq!((boxes[1].rect.x, boxes[1].rect.y), (0., 20.));
}

#[test]
fn flow_root_and_zero_min_height_follow_margin_collapsing_rules() {
    let flow = container(
        r#"<div style="display:flow-root"><div style="margin-top:10px;height:5px"></div></div><div style="min-height:0;margin:10px 0"></div><div style="height:1px"></div>"#,
    );
    let boxes = &flow.children;
    // flow-root 不与子盒折叠上外边距。
    assert_eq!(boxes[0].rect.height, 15.);
    assert_eq!(boxes[0].children[0].rect.y, 10.);
    // min-height: 0 的空块仍然穿透，上下外边距折叠成 10px。
    assert_eq!(boxes[2].rect.y, 25.);
}

#[test]
fn shrink_to_fit_sums_adjacent_floats() {
    let flow = container(
        r#"<div style="float:left"><div style="float:left;width:20px;height:5px"></div><div style="float:left;width:30px;height:5px"></div></div>"#,
    );
    assert_eq!(flow.children[0].rect.width, 50.);
    assert_eq!(flow.children[0].children[1].rect.x, 20.);
}

#[test]
fn float_in_the_middle_of_text_stays_in_the_same_line_box() {
    // Blink 把行内内容中间的浮动当作 unpositioned float：前后文字仍在同一个行内格式化
    // 上下文里，放得下就放在当前行顶边，不会凭空多出一次换行。
    let flow = container(
        r#"<div style="line-height:20px"><span style="display:inline-block;width:30px;height:10px"></span> <span style="float:left;width:20px;height:10px"></span><span style="display:inline-block;width:30px;height:10px"></span></div>"#,
    );
    let div = &flow.children[0];
    assert_eq!(div.rect.height, 20., "只有一行");
    let float = &div.children[1];
    assert_eq!((float.rect.x, float.rect.y), (0., 0.));
    // 左浮动放在当前行，整行（包括浮动之前的内容）都让到浮动右侧。
    assert_eq!(div.children[0].rect.x, 20.);
}

#[test]
fn float_that_does_not_fit_beside_the_line_moves_below_it() {
    // 已有 60px 内容，再放 50px 的浮动超出 100px：推迟到本行之后，以下一行的顶边放置。
    let flow = container(
        r#"<div style="line-height:20px"><span style="display:inline-block;width:60px;height:10px"></span><span style="float:right;width:50px;height:10px"></span></div>"#,
    );
    let div = &flow.children[0];
    assert_eq!(div.rect.height, 20.);
    let float = &div.children[1];
    assert_eq!((float.rect.x, float.rect.y), (50., 20.));
    assert_eq!(div.children[0].rect.x, 0., "本行仍按全宽排版");
}

#[test]
fn float_inside_an_inline_element_does_not_split_it() {
    let flow = container(
        r#"<div style="line-height:20px"><span><b style="display:inline-block;width:10px;height:10px"></b><i style="float:left;width:10px;height:10px"></i><b style="display:inline-block;width:10px;height:10px"></b></span></div>"#,
    );
    let div = &flow.children[0];
    assert_eq!(div.rect.height, 20.);
    let span = &div.children[0];
    assert_eq!((span.children[1].rect.x, span.children[1].rect.y), (0., 0.));
    assert_eq!(
        span.children[2].rect.y, span.children[0].rect.y,
        "浮动两侧的内容同一行"
    );
}

#[test]
fn floats_after_a_block_with_only_floats_stay_block_level() {
    // 只有浮动的一段不包进匿名块（Blink `GetInlineRun`）：仍从前一块的下边框边加上
    // 待折叠的外边距开始（Blink `NextBorderEdge` 计入 margin strut）。
    let flow = container(
        r#"<div style="height:10px;margin-bottom:6px"></div><div style="float:left;width:10px;height:10px"></div><div style="height:4px;margin-top:2px"></div>"#,
    );
    let boxes = &flow.children;
    assert_eq!(boxes[1].rect.y, 16.);
    assert_eq!(boxes[2].rect.y, 16.);
}

#[test]
fn vertical_rl_float_sits_at_the_block_start_and_widens_its_formatting_context() {
    let flow = container(
        r#"<div style="writing-mode:vertical-rl;height:100px;line-height:20px"><span style="float:left;width:30px;height:40px"></span><span style="display:inline-block;width:10px;height:10px"></span></div>"#,
    );
    let div = &flow.children[0];
    // 竖排 BFC 根的自动块尺寸包含浮动。
    assert_eq!(div.rect.width, 30.);
    let float = &div.children[0];
    // float: left 是 line-left，竖排里在上方；块起始在右缘。
    assert_eq!((float.rect.x, float.rect.y), (div.rect.x, div.rect.y));
    // 第一列从浮动下方开始。
    assert!(div.children[1].rect.y >= div.rect.y + 40.);
}

#[test]
fn vertical_lr_clear_moves_the_block_past_the_float() {
    let flow = container(
        r#"<div style="writing-mode:vertical-lr;height:100px"><div style="float:left;width:30px;height:40px"></div><div style="clear:left;width:5px"></div></div>"#,
    );
    let div = &flow.children[0];
    let cleared = &div.children[1];
    assert_eq!(cleared.rect.x, div.rect.x + 30.);
}

#[test]
fn monolithic_float_that_misses_the_column_moves_to_the_next_column_top() {
    // 第二行上的 30px 高图片在 40px 高的栏里放不下：断在它之前，进入第二栏栏顶，
    // 原栏的第二行按全宽排版。
    let flow = container(
        r#"<div style="column-count:2;column-gap:0;column-fill:auto;height:40px;line-height:20px"><span style="display:inline-block;width:5px;height:5px"></span><br><span style="display:inline-block;width:5px;height:5px"></span><img style="float:left;width:20px;height:30px"><br><span style="display:inline-block;width:5px;height:5px"></span></div>"#,
    );
    let mc = &flow.children[0];
    let img = mc.children.iter().find(|c| c.tag == "img").unwrap();
    assert_eq!((img.rect.x, img.rect.y), (50., 0.));
    assert_eq!(mc.children[2].rect.x, 0., "第二行不再让出浮动的宽度");
}

/// 60×40 的左浮动配不同的 shape-outside，形状右缘都在 x = 30：行内块紧贴形状右缘。
fn line_start_beside_shape(shape: &str) -> f64 {
    let flow = container(&format!(
        r#"<div style="line-height:20px"><span style="float:left;width:60px;height:40px;shape-outside:{shape}"></span><span style="display:inline-block;width:20px;height:10px"></span></div>"#
    ));
    flow.children[0].children[1].rect.x
}

#[test]
fn rect_and_xywh_shapes_compute_to_inset() {
    assert_eq!(line_start_beside_shape("rect(0 30px 100% 0)"), 30.);
    assert_eq!(line_start_beside_shape("rect(0 50% auto auto)"), 30.);
    assert_eq!(line_start_beside_shape("xywh(0 0 30px 100%)"), 30.);
    assert_eq!(line_start_beside_shape("xywh(10px 0 20px 100%)"), 30.);
}

#[test]
fn path_shape_is_rasterized_in_the_reference_box() {
    assert_eq!(
        line_start_beside_shape(r#"path(&quot;M0,0 L30,0 L30,40 L0,40 Z&quot;)"#),
        30.
    );
    assert_eq!(
        line_start_beside_shape(r#"path(nonzero, &quot;M0 0 H30 V40 H0 Z&quot;)"#),
        30.
    );
}

#[test]
fn gradient_shape_uses_its_alpha_channel() {
    assert_eq!(
        line_start_beside_shape("linear-gradient(to right, black 50%, transparent 50%)"),
        30.
    );
    // 阈值高于整张渐变的 alpha：形状为空，行内块回到行首。
    assert_eq!(
        line_start_beside_shape(
            "linear-gradient(rgba(0,0,0,.4), rgba(0,0,0,.4)); shape-image-threshold: 0.5"
        ),
        0.
    );
}

#[test]
fn margin_box_shape_does_not_grow_the_border_radius() {
    // Blink ContouredBorder：margin-box 的圆角就是 border-radius（按参照盒尺寸约束），
    // 不按外边距外扩。参照盒 80×80，右上角半径 20、圆心 (60, 20)；第一行 y∈[0,10)
    // 取到 y = 10 处的 60 + √(20² − 10²) ≈ 77.3。若外扩成半径 30（圆心 (50, 30)），
    // 会得到 50 + √(30² − 20²) ≈ 72.4。
    let flow = container(
        r#"<div style="line-height:10px;font-size:8px"><span style="float:left;width:60px;height:60px;margin:10px;border-radius:20px;shape-outside:margin-box"></span><span style="display:inline-block;width:10px;height:5px;vertical-align:top"></span></div>"#,
    );
    let x = flow.children[0].children[1].rect.x;
    assert!(x > 77. && x < 78., "x = {x}");
}

const WRITING_MODES: [&str; 3] = ["horizontal-tb", "vertical-rl", "vertical-lr"];

/// 逻辑矩形：（行内起点, 块起点, 行内尺寸, 块尺寸），原点在 200×200 视口的块起始、行内起始角。
type Logical = (f64, f64, f64, f64);
type Named = Vec<(String, Logical)>;

/// 以 Ahem（每字前进 = 字号 20px，上下伸展恰为一个 em）在指定书写模式下排版，
/// 返回各元素（按标签）和各字的逻辑矩形，三种书写模式可共用同一组手算值。
fn logical(mode: &str, body: &str) -> (Named, Named) {
    let options = RenderOptions {
        case_id: "test/floats.html".into(),
        viewport_width: 200.,
        viewport_height: 200.,
        device_pixel_ratio: 1.,
        font_size_px: 16.,
        line_height: "normal".into(),
        matrix_injection: MatrixInjection::None,
        hyphen_data_dir: None,
        resource_root: Some(env!("CARGO_MANIFEST_DIR").into()),
    };
    let html = format!(
        "<!doctype html><style>@font-face{{font-family:A;src:url(tests/corpus/assets/ahem.woff)}} \
         html{{writing-mode:{mode};font:20px/1 A}} body,p,h2{{margin:0}} i,b{{font-style:normal;font-weight:400}} \
         i{{float:left}} p::first-letter{{float:left;font-size:40px;line-height:1}} \
         table{{border-spacing:0}} td{{padding:0}}</style><body>{body}</body>"
    );
    let output = render_html(&html, Path::new(env!("CARGO_MANIFEST_DIR")), &options).unwrap();
    let map = |r: fl_tree::Rect| match mode {
        "vertical-rl" => (r.y, 200. - r.x - r.width, r.height, r.width),
        "vertical-lr" => (r.y, r.x, r.height, r.width),
        _ => (r.x, r.y, r.width, r.height),
    };
    let (mut boxes, mut text) = (Vec::new(), Vec::new());
    let mut stack = vec![&output.layout_dump.root.children[1]];
    while let Some(node) = stack.pop() {
        boxes.push((node.tag.clone(), map(node.rect)));
        for cluster in node.texts.iter().flat_map(|t| &t.clusters) {
            assert_eq!(cluster.rects.len(), 1, "试排不得留下多余的字形矩形");
            text.push((cluster.text.clone(), map(cluster.rects[0])));
        }
        stack.extend(node.children.iter().rev());
    }
    (boxes, text)
}

fn find(list: &[(String, Logical)], name: &str) -> Logical {
    list.iter().find(|(n, _)| n == name).expect(name).1
}

#[test]
fn formatting_context_roots_are_placed_beside_floats_in_every_writing_mode() {
    // CSS 2.1 §9.5：36px 的浮动旁边还剩 164px，块贴着浮动从 36 开始，与浮动同一块向起点。
    let float = r#"<i style="inline-size:36px;block-size:30px"></i>"#;
    for mode in WRITING_MODES {
        for (tag, block, inline_size) in [
            (
                "section",
                r#"<section style="columns:2;column-gap:0">X</section>"#,
                164.,
            ),
            ("div", r#"<div style="overflow:hidden">X</div>"#, 164.),
            ("div", r#"<div style="display:flow-root">X</div>"#, 164.),
            ("div", r#"<div style="display:flex">X</div>"#, 164.),
            ("div", r#"<div style="display:grid">X</div>"#, 164.),
            (
                "h2",
                r#"<h2 style="column-span:all;font:inherit">X</h2>"#,
                164.,
            ),
            ("table", "<table><td>X</table>", 20.),
        ] {
            let (boxes, text) = logical(mode, &format!("{float}{block}"));
            assert_eq!(
                find(&boxes, tag),
                (36., 0., inline_size, 20.),
                "{mode} {block}"
            );
            assert_eq!(find(&text, "X"), (36., 0., 20., 20.), "{mode} {block}");
        }
    }
}

#[test]
fn formatting_context_roots_move_past_floats_they_cannot_fit_beside() {
    for mode in WRITING_MODES {
        // 180px 的盒放不进 164px，移到 30px 的浮动之后；百分比仍相对 200px 的包含块。
        for size in ["180px", "90%"] {
            let (boxes, _) = logical(
                mode,
                &format!(
                    r#"<i style="inline-size:36px;block-size:30px"></i><b style="display:flow-root;inline-size:{size};block-size:10px"></b>"#
                ),
            );
            assert_eq!(find(&boxes, "b"), (0., 30., 180., 10.), "{mode} {size}");
        }
        // 下方更宽的右浮动从侧面伸入时，按整个块向范围收窄：200 − 40 − 110 = 50。
        let (boxes, _) = logical(
            mode,
            r#"<i style="inline-size:40px;block-size:60px"></i><i style="float:right;inline-size:10px;block-size:10px"></i><i style="float:right;clear:right;inline-size:110px;block-size:20px"></i><b style="display:flow-root;inline-size:50px;block-size:20px"></b>"#,
        );
        assert_eq!(find(&boxes, "b"), (40., 0., 50., 20.), "{mode}");
        // 两侧浮动：200 − 40 − 60 = 100，正的外边距与浮动区域重叠，不再另加。
        let (boxes, _) = logical(
            mode,
            r#"<i style="inline-size:40px;block-size:30px"></i><i style="float:right;inline-size:60px;block-size:30px"></i><b style="display:flow-root;margin-inline:10px;block-size:10px"></b>"#,
        );
        assert_eq!(find(&boxes, "b"), (40., 0., 100., 10.), "{mode}");
    }
}

#[test]
fn float_avoidance_uses_the_settled_position_of_nested_blocks() {
    for mode in WRITING_MODES {
        // 浮动在带 10px 内边距的块里：占行内 10–50、块向 10–40。之后的块从 20 开始，仍与它相交。
        let (boxes, _) = logical(
            mode,
            r#"<div style="padding:10px;block-size:0"><i style="inline-size:40px;block-size:30px"></i></div><b style="display:flow-root;block-size:10px"></b>"#,
        );
        assert_eq!(find(&boxes, "b"), (50., 20., 150., 10.), "{mode}");
        // 嵌套块的外边距穿过父块：实际从 20 + 20 = 40 开始，已在 30px 的浮动之后，不收窄。
        let (boxes, _) = logical(
            mode,
            r#"<i style="inline-size:40px;block-size:30px"></i><section style="block-size:20px"></section><div><b style="display:flow-root;margin-block:20px;block-size:10px"></b></div>"#,
        );
        assert_eq!(find(&boxes, "b"), (0., 40., 200., 10.), "{mode}");
        // 子块被推到浮动之后时，它的外边距不再与父块折叠：父块仍从 20 开始。
        let (boxes, _) = logical(
            mode,
            r#"<i style="inline-size:40px;block-size:50px"></i><section style="block-size:20px"></section><div><b style="display:flow-root;margin-block:20px;inline-size:180px;block-size:10px"></b></div>"#,
        );
        assert_eq!(find(&boxes, "div"), (0., 20., 200., 40.), "{mode}");
        assert_eq!(find(&boxes, "b"), (0., 50., 180., 10.), "{mode}");
        // 清除 10px 的浮动时，首个子块自己的 20px 外边距更远，且不穿出 body。
        let (boxes, _) = logical(
            mode,
            r#"<i style="inline-size:70px;block-size:10px"></i><b style="display:flow-root;clear:left;margin-block:20px;block-size:30px"></b><section style="block-size:5px"></section>"#,
        );
        assert_eq!(find(&boxes, "body"), (0., 0., 200., 75.), "{mode}");
        assert_eq!(find(&boxes, "b"), (0., 20., 200., 30.), "{mode}");
    }
}

#[test]
fn auto_margins_and_rtl_align_inside_the_space_beside_the_float() {
    // 可用区间是 40–200：自动外边距居中得 40 + (160 − 60) / 2 = 90，RTL 靠 200 − 60 = 140；
    // 右浮动时可用区间是 0–160：居中得 50，起侧自动外边距与 RTL 都靠 160 − 60 = 100。
    for mode in WRITING_MODES {
        for (side, style, start) in [
            ("left", "margin-inline:auto", 90.),
            ("right", "margin-inline:auto", 50.),
            ("right", "margin-inline-start:auto", 100.),
            ("left;direction:rtl", "", 140.),
            ("right;direction:rtl", "", 100.),
        ] {
            let (float, rtl) = side.split_once(';').unwrap_or((side, ""));
            let (boxes, _) = logical(
                mode,
                &format!(
                    r#"<div style="{rtl}"><i style="float:{float};inline-size:40px;block-size:30px"></i><b style="display:flow-root;inline-size:60px;block-size:10px;{style}"></b></div>"#
                ),
            );
            assert_eq!(
                find(&boxes, "b"),
                (start, 0., 60., 10.),
                "{mode} {side} {style}"
            );
        }
        // 两侧浮动留出 40–140（宽 100）：60px 的盒居中得 40 + 20 = 60，RTL 靠 140 − 60 = 80。
        for (rtl, style, start) in [("", "margin-inline:auto", 60.), ("direction:rtl", "", 80.)] {
            let (boxes, _) = logical(
                mode,
                &format!(
                    r#"<div style="{rtl}"><i style="float:left;inline-size:40px;block-size:30px"></i><i style="float:right;inline-size:60px;block-size:30px"></i><b style="display:flow-root;inline-size:60px;block-size:10px;{style}"></b></div>"#
                ),
            );
            assert_eq!(
                find(&boxes, "b"),
                (start, 0., 60., 10.),
                "{mode} {rtl} {style}"
            );
        }
    }
}

#[test]
fn horizontal_formatting_contexts_align_inside_float_slot() {
    // 各类建立独立格式化上下文的定宽块在右浮动旁按可用区间对齐，不与浮动重叠。
    for (tag, elem) in [
        (
            "b",
            r#"<b style="display:flow-root;width:60px;height:10px;{extra}"></b>"#,
        ),
        (
            "b",
            r#"<b style="display:block;overflow:hidden;width:60px;height:10px;{extra}"></b>"#,
        ),
        (
            "b",
            r#"<b style="display:flex;width:60px;height:10px;{extra}"></b>"#,
        ),
        (
            "b",
            r#"<b style="display:grid;width:60px;height:10px;{extra}"></b>"#,
        ),
        (
            "table",
            r#"<table style="width:60px;height:10px;{extra}"><tr><td></td></tr></table>"#,
        ),
        (
            "svg",
            r#"<svg width="60" height="10" style="display:block;{extra}"></svg>"#,
        ),
        (
            "b",
            r#"<b style="display:block;writing-mode:vertical-rl;width:60px;height:10px;{extra}"></b>"#,
        ),
    ] {
        for (dir, extra, expected_x) in [
            ("direction:rtl", "", 100.),
            ("", "margin:0 auto", 50.),
            ("", "margin-left:auto", 100.),
        ] {
            let block = elem.replace("{extra}", extra);
            let (boxes, _) = logical(
                "horizontal-tb",
                &format!(
                    r#"<div style="{dir}"><i style="float:right;width:40px;height:30px"></i>{block}</div>"#
                ),
            );
            assert_eq!(
                find(&boxes, tag),
                (expected_x, 0., 60., 10.),
                "{tag} {dir} {extra}"
            );
        }
    }

    // 百分比宽度与边距仍按 200px 原包含块解析，对齐则落在 0–160 区间内。
    let (boxes, _) = logical(
        "horizontal-tb",
        r#"<div style="direction:rtl"><i style="float:right;width:40px;height:30px"></i><b style="display:flow-root;width:30%;padding-left:5%;height:10px"></b></div>"#,
    );
    assert_eq!(find(&boxes, "b"), (90., 0., 70., 10.));
    let (boxes, _) = logical(
        "horizontal-tb",
        r#"<i style="float:right;width:40px;height:30px"></i><b style="display:flow-root;padding-left:10%"><p style="height:10px"></p></b>"#,
    );
    assert_eq!(find(&boxes, "b"), (0., 0., 160., 10.));
    assert_eq!(find(&boxes, "p"), (20., 0., 140., 10.));

    // 正外边距可与浮动区域重叠：右外边距 5%（10px）< 浮动 40px 时边框盒紧贴 160；
    // 右外边距 50px > 浮动 40px 时与右缘保持 50px 间距（边框盒在 90–150）。
    let (boxes, _) = logical(
        "horizontal-tb",
        r#"<div style="direction:rtl"><i style="float:right;width:40px;height:30px"></i><b style="display:flow-root;width:60px;margin-right:5%;height:10px"></b></div>"#,
    );
    assert_eq!(find(&boxes, "b"), (100., 0., 60., 10.));
    let (boxes, _) = logical(
        "horizontal-tb",
        r#"<div style="direction:rtl"><i style="float:right;width:40px;height:30px"></i><b style="display:flow-root;width:60px;margin-right:50px;height:10px"></b></div>"#,
    );
    assert_eq!(find(&boxes, "b"), (90., 0., 60., 10.));

    // 放不进浮动旁时移到浮动之下，并按完整 200px 包含块对齐。
    for (dir, extra, expected_x) in [("direction:rtl", "", 30.), ("", "margin-inline:auto", 15.)] {
        let (boxes, _) = logical(
            "horizontal-tb",
            &format!(
                r#"<div style="{dir}"><i style="float:right;width:40px;height:30px"></i><b style="display:flow-root;width:170px;height:10px;{extra}"></b></div>"#
            ),
        );
        assert_eq!(find(&boxes, "b"), (expected_x, 30., 170., 10.));
    }

    // 虽比机会窄，但对侧外边距把边框盒推到浮动上时，同样移到浮动之下避免重叠。
    let (boxes, _) = logical(
        "horizontal-tb",
        r#"<i style="float:right;width:40px;height:30px"></i><b style="display:flow-root;margin-left:50px;width:150px;height:10px"></b>"#,
    );
    assert_eq!(find(&boxes, "b"), (50., 30., 150., 10.));
    let (boxes, _) = logical(
        "horizontal-tb",
        r#"<div style="direction:rtl"><i style="float:left;width:40px;height:30px"></i><b style="display:flow-root;margin-right:50px;width:150px;height:10px"></b></div>"#,
    );
    assert_eq!(find(&boxes, "b"), (0., 30., 150., 10.));

    // 下方有更宽的右浮动从侧面伸入时，按整个块向高度对应的更窄区间（0–120）对齐。
    for (dir, extra, expected_x) in [("direction:rtl", "", 60.), ("", "margin-inline:auto", 30.)] {
        let (boxes, _) = logical(
            "horizontal-tb",
            &format!(
                r#"<div style="{dir}"><i style="float:right;width:40px;height:10px"></i><i style="float:right;clear:right;width:80px;height:20px"></i><b style="display:flow-root;width:60px;height:20px;{extra}"></b></div>"#
            ),
        );
        assert_eq!(find(&boxes, "b"), (expected_x, 0., 60., 20.));
    }

    // 仅有右浮动时，负左外边距不碰到任何浮动，留在浮动旁边。
    let (boxes, _) = logical(
        "horizontal-tb",
        r#"<i style="float:right;width:40px;height:30px"></i><b style="display:flow-root;margin-left:-10px;width:60px;height:10px"></b>"#,
    );
    assert_eq!(find(&boxes, "b"), (-10., 0., 60., 10.));
}

#[test]
fn nested_float_avoidance_stays_bounded() {
    // 每层都要试排两次：不限制重排层数时是 2^40 次。
    let mut body = String::new();
    for _ in 0..40 {
        body += r#"<i style="inline-size:2px;block-size:5px"></i><i style="float:right;clear:left;inline-size:9px;block-size:5px"></i><div style="display:flow-root"><p style="block-size:2px"></p>"#;
    }
    let (boxes, _) = logical("vertical-rl", &body);
    assert_eq!(boxes.iter().filter(|(tag, _)| tag == "div").count(), 40);
}

#[test]
fn float_alone_in_an_inline_box_with_edges_is_placed_once() {
    // CSS 2.1 §9.5：浮动属于段落的块格式化上下文，贴段落的内容边；只有盒边的行内盒移动时不带走它。
    for mode in WRITING_MODES {
        for edge in ["border:1px solid", "padding:3px", "margin:0 4px"] {
            // 首字 40px，紧随其后的正文在它旁边。段落从 50 开始。
            let (boxes, text) = logical(
                mode,
                &format!(
                    r#"<div style="block-size:50px"></div><p><span style="{edge}">X</span>YZ</p>"#
                ),
            );
            assert_eq!(find(&boxes, "p"), (0., 50., 200., 20.), "{mode} {edge}");
            assert_eq!(find(&text, "X"), (0., 50., 40., 40.), "{mode} {edge}");
            assert_eq!(find(&text, "Y").1, 50., "{mode} {edge}");
            assert!(find(&text, "Y").0 >= 40., "{mode} {edge}");
            // 普通浮动在段中：前面的字也让到它之后，浮动仍在行首。
            let (boxes, text) = logical(
                mode,
                &format!(
                    r#"<div style="block-size:50px"></div><section>AB<span style="{edge}"><i>X</i></span>YZ</section>"#
                ),
            );
            assert_eq!(find(&boxes, "i"), (0., 50., 20., 20.), "{mode} {edge}");
            assert_eq!(find(&text, "X"), (0., 50., 20., 20.), "{mode} {edge}");
            assert_eq!(find(&text, "A"), (20., 50., 20., 20.), "{mode} {edge}");
        }
    }
}

#[test]
fn beside_a_float_percentage_padding_stays_zero_in_the_intrinsic_width() {
    // CSS Sizing 3 §5.2.1：求浮动的内在宽度时项目的百分比内边距按 0 计，宽度只来自 48px 的
    // 子盒；内边距随后按 48px 解析为每边 36px，高 72px。浮动旁的断行会反复排版这个浮动，
    // 每一轮都要得到同一结果。
    for display in ["flex", "grid"] {
        let flow = container(&format!(
            r#"x<div style="display:{display};float:left"><div style="padding:75%"></div><div style="width:48px"></div></div>"#
        ));
        let rect = flow.children[0].rect;
        assert_eq!((rect.width, rect.height), (48., 72.), "{display}");
        let flow = container(&format!(
            r#"<div style="writing-mode:vertical-rl;height:200px">x<div style="display:{display};float:left"><div style="padding:75%"></div><div style="height:48px"></div></div></div>"#
        ));
        let rect = flow.children[0].children[0].rect;
        assert_eq!((rect.width, rect.height), (72., 48.), "vertical {display}");
    }
}
