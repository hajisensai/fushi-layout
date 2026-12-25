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
    let dump = with_backend(GlyphMetricsBackend::Exact, || {
        render_html(&html, root, &options).unwrap().layout_dump
    });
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
        // 百分比只相对包含块求一次；包含块高度不确定时按 auto，取最大内容 96px。
        (
            definite,
            "display:table;writing-mode:vertical-rl;height:50%",
            [72., 40.],
        ),
        (
            auto,
            "display:table;writing-mode:vertical-rl;height:50%",
            [24., 96.],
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
