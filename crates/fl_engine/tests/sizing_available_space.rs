//! 可用空间、百分比基准与首选尺寸各有来源（CSS Sizing 3 §3.2、§5，CSS Writing Modes 3 §7.3.1）。
//! Ahem 每个字形前进 16px，行高 24px："aa b c" 的最小内容尺寸为 32px（三行），最大为 96px（一行），
//! 64px 时排成两行。
use fl_engine::{
    glyph_metrics::{with_backend, GlyphMetricsBackend},
    render_html,
    style::MatrixInjection,
    RenderOptions,
};
use std::path::Path;

/// 每组（父盒样式, 子盒样式）的子盒边框盒，`[x, y, 宽, 高]`，坐标相对父盒边框盒。
fn boxes(cases: &[(&str, &str)]) -> Vec<[f64; 4]> {
    let sections: Vec<_> = cases
        .iter()
        .map(|(parent, child)| (*parent, format!("<div style='{child}'>aa b c</div>")))
        .collect();
    children(&sections).into_iter().map(|c| c[0]).collect()
}

/// 每组（父盒样式, 内容）中各子元素的边框盒。
fn children(cases: &[(&str, String)]) -> Vec<Vec<[f64; 4]>> {
    let dump = render(cases);
    let sections = &dump.root.children[1].children;
    assert_eq!(sections.len(), cases.len());
    sections
        .iter()
        .map(|s| {
            s.children
                .iter()
                .map(|c| c.rect)
                .map(|r| [r.x - s.rect.x, r.y - s.rect.y, r.width, r.height])
                .collect()
        })
        .collect()
}

fn render(cases: &[(&str, String)]) -> fl_tree::LayoutDump {
    let mut html = String::from(
        r#"<!doctype html><style>
        @font-face {font-family:Ahem;src:url(tests/corpus/assets/ahem.woff)}
        body {margin:0} section {font:16px/24px Ahem}
        </style><body>"#,
    );
    for (parent, content) in cases {
        html += &format!("<section style='{parent}'>{content}</section>");
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let options = RenderOptions {
        case_id: "unit/sizing-space.html".into(),
        viewport_width: 360.,
        viewport_height: 640.,
        device_pixel_ratio: 2.,
        font_size_px: 16.,
        line_height: "normal".into(),
        matrix_injection: MatrixInjection::Layer,
        hyphen_data_dir: None,
        resource_root: Some(root.to_owned()),
    };
    with_backend(GlyphMetricsBackend::Exact, || {
        render_html(&html, root, &options).unwrap().layout_dump
    })
}

/// 首个子元素之下第一个元素的边框盒，坐标为页面坐标。
fn children_of_first(parent: &str, html: &str) -> [f64; 4] {
    let r = render(&[(parent, html.to_owned())]).root.children[1].children[0].children[0].children
        [0]
    .rect;
    [r.x, r.y, r.width, r.height]
}

fn check_sizes(cases: &[(&str, &str, [f64; 2])]) {
    let inputs: Vec<_> = cases.iter().map(|c| (c.0, c.1)).collect();
    let actual: Vec<_> = boxes(&inputs).iter().map(|r| [r[2], r[3]]).collect();
    let expected: Vec<_> = cases.iter().map(|c| c.2).collect();
    assert_eq!(actual, expected, "{cases:#?}");
}

#[test]
fn block_axis_keywords_of_positioned_boxes_do_not_stretch_between_insets() {
    let vertical = "writing-mode:vertical-rl;width:150px;height:80px;position:relative";
    let horizontal = "writing-mode:horizontal-tb;width:150px;height:80px;position:relative";
    // 80px 高容得下 "aa b"，共两列。
    for parent in [vertical, horizontal] {
        for key in ["min-content", "max-content", "fit-content"] {
            let v = format!("position:absolute;inset:0;writing-mode:vertical-rl;width:{key}");
            check_sizes(&[(parent, &v, [48., 80.])]);
            let h = format!("position:absolute;inset:0;writing-mode:horizontal-tb;height:{key}");
            check_sizes(&[(parent, &h, [150., 24.])]);
        }
        check_sizes(&[
            (
                parent,
                "position:absolute;inset:0;writing-mode:vertical-rl",
                [150., 80.],
            ),
            (
                parent,
                "position:absolute;inset:0;writing-mode:horizontal-tb",
                [150., 80.],
            ),
        ]);
    }
}

#[test]
fn grid_minimum_contribution_of_fit_content_is_min_content() {
    let row = "width:64px;height:120px;display:grid";
    let col = "writing-mode:vertical-lr;width:120px;height:64px;display:grid";
    check_sizes(&[
        (row, "min-width:fit-content", [64., 120.]),
        (row, "width:fit-content;min-width:fit-content", [64., 120.]),
        (row, "min-width:max-content", [96., 120.]),
        (col, "min-height:fit-content", [120., 64.]),
        (
            col,
            "height:fit-content;min-height:fit-content",
            [120., 64.],
        ),
        (col, "min-height:max-content", [120., 96.]),
    ]);
}

#[test]
fn orthogonal_limits_fit_the_initial_containing_block_not_the_preferred_size() {
    let auto = "width:240px";
    let definite = "width:240px;height:80px";
    check_sizes(&[
        (
            auto,
            "writing-mode:vertical-rl;height:20px;min-height:fit-content",
            [24., 96.],
        ),
        (
            auto,
            "writing-mode:vertical-rl;height:60px;min-height:fit-content",
            [24., 96.],
        ),
        (
            definite,
            "writing-mode:vertical-rl;height:20px;min-height:fit-content",
            [48., 80.],
        ),
        (
            definite,
            "writing-mode:vertical-rl;height:200px;max-height:fit-content",
            [48., 80.],
        ),
    ]);
}

#[test]
fn orthogonal_tables_resolve_limits_against_the_containing_block() {
    let auto = "width:80px";
    let definite = "width:80px;height:80px";
    check_sizes(&[
        (
            definite,
            "display:table;writing-mode:vertical-rl;height:20px;min-height:fit-content",
            [48., 80.],
        ),
        (
            definite,
            "display:table;writing-mode:vertical-rl;height:200px;max-height:fit-content",
            [48., 80.],
        ),
        // 可用空间是外边距盒：80 − 2×8 = 64，仍为两列。
        (
            definite,
            "display:table;writing-mode:vertical-rl;margin:8px 0;height:20px;min-height:fit-content",
            [48., 64.],
        ),
        // 百分比只相对包含块求一次。
        (
            definite,
            "display:table;writing-mode:vertical-rl;height:50%",
            [72., 40.],
        ),
        // CSS Writing Modes 4 §7.3.1：包含块高度不确定时以初始包含块的 640px 为基准。
        (
            auto,
            "display:table;writing-mode:vertical-rl;height:50%",
            [24., 320.],
        ),
    ]);
}

/// CSS Writing Modes 4 §7.3.1：包含块在正交盒行内轴上不确定时，百分比与自动尺寸都改用后备约束，
/// 即包含块 max 尺寸（以 min 尺寸为下限）与初始包含块尺寸中的较小者。
#[test]
fn orthogonal_percentages_fall_back_to_the_initial_containing_block() {
    for display in ["block", "table"] {
        let child = |rule: &str| format!("display:{display};writing-mode:vertical-rl;{rule}");
        let cases = [
            ("width:240px", "height:10%", [48., 64.]),
            ("width:240px", "height:50%", [24., 320.]),
            ("width:240px", "max-height:10%", [48., 64.]),
            ("width:240px", "min-height:50%", [24., 320.]),
            ("width:240px;max-height:128px", "height:50%", [48., 64.]),
            // max 小于 min 时以 min 为准：200 的一半。
            (
                "width:240px;max-height:100px;min-height:200px",
                "height:50%",
                [24., 100.],
            ),
            // 只有 min 尺寸时它不抬高初始包含块尺寸。
            ("width:240px;min-height:700px", "height:50%", [24., 320.]),
        ];
        for (parent, rule, size) in cases {
            check_sizes(&[(parent, &child(rule), size)]);
        }
    }
    // 后备约束只取固定的 max 尺寸：百分比 max 不缩小可用空间，仍排成一列。
    let percent_max = "<div style='max-height:32%'>\
        <div style='writing-mode:vertical-rl'>aa b c</div></div>";
    let r = children_of_first("width:240px;height:200px", percent_max);
    assert_eq!([r[2], r[3]], [24., 96.]);
    // 竖排包含块中的横排盒同一口径，初始包含块宽 360px。
    let vertical = "writing-mode:vertical-rl;height:240px";
    check_sizes(&[
        (
            vertical,
            "writing-mode:horizontal-tb;width:50%",
            [180., 24.],
        ),
        (
            "writing-mode:vertical-rl;height:240px;max-width:64px",
            "writing-mode:horizontal-tb",
            [64., 48.],
        ),
        (
            "writing-mode:vertical-rl;height:240px;max-width:128px",
            "writing-mode:horizontal-tb;width:50%",
            [64., 48.],
        ),
    ]);
}

/// 弹性容器块尺寸不确定时，正交项目的百分比同样取后备约束；网格行轨道未定时百分比是循环的，
/// 求轨道贡献按 auto，再以轨道尺寸 96px 为基准（CSS Sizing 3 §5.2.1）。
#[test]
fn orthogonal_items_resolve_percentages_against_their_available_space() {
    let row = "width:240px;display:flex";
    let column = "width:240px;display:flex;flex-direction:column";
    let v = "writing-mode:vertical-rl;";
    let cases = [
        (row, "height:50%", [24., 320.]),
        (row, "max-height:10%", [48., 64.]),
        (column, "height:50%", [240., 320.]),
        (column, "min-height:50%", [240., 320.]),
        (column, "max-height:10%", [240., 64.]),
        (column, "flex-basis:50%", [240., 320.]),
        ("width:240px;display:grid", "height:50%", [240., 48.]),
    ];
    for (parent, rule, size) in cases {
        check_sizes(&[(parent, &format!("{v}{rule}"), size)]);
    }
    check_sizes(&[(
        "writing-mode:vertical-rl;height:240px;display:grid",
        "writing-mode:horizontal-tb;width:50%",
        [48., 240.],
    )]);
}

#[test]
fn definite_block_sizes_offered_to_orthogonal_boxes_are_limited() {
    let limited = "width:240px;height:20px;min-height:80px";
    // 百分比也以受 min 约束后的 80 为基准（CSS 2.1 §10.5、§10.7）。
    check_sizes(&[
        (limited, "writing-mode:vertical-rl;height:100%", [48., 80.]),
        (limited, "height:100%", [240., 80.]),
        (
            "writing-mode:vertical-rl;height:240px;width:20px;min-width:80px",
            "width:100%",
            [80., 240.],
        ),
    ]);
    // 包含块的使用尺寸是 max(20, 80) = 80。
    check_sizes(&[
        (
            "width:240px;height:20px;min-height:80px",
            "writing-mode:vertical-rl",
            [48., 80.],
        ),
        (
            "writing-mode:vertical-rl;height:240px;width:20px;min-width:80px",
            "writing-mode:horizontal-tb",
            [80., 48.],
        ),
    ]);
}

#[test]
fn parent_assigned_table_sizes_are_not_limited_again() {
    // 偏移 40 之后可用 40，min 端 fit-content 为 40；不得再按整个包含块放宽到 64 或 80。
    check_sizes(&[
        (
            "position:relative;width:80px;height:80px",
            "display:table;position:absolute;left:40px;width:20px;min-width:fit-content",
            [40., 72.],
        ),
        (
            "position:relative;width:80px;height:80px",
            "display:table;position:absolute;top:40px;writing-mode:vertical-rl;height:20px;min-height:fit-content",
            [72., 40.],
        ),
    ]);
}

#[test]
fn orthogonal_column_flex_items_shrink_to_their_min_content_width() {
    let parent =
        "writing-mode:vertical-lr;width:64px;height:120px;display:flex;flex-direction:column";
    // 自动最小尺寸 min(96, 32) = 32，可收缩到容器宽；容器窄于 32 时停在 32。
    let narrow =
        "writing-mode:vertical-lr;width:20px;height:120px;display:flex;flex-direction:column";
    check_sizes(&[
        (
            parent,
            "writing-mode:horizontal-tb;width:max-content",
            [64., 120.],
        ),
        (parent, "writing-mode:horizontal-tb;width:96px", [64., 120.]),
        (parent, "writing-mode:horizontal-tb", [64., 120.]),
        (
            parent,
            "writing-mode:horizontal-tb;width:96px;flex-shrink:0",
            [96., 120.],
        ),
        (narrow, "writing-mode:horizontal-tb;width:96px", [32., 120.]),
    ]);
}

#[test]
fn in_flow_flex_and_grid_containers_resolve_inline_keywords() {
    let parent = "width:64px;height:240px";
    let mut cases = Vec::new();
    for display in ["flex", "grid"] {
        cases.push((
            format!("display:{display};width:min-content"),
            [0., 32., 72.],
        ));
        cases.push((
            format!("display:{display};width:max-content"),
            [0., 96., 24.],
        ));
        cases.push((
            format!("display:{display};width:fit-content"),
            [0., 64., 48.],
        ));
        cases.push((
            format!("display:{display};width:12px;min-width:min-content"),
            [0., 32., 72.],
        ));
        cases.push((
            format!("display:{display};max-width:min-content"),
            [0., 32., 72.],
        ));
        // 剩余 32px 由两侧 auto 外边距均分。
        cases.push((
            format!("display:{display};margin:0 auto;width:min-content"),
            [16., 32., 72.],
        ));
    }
    let inputs: Vec<_> = cases.iter().map(|c| (parent, c.0.as_str())).collect();
    for (r, (child, expected)) in boxes(&inputs).iter().zip(&cases) {
        assert_eq!([r[0], r[2], r[3]], *expected, "{child}");
    }
}

#[test]
fn percentage_padding_of_orthogonal_boxes_uses_the_containing_inline_size_once() {
    // CSS Box 3 §4：四边都以包含块行内尺寸为基准。
    let horizontal = "width:80px;height:80px";
    let vertical = "writing-mode:vertical-lr;width:240px;height:200px";
    check_sizes(&[
        // 内边距 8，可用高 64，两列。
        (
            horizontal,
            "writing-mode:vertical-lr;padding:10%",
            [64., 80.],
        ),
        (
            horizontal,
            "writing-mode:vertical-lr;padding:10%;float:left",
            [64., 80.],
        ),
        (
            horizontal,
            "writing-mode:vertical-lr;padding:10%;display:inline-block",
            [64., 80.],
        ),
        (
            horizontal,
            "writing-mode:vertical-lr;padding:10%;display:table",
            [64., 80.],
        ),
        (
            "width:240px;height:64px",
            "display:flex;padding:10%;writing-mode:vertical-rl;height:min-content",
            [120., 80.],
        ),
        // 竖排父盒的行内尺寸是高度：内边距 20。
        (
            vertical,
            "writing-mode:vertical-lr;padding:10%;display:inline-block",
            [64., 136.],
        ),
        (
            vertical,
            "writing-mode:horizontal-tb;padding:10%",
            [136., 64.],
        ),
        (
            vertical,
            "writing-mode:horizontal-tb;padding:10%;display:inline-block",
            [136., 64.],
        ),
    ]);
}

#[test]
fn vertical_auto_height_of_positioned_boxes_excludes_insets() {
    let parent = "writing-mode:vertical-rl;width:80px;height:80px;position:relative";
    let child = "position:absolute;left:6px;writing-mode:vertical-rl;";
    let cases = [
        ("top:10px", [6., 10., 48., 70.]),
        ("top:10px;height:fit-content", [6., 10., 48., 70.]),
        ("bottom:10px", [6., 0., 48., 70.]),
        // 80 − 10 − 2×4 = 62，仍容得下 "aa" 与 "b c" 两列。
        ("top:10px;margin:4px 8px", [14., 14., 48., 62.]),
        ("top:10px;display:table", [6., 10., 48., 70.]),
        // 可用 20 小于最小内容 32。
        ("top:60px", [6., 60., 72., 32.]),
    ]
    .map(|(rule, r)| (format!("{child}{rule}"), r));
    let inputs: Vec<_> = cases.iter().map(|c| (parent, c.0.as_str())).collect();
    for (r, (rule, expected)) in boxes(&inputs).iter().zip(&cases) {
        assert_eq!(r, expected, "{rule}");
    }
}

#[test]
fn vertical_floats_apply_each_margin_once() {
    let percent = "writing-mode:vertical-lr;width:64px;height:120px";
    let rl = "writing-mode:vertical-rl;width:64px;height:120px";
    let fixed = "writing-mode:vertical-lr;width:150px;height:64px";
    let cases = [
        // 120 的 10% 为 12；可用高 96 恰好一列。
        (
            percent,
            "float:left;writing-mode:vertical-lr;margin:10%;max-height:max-content",
            [12., 12., 24., 96.],
        ),
        (
            percent,
            "float:left;writing-mode:vertical-lr;margin:10%",
            [12., 12., 24., 96.],
        ),
        // 块起始在右：64 − 12 − 24 = 28。
        (
            rl,
            "float:left;writing-mode:vertical-rl;margin:10%",
            [28., 12., 24., 96.],
        ),
        (
            fixed,
            "float:left;writing-mode:horizontal-tb;margin:4px 8px;width:min-content",
            [8., 4., 32., 72.],
        ),
        (
            fixed,
            "float:left;writing-mode:horizontal-tb;margin:4px 8px;width:32px",
            [8., 4., 32., 72.],
        ),
        (
            percent,
            "float:left;writing-mode:horizontal-tb;margin:10%;width:32px",
            [12., 12., 32., 72.],
        ),
    ];
    let inputs: Vec<_> = cases.iter().map(|c| (c.0, c.1)).collect();
    for (r, (_, rule, expected)) in boxes(&inputs).iter().zip(&cases) {
        assert_eq!(r, expected, "{rule}");
    }
}

#[test]
fn percentage_margins_of_vertical_floats_push_the_following_float() {
    // 第一个浮动的外边距盒为 48×120，占满列高；第二个浮动只能从其后开始。
    let html = "<div style='float:left;margin:10%;height:96px;width:24px'></div>\
                <div style='float:left;height:40px;width:24px'></div>";
    let parent = "writing-mode:vertical-lr;width:150px;height:120px";
    assert_eq!(
        children(&[(parent, html.to_owned())])[0],
        [[12., 12., 24., 96.], [48., 0., 24., 40.]]
    );
}

/// CSS Writing Modes 4 §7.3：正交后代的行内尺寸取自定位盒的块尺寸，因此定位盒的自动行内尺寸
/// 要在块尺寸（含两侧偏移拉伸与 min/max）确定之后求。
#[test]
fn positioned_boxes_fix_their_block_size_before_measuring_orthogonal_content() {
    let v = "writing-mode:vertical-rl;position:absolute;";
    let h = "position:absolute;";
    let cases = [
        // 300 − 220 = 80：横排内容两行，高 48。
        (v, "left:0;right:220px", [80., 48.]),
        (v, "left:0;right:220px;top:5px", [80., 48.]),
        (v, "left:0;right:220px;height:fit-content", [80., 48.]),
        (v, "left:0;right:220px;display:flex", [80., 48.]),
        (v, "left:0;right:220px;display:grid", [80., 48.]),
        // 300 − 268 = 32：三行。
        (v, "left:0;right:268px", [32., 72.]),
        (v, "left:0;right:0;max-width:80px", [80., 48.]),
        (v, "top:5px;width:20px;min-width:75px", [75., 48.]),
        (v, "left:0;max-width:80px", [80., 48.]),
        // 横排定位盒的块轴是高度：100 − 20 = 80 容得下 "aa b"，两列。
        (h, "top:0;bottom:20px", [48., 80.]),
        (h, "top:0;bottom:20px;width:fit-content", [48., 80.]),
        (h, "top:0;height:20px;min-height:75px", [48., 75.]),
    ];
    let parent = "width:300px;height:100px;position:relative";
    let sections: Vec<_> = cases
        .iter()
        .map(|(base, rule, _)| {
            let inner = if *base == v {
                "horizontal-tb"
            } else {
                "vertical-rl"
            };
            let html = format!(
                "<div style='{base}{rule}'><div style='writing-mode:{inner}'>aa b c</div></div>"
            );
            (parent, html)
        })
        .collect();
    for (r, (_, rule, expected)) in children(&sections).iter().zip(&cases) {
        assert_eq!([r[0][2], r[0][3]], *expected, "{rule}");
    }
}

/// CSS Flexbox 1 §4.5：有比例的项目，内容尺寸建议含由确定交叉尺寸换算的主尺寸，不得收缩到其下。
#[test]
fn orthogonal_column_flex_items_keep_their_transferred_size() {
    let column = |w: u32| {
        format!(
            "writing-mode:vertical-lr;width:{w}px;height:120px;display:flex;flex-direction:column"
        )
    };
    let item = |rule: &str, text: &str| {
        format!("<div style='writing-mode:horizontal-tb;{rule}'>{text}</div>")
    };
    let ratio = "aspect-ratio:2;height:75px";
    let cases = [
        (column(64), item(ratio, "aa bbb"), [150., 75.]),
        (column(100), item(ratio, ""), [150., 75.]),
        // 拉伸后的交叉尺寸 120 同样确定。
        (column(100), item("aspect-ratio:2", ""), [240., 120.]),
        // 指定尺寸建议 96 小于换算值；min-width:0 时没有自动最小尺寸。
        (
            column(64),
            item("aspect-ratio:2;height:75px;width:96px", ""),
            [96., 75.],
        ),
        (
            column(64),
            item("aspect-ratio:2;height:75px;min-width:0", ""),
            [64., 75.],
        ),
    ];
    for (parent, html, expected) in cases {
        let r = children(&[(&parent, html.clone())])[0][0];
        assert_eq!([r[2], r[3]], expected, "{html}");
    }
}

/// #501 回归：横排 column 弹性容器里的正交竖排比例项目，交叉尺寸（物理宽度）确定时
/// 按比例换算主尺寸（物理高度），并作为自动最小尺寸的转移尺寸建议。
#[test]
fn horizontal_column_flex_orthogonal_vertical_ratio_items() {
    let column = |h: u32| format!("width:120px;height:{h}px;display:flex;flex-direction:column");
    let item = |rule: &str, text: &str| {
        format!("<div style='writing-mode:vertical-rl;{rule}'>{text}</div>")
    };
    let ratio = "aspect-ratio:1/2;width:75px";
    let cases = [
        // #501 最小复现：75×150。
        (column(200), item(ratio, ""), [75., 150.]),
        // vertical-lr 对称、容器高度 auto 时随项目撑高到 150。
        (
            "width:120px;display:flex;flex-direction:column".to_owned(),
            "<div style='writing-mode:vertical-lr;aspect-ratio:1/2;width:75px'></div>".to_owned(),
            [75., 150.],
        ),
        // 含文本且容器偏矮：转移尺寸 150 作为自动最小尺寸，不收缩到 64。
        (column(64), item(ratio, "aa bbb"), [75., 150.]),
        // 单行拉伸：交叉尺寸 120 确定，换算主尺寸 240；min-height:0 时收缩到 200。
        (column(200), item("aspect-ratio:1/2", ""), [120., 240.]),
        (
            column(200),
            item("aspect-ratio:1/2;min-height:0", ""),
            [120., 200.],
        ),
        // 指定尺寸建议 96 小于换算值 150；min-height:0 时无自动最小尺寸，收缩到 64。
        (
            column(64),
            item("aspect-ratio:1/2;width:75px;height:96px", ""),
            [75., 96.],
        ),
        (
            column(64),
            item("aspect-ratio:1/2;width:75px;min-height:0", ""),
            [75., 64.],
        ),
        // 百分比交叉宽度与 max-width 约束后的拉伸交叉尺寸。
        (column(200), item("aspect-ratio:1/2;width:50%", ""), [60., 120.]),
        (
            column(200),
            item("aspect-ratio:1/2;max-width:50px", ""),
            [50., 100.],
        ),
        // border-box 与 content-box 比例换算。
        (
            column(200),
            item(
                "aspect-ratio:1/2;width:75px;padding:10px 5px;border:2px solid;box-sizing:border-box",
                "",
            ),
            [75., 150.],
        ),
        (
            column(200),
            item(
                "aspect-ratio:1/2;width:75px;padding:10px 5px;border:2px solid",
                "",
            ),
            [89., 174.],
        ),
        // 多行显式宽度仍确定；不拉伸且宽度 auto 时交叉尺寸不确定，空盒为 0×0，
        // 仅给确定高度时按比例反推宽度 75×150。
        (
            "width:120px;height:200px;display:flex;flex-direction:column;flex-wrap:wrap".to_owned(),
            item(ratio, ""),
            [75., 150.],
        ),
        (
            "width:120px;height:200px;display:flex;flex-direction:column;align-items:flex-start"
                .to_owned(),
            item("aspect-ratio:1/2", ""),
            [0., 0.],
        ),
        (
            "width:120px;height:200px;display:flex;flex-direction:column;align-items:flex-start"
                .to_owned(),
            item("aspect-ratio:1/2;height:150px", ""),
            [75., 150.],
        ),
    ];
    for (parent, html, expected) in cases {
        let r = children(&[(&parent, html.clone())])[0][0];
        assert_eq!([r[2], r[3]], expected, "{parent} :: {html}");
    }
}

/// 自动最小主尺寸只在需要时才求，结果与逐项求值相同。
#[test]
fn orthogonal_column_flex_items_honor_the_automatic_minimum_when_needed() {
    let column = |w: u32| {
        format!(
            "writing-mode:vertical-lr;width:{w}px;height:120px;display:flex;flex-direction:column"
        )
    };
    let item = |rule: &str| format!("<div style='writing-mode:horizontal-tb;{rule}'>aa b c</div>");
    // 基准 0 小于 min-content 32。
    let basis = children(&[(&column(200), item("flex-basis:0"))]);
    assert_eq!(basis[0][0], [0., 0., 32., 120.]);
    // 80 装不下 96 + 40：可收缩的一项让出 56 到 40，仍不低于 32。
    let fixed = "<div style='width:40px;flex-shrink:0'></div>";
    let shrink = children(&[
        (&column(80), item("width:96px") + fixed),
        (&column(60), item("width:96px") + fixed),
    ]);
    assert_eq!(shrink[0], [[0., 0., 40., 120.], [40., 0., 40., 120.]]);
    // 60 − 40 = 20 低于 32，停在 32。
    assert_eq!(shrink[1], [[0., 0., 32., 120.], [32., 0., 40., 120.]]);
}

/// 求自动最小尺寸会重建文字簇；项目被它挡住而没有收缩时，文字矩形仍须是实排结果。
#[test]
fn measuring_the_automatic_minimum_keeps_the_text_of_the_item() {
    let section = |w: u32, rule: &str| {
        (
            format!(
                "writing-mode:vertical-lr;width:{w}px;height:120px;display:flex;\
                 flex-direction:column"
            ),
            format!("<div style='writing-mode:horizontal-tb;{rule}'>aaaaaa bb</div>"),
        )
    };
    // min-content 与指定宽度同为 96，收缩不动；基准 0 则直接取 96。
    let cases = [section(64, "width:96px"), section(96, "flex-basis:0")];
    let inputs: Vec<_> = cases.iter().map(|c| (c.0.as_str(), c.1.clone())).collect();
    let dump = render(&inputs);
    for (i, s) in dump.root.children[1].children.iter().enumerate() {
        let item = &s.children[0];
        assert_eq!(item.rect.width, 96.);
        let text = &item.texts[0];
        let first = text.clusters[0].rects[0];
        let last = text.clusters[8].rects[0];
        // 半行距 4：第一行 y = 4，第二行 y = 28。
        let y = s.rect.y;
        assert_eq!([first.x, first.y - y, first.width], [0., 4., 16.], "{i}");
        assert_eq!([last.x, last.y - y, last.width], [16., 28., 16.], "{i}");
    }
}

/// 竖排行内块的百分比外边距以包含块行内尺寸（高度）为基准，既计入列宽也参与定位。
#[test]
fn percentage_margins_offset_inline_blocks_in_vertical_lines() {
    let lr = "writing-mode:vertical-lr;height:200px";
    let rl = "writing-mode:vertical-rl;height:200px;width:200px";
    for mode in ["vertical-rl", "horizontal-tb"] {
        let child = |margin: &str| {
            format!("<div style='display:inline-block;writing-mode:{mode};height:80px;width:40px;margin:{margin}'></div>")
        };
        let sections = [
            (lr, child("10%")),
            (lr, child("20px")),
            // 上 20、右 40、下 0、左 10。
            (lr, child("10% 20% 0 5%")),
            (lr, child("20px 40px 0 10px")),
            (rl, child("10% 20% 0 5%")),
            (rl, child("20px 40px 0 10px")),
        ];
        let r = children(&sections);
        assert_eq!(r[0][0], [20., 20., 40., 80.], "{mode}");
        assert_eq!(r[2][0], [10., 20., 40., 80.], "{mode}");
        assert_eq!(r[4][0], [120., 20., 40., 80.], "{mode}");
        for pair in [[0, 1], [2, 3], [4, 5]] {
            assert_eq!(r[pair[0]], r[pair[1]], "{mode}");
        }
    }
}

/// CSS 2.1 §9.5.1 的逻辑对应：正交横排浮动在列内占用的是外边距盒的实际高度。
#[test]
fn horizontal_floats_in_vertical_flow_occupy_their_laid_out_height() {
    let parent = "width:64px;height:120px;writing-mode:vertical-lr";
    // 64px 宽排成两行，高 48：line-right 端为 120 − 48 = 72。
    let right = "<div style='float:right;writing-mode:horizontal-tb'>aa bbb</div>";
    // 外边距盒高 12 + 24 + 12 = 48，后一浮动从 48 起。
    let left = "<div style='float:left;writing-mode:horizontal-tb;margin:12px;width:24px'>a</div>\
                <div style='float:left;height:30px;width:24px'></div>";
    // 行内内容中间的浮动走逐列放置：第一列还剩 120 − 16 = 104，容得下 48。
    let inline = "a<span style='float:right;writing-mode:horizontal-tb;width:32px'>aa bb</span>";
    let r = children(&[
        (parent, right.to_owned()),
        (
            "width:150px;height:120px;writing-mode:vertical-lr",
            left.to_owned(),
        ),
        (parent, inline.to_owned()),
    ]);
    assert_eq!(r[0][0], [0., 72., 64., 48.]);
    assert_eq!(r[1], [[12., 12., 24., 24.], [0., 48., 24., 30.]]);
    assert_eq!(r[2][0], [0., 72., 32., 48.]);
}

/// CSS Writing Modes 4 §7.2：竖排盒的宽度是块尺寸，百分比以包含块的宽度为基准。横排包含块的
/// 宽度即使是 auto 也已确定（CSS 2.1 §10.3.3）。
#[test]
fn block_percentages_of_vertical_boxes_use_the_used_width_of_an_auto_container() {
    let v = "writing-mode:vertical-rl;height:40px;";
    let (half, min) = (format!("{v}width:50%"), format!("{v}min-width:25%"));
    let capped = format!("{v}width:200px;max-width:10%");
    check_sizes(&[
        ("width:240px", &half, [120., 40.]),
        ("", &half, [180., 40.]),
        ("", &min, [90., 40.]),
        ("", &capped, [36., 40.]),
        ("padding:0 30px", &half, [150., 40.]),
        // 分栏的包含块是列盒：(360 − 40) / 2 = 160。
        ("columns:2;column-gap:40px", &half, [80., 40.]),
    ]);
    // 收缩包裹的宽度 48 由实排决定，自动宽度的中间层同样确定。
    let r = children_of_first(
        "",
        "<div style='margin:0 60px'><div style='writing-mode:vertical-rl;height:40px;width:50%'></div></div>",
    );
    assert_eq!([r[2], r[3]], [120., 40.]);
    let r = children_of_first(
        "",
        "<div style='float:left;width:fit-content'><div style='writing-mode:vertical-rl;height:40px;width:50%'></div><p style='margin:0;width:48px'></p></div>",
    );
    assert_eq!([r[2], r[3]], [24., 40.]);
}
