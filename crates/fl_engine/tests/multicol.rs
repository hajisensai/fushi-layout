//! 多栏容器中第一栏的几何，和跨栏片段导出相互独立。
use fl_engine::{render_html, style::MatrixInjection, RenderOptions};
use fl_tree::BoxNode;
use std::path::Path;

fn layout(container: &str, children: &str) -> BoxNode {
    let html = format!(
        r#"<!DOCTYPE html><style>
        body {{ margin:0 }} section {{ width:320px; height:140px; column-fill:auto; {container} }}
        </style><section>{children}</section>"#
    );
    let opts = RenderOptions {
        case_id: "unit/multicol.html".into(),
        viewport_width: 480.,
        viewport_height: 640.,
        device_pixel_ratio: 1.,
        font_size_px: 16.,
        line_height: "normal".into(),
        matrix_injection: MatrixInjection::Layer,
        hyphen_data_dir: None,
        resource_root: Some(std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../.."
        ))),
    };
    let root = render_html(&html, Path::new("."), &opts)
        .unwrap()
        .layout_dump
        .root;
    root.children[1].children[0].clone()
}

#[test]
fn column_boxes_are_independent_formatting_contexts() {
    for css in ["column-width: 480px", "column-count:1", "columns: 2"] {
        let section = layout(css, "<div style='height:20px;margin:24px 0'></div>");
        assert_eq!(section.rect.y, 0., "{css}");
        assert_eq!(section.children[0].rect.y, 24., "{css}");
    }
    let section = layout(
        "columns:1; height:auto",
        "<div style='height:20px;margin:10px 0'></div>",
    );
    assert_eq!(section.rect.height, 40.);
}

#[test]
fn used_track_width_uses_count_width_and_resolved_gap() {
    for (css, expected) in [
        ("columns: 2", 152.),
        ("column-count:2;gap:5px 0", 160.),
        ("columns:2 80px;column-gap:10%", 144.),
        ("columns:90px 6;column-gap:10px", 100.),
        ("column-width:calc(50px + 40px);gap:10px", 100.),
        ("column-count:2;columns:auto", 320.),
        ("columns:2;columns:3 4;column-count:0", 152.),
        ("columns:2;column-gap:0;column-gap:normal", 152.),
    ] {
        let section = layout(css, "<div style='height:6px'></div>");
        assert_eq!(section.rect.width, 320., "{css}");
        assert_eq!(section.children[0].rect.width, expected, "{css}");
    }
}

#[test]
fn rtl_and_positioned_children_use_their_respective_containing_blocks() {
    let section = layout(
        "direction:rtl; position:relative; columns:2; column-gap:20px; padding:0 10px",
        "<div style='width:50%;height:16px'></div><aside style='position:absolute;top:0;left:0;width:50%;height:12px'></aside>",
    );
    assert_eq!(section.children[0].rect.width, 75.);
    assert_eq!(section.children[0].rect.x, 255.);
    assert_eq!(section.children[1].rect.x, 0.);
    assert_eq!(section.children[1].rect.width, 170.);
}

#[test]
fn avoid_moves_a_box_with_its_content_and_consumes_its_margin() {
    let section = layout(
        "columns:2;column-gap:20px;height:60px",
        "<div style='height:35px'></div><div style='break-inside:avoid;margin-top:5px'><div style='height:30px'></div></div><div style='height:12px'></div>",
    );
    assert_eq!(section.children[1].rect.x, 170.);
    assert_eq!(section.children[1].rect.y, 0.);
    assert_eq!(
        section.children[1].children[0].rect,
        section.children[1].rect
    );
    assert_eq!(section.children[2].rect.y, 30.);
}

#[test]
fn tall_avoid_paragraph_splits_at_real_lines_with_paint_and_following_box() {
    use fl_engine::display_list::DisplayItem;
    let opts = RenderOptions {
        case_id: "unit/columns-lines.html".into(),
        viewport_width: 360.,
        viewport_height: 640.,
        device_pixel_ratio: 1.,
        font_size_px: 16.,
        line_height: "normal".into(),
        matrix_injection: MatrixInjection::Layer,
        hyphen_data_dir: None,
        resource_root: Some(std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../.."
        ))),
    };
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus");
    let html = r#"<!doctype html><style>
      @font-face{font-family:Test;src:url(assets/ahem.woff)}
      body{margin:0}
      section{columns:2;column-gap:10px;column-fill:auto;width:90px;height:30px}
      p{font-family:Test;font-size:10px;line-height:10px;word-break:break-all;
        margin:0;break-inside:avoid;background-color:#112233}
    </style><section><p>XXXXXXXXXXXXXXXX</p><div style="height:5px"></div></section>"#;
    let out = render_html(html, &base, &opts).unwrap();
    let section = &out.layout_dump.root.children[1].children[0];
    let p = &section.children[0];
    // 四行分配为两行加两行，避免在第二列只剩一行。
    assert_eq!((p.rect.width, p.rect.height), (90., 30.));
    assert_eq!(
        (section.children[1].rect.x, section.children[1].rect.y),
        (50., 20.)
    );
    let clusters = &p.texts[0].clusters;
    assert_eq!(clusters.len(), 16);
    assert_eq!(clusters[0].rects[0].x, 0.);
    assert_eq!(clusters[8].rects[0].x, 50.);
    assert_eq!(clusters[8].rects[0].y, clusters[0].rects[0].y);
    let mut glyphs = Vec::new();
    let mut backgrounds = Vec::new();
    for item in &out.display_list.items {
        match item {
            DisplayItem::GlyphRun { glyphs: g, .. } => glyphs.extend(g),
            DisplayItem::FillRect {
                rect,
                color: [17, 34, 51, 255],
            } => backgrounds.push(rect.width),
            _ => {}
        }
    }
    assert_eq!(backgrounds, vec![40., 40.]);
    // fl-tree/2（Issue #43）：跨两栏的段落按栏序导出两段，与按段绘制的背景一致。
    let parts: Vec<(f64, f64)> = p.fragments.iter().map(|r| (r.x, r.width)).collect();
    assert_eq!(parts, [(0., 40.), (50., 40.)]);
    let bottom = p
        .fragments
        .iter()
        .map(|r| r.y + r.height)
        .fold(f64::MIN, f64::max);
    assert_eq!(bottom, p.rect.y + p.rect.height);
    assert!(section.fragments.is_empty());
    assert_eq!(glyphs.len(), 16);
    assert_eq!(glyphs[8].x, 50.);
    assert_eq!(glyphs[8].y, glyphs[0].y);
}

/// 取前两个子盒的 (x, y)。容器宽 320px、高 140px，两栏、栏距 20px，故第二栏起点 x = 170。
fn positions(container: &str, children: &str) -> Vec<(f64, f64)> {
    layout(container, children)
        .children
        .iter()
        .map(|c| (c.rect.x, c.rect.y))
        .collect()
}

#[test]
fn forced_column_breaks_use_every_spelling_and_ignore_page_values() {
    let two = "columns:2;column-gap:20px";
    for (first, second, expected) in [
        ("", "break-before:column", (170., 0.)),
        ("", "break-before:always", (170., 0.)),
        ("break-after:all", "", (170., 0.)),
        ("break-after:column", "break-before:right", (170., 0.)),
        ("break-after:page", "break-before:always", (170., 0.)),
        ("break-after:column", "", (170., 0.)),
        ("-webkit-column-break-after:always", "", (170., 0.)),
        ("", "-webkit-column-break-before:always", (170., 0.)),
        // 分栏上下文里页级取值不构成强制断点（Blink IsForcedBreakValue）。
        ("", "break-before:page", (0., 20.)),
        ("page-break-after:always", "", (0., 20.)),
        ("", "break-before:left", (0., 20.)),
        // 更高优先级的避免值不会抹掉另一侧的强制断点。
        ("break-after:avoid", "break-before:column", (170., 0.)),
    ] {
        let html = format!(
            "<div style='height:20px;{first}'></div><div style='height:20px;{second}'></div>"
        );
        assert_eq!(positions(two, &html)[1], expected, "{first} | {second}");
    }
}

#[test]
fn nested_all_breaks_through_outer_columns_in_continuous_media() {
    for (directive, expected) in [("always", 80.), ("all", 170.)] {
        let fragment = format!(
            "<article style='columns:2;column-gap:10px;column-fill:auto;height:100px'>\
             <div style='height:20px'></div>\
             <div style='height:20px;break-before:{directive}'></div></article>"
        );
        let out = layout("columns:2;column-gap:20px", &fragment);
        let r = out.children[0].children[1].rect;
        assert_eq!((r.x, r.y), (expected, 0.), "{directive}");
    }
}

#[test]
fn forced_break_propagates_from_first_and_last_children() {
    let two = "columns:2;column-gap:20px";
    let section = layout(
        two,
        "<div style='height:20px'></div><div><div style='height:10px;break-before:column'></div></div>",
    );
    assert_eq!(
        (section.children[1].rect.x, section.children[1].rect.y),
        (170., 0.)
    );
    assert_eq!(section.children[1].children[0].rect.x, 170.);
    let section = layout(
        two,
        "<div><div style='height:10px;break-after:column'></div></div><div style='height:20px'></div>",
    );
    assert_eq!(
        (section.children[1].rect.x, section.children[1].rect.y),
        (170., 0.)
    );
    // 传播到多栏容器本身的 break-before 不在碎片化根上生效。
    assert_eq!(
        positions(two, "<div style='height:10px;break-before:column'></div>")[0],
        (0., 0.)
    );
}

#[test]
fn forced_break_inside_a_fitting_container_still_fragments_it() {
    let section = layout(
        "columns:2;column-gap:20px",
        "<div><div style='height:10px'></div><div style='height:10px;break-before:column'></div></div>",
    );
    let outer = &section.children[0];
    assert_eq!(
        (outer.children[1].rect.x, outer.children[1].rect.y),
        (170., 0.)
    );
    // 外层盒跨两栏，并集从第一栏顶到第二栏片段底。
    assert_eq!((outer.rect.x, outer.rect.width), (0., 320.));
}

#[test]
fn margin_after_a_forced_break_is_kept() {
    let p = positions(
        "columns:2;column-gap:20px",
        "<div style='height:20px'></div><div style='height:20px;margin-top:15px;break-before:column'></div>",
    );
    assert_eq!(p[1], (170., 15.));
}

#[test]
fn avoid_after_heading_moves_it_with_the_following_box() {
    let p = positions(
        "columns:2;column-gap:20px",
        "<div style='height:100px'></div><div style='height:20px;break-after:avoid'></div><div style='height:30px;break-inside:avoid'></div>",
    );
    assert_eq!(p[1], (170., 0.));
    assert_eq!(p[2], (170., 20.));
    // 两个连续的 avoid 一起回退到最近的可断点。
    let p = positions(
        "columns:2;column-gap:20px",
        "<div style='height:90px'></div><div style='height:10px;break-after:avoid'></div><div style='height:20px;break-after:avoid'></div><div style='height:30px;break-inside:avoid'></div>",
    );
    assert_eq!(p[1], (170., 0.));
    assert_eq!(p[2], (170., 10.));
    assert_eq!(p[3], (170., 30.));
    // 回退到栏顶也找不到可断点时放宽 avoid，原地断开。
    let p = positions(
        "columns:2;column-gap:20px",
        "<div style='height:120px;break-after:avoid'></div><div style='height:30px;break-inside:avoid'></div>",
    );
    assert_eq!(p[0], (0., 0.));
    assert_eq!(p[1], (170., 0.));
    // avoid-page 在分栏上下文里不要求避免断开。
    let p = positions(
        "columns:2;column-gap:20px",
        "<div style='height:100px'></div><div style='height:20px;break-after:avoid-page'></div><div style='height:30px;break-inside:avoid'></div>",
    );
    assert_eq!(p[1], (0., 100.));
    assert_eq!(p[2], (170., 0.));
}

/// Ahem 10px、行高 10px、栏宽 40px（4 个字符一行）的段落排版，返回多栏容器。
fn ahem_columns(section: &str, body: &str) -> BoxNode {
    let opts = RenderOptions {
        case_id: "unit/columns-ahem.html".into(),
        viewport_width: 360.,
        viewport_height: 640.,
        device_pixel_ratio: 1.,
        font_size_px: 16.,
        line_height: "normal".into(),
        matrix_injection: MatrixInjection::Layer,
        hyphen_data_dir: None,
        resource_root: Some(std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../.."
        ))),
    };
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus");
    let html = format!(
        r#"<!doctype html><style>
      @font-face{{font-family:Test;src:url(assets/ahem.woff)}}
      body{{margin:0}}
      section{{columns:2;column-gap:10px;width:90px;{section}}}
      p{{font-family:Test;font-size:10px;line-height:10px;word-break:break-all;margin:0}}
    </style><section>{body}</section>"#
    );
    let out = render_html(&html, &base, &opts).unwrap();
    out.layout_dump.root.children[1].children[0].clone()
}

#[test]
fn auto_height_columns_balance_blocks_and_take_the_balanced_height() {
    let balanced = "columns:2;column-gap:20px;height:auto;column-fill:balance";
    let section = layout(balanced, &"<div style='height:30px'></div>".repeat(4));
    assert_eq!(section.rect.height, 60.);
    let p: Vec<_> = section
        .children
        .iter()
        .map(|c| (c.rect.x, c.rect.y))
        .collect();
    assert_eq!(p, vec![(0., 0.), (0., 30.), (170., 0.), (170., 30.)]);
    // column-fill: auto（初始值）在块向尺寸不确定、外层也不分片时不平衡：内容依次排进第一栏，
    // 多栏容器取内容高度（Blink ColumnLayoutAlgorithm：balance_columns 只在 column-fill:
    // balance 或外层分片且分片容器块向尺寸未知时为真；CfT 158 实测同构用例一栏、高 90）。
    let section = layout(
        "columns:2;column-gap:20px;height:auto",
        &"<div style='height:30px'></div>".repeat(4),
    );
    assert_eq!(section.rect.height, 120.);
    let p: Vec<_> = section
        .children
        .iter()
        .map(|c| (c.rect.x, c.rect.y))
        .collect();
    assert_eq!(p, vec![(0., 0.), (0., 30.), (0., 60.), (0., 90.)]);
}

#[test]
fn balancing_stretches_by_the_minimum_space_shortage() {
    // 初始栏高取最高的不可分盒 50px；第三个盒落到第三栏，按最小缺口 10px 加高到 60px。
    let section = layout(
        "columns:2;column-gap:20px;height:auto;column-fill:balance",
        "<div style='height:10px'></div><svg style='display:block' width='10' height='50'></svg><div style='height:10px'></div>",
    );
    assert_eq!(section.rect.height, 60.);
    assert_eq!(
        (section.children[1].rect.x, section.children[1].rect.y),
        (0., 10.)
    );
    assert_eq!(
        (section.children[2].rect.x, section.children[2].rect.y),
        (170., 0.)
    );
}

#[test]
fn forced_breaks_split_content_runs_before_balancing() {
    let section = layout(
        "columns:2;column-gap:20px;height:auto;column-fill:balance",
        "<div style='height:40px'></div><div style='height:20px;break-before:column'></div><div style='height:20px'></div><div style='height:20px'></div>",
    );
    // 两个内容段 40px 与 60px，没有剩余的隐式断点，栏高取较高的段。
    assert_eq!(section.rect.height, 60.);
    let p: Vec<_> = section
        .children
        .iter()
        .map(|c| (c.rect.x, c.rect.y))
        .collect();
    assert_eq!(p, vec![(0., 0.), (170., 0.), (170., 20.), (170., 40.)]);
}

#[test]
fn explicit_height_balances_without_changing_the_container() {
    // column-fill: balance 且 height 确定：栏高取平衡值，容器高度不变。
    let section = layout(
        "columns:2;column-gap:20px;column-fill:balance",
        &"<div style='height:30px'></div>".repeat(4),
    );
    assert_eq!(section.rect.height, 140.);
    assert_eq!(
        (section.children[2].rect.x, section.children[2].rect.y),
        (170., 0.)
    );
}

#[test]
fn balanced_lines_respect_widows_through_an_early_break() {
    // 9 行：初始栏高 45px 放不下，加高到 50px；第一栏 5 行会让第二栏只剩 4 行（widows:5），
    // 回退到第 4 行之前断开。
    let section = ahem_columns("", &format!("<p style='widows:5'>{}</p>", "X".repeat(36)));
    assert_eq!(section.rect.height, 50.);
    let clusters = &section.children[0].texts[0].clusters;
    assert_eq!(clusters[12].rects[0].x, 0.);
    assert_eq!(clusters[16].rects[0].x, 50.);
    assert_eq!(clusters[16].rects[0].y, clusters[0].rects[0].y);
}

#[test]
fn avoid_after_a_split_paragraph_moves_its_last_lines() {
    // 第二栏：p1 的末两行、标题（前后都 avoid）、p2 首行放不下第二行。最佳断点在 p1 的
    // 末两行之间（orphans / widows 为 1），p1 末行与标题、p2 一起移到第三栏。
    let section = ahem_columns(
        "column-fill:auto;height:40px",
        &format!(
            "<p style='orphans:1;widows:1'>{}</p><div style='height:10px;break-before:avoid;break-after:avoid'></div><p>{}</p>",
            "X".repeat(24),
            "X".repeat(8)
        ),
    );
    let p1 = &section.children[0];
    let clusters = &p1.texts[0].clusters;
    assert_eq!(
        (clusters[16].rects[0].x, clusters[16].rects[0].y),
        (50., 0.)
    );
    assert_eq!(
        (clusters[20].rects[0].x, clusters[20].rects[0].y),
        (100., 0.)
    );
    let heading = &section.children[1];
    assert_eq!((heading.rect.x, heading.rect.y), (100., 10.));
    let p2 = &section.children[2];
    assert_eq!((p2.rect.x, p2.rect.y), (100., 20.));
}

#[test]
fn cloned_decorations_take_space_in_every_column() {
    let body = format!(
        "<div style='box-decoration-break:clone;border-top:5px solid;padding-bottom:10px'><p>{}</p></div>",
        "X".repeat(24)
    );
    // clone：每栏顶部重复 5px 边框、底部保留 10px 内边距，每栏只放两行。
    let section = ahem_columns("column-fill:auto;height:40px", &body);
    let clusters = &section.children[0].children[0].texts[0].clusters;
    assert_eq!((clusters[8].rects[0].x, clusters[8].rects[0].y), (50., 5.));
    assert_eq!(
        (clusters[16].rects[0].x, clusters[16].rects[0].y),
        (100., 5.)
    );
    // slice：只有首段有上边框，中间断开处不留内边距，第一栏放三行。
    let section = ahem_columns(
        "column-fill:auto;height:40px",
        &body.replace("clone", "slice"),
    );
    let clusters = &section.children[0].children[0].texts[0].clusters;
    assert_eq!((clusters[8].rects[0].x, clusters[8].rects[0].y), (0., 25.));
    assert_eq!(
        (clusters[12].rects[0].x, clusters[12].rects[0].y),
        (50., 0.)
    );
}

#[test]
fn vertical_columns_break_along_the_block_axis() {
    // vertical-rl：块轴向左，各栏沿行内方向（向下）排开。栏高（块向尺寸）30px，栏宽 40px。
    let section = layout(
        "writing-mode:vertical-rl;width:30px;height:90px;columns:2;column-gap:10px",
        &"<div style='width:10px'></div>".repeat(4),
    );
    let p: Vec<_> = section
        .children
        .iter()
        .map(|c| (c.rect.x, c.rect.y))
        .collect();
    assert_eq!(p, vec![(20., 0.), (10., 0.), (0., 0.), (20., 50.)]);
    // vertical-lr 的块轴向右。
    let section = layout(
        "writing-mode:vertical-lr;width:30px;height:90px;columns:2;column-gap:10px",
        &"<div style='width:10px'></div>".repeat(4),
    );
    assert_eq!(
        (section.children[3].rect.x, section.children[3].rect.y),
        (0., 50.)
    );
}

#[test]
fn empty_blocks_with_height_split_across_columns() {
    // 只有高度的空块按块向尺寸拆开（Blink consumed block size），不整块挪到下一栏。
    let section = layout(
        "columns:2;column-gap:20px",
        "<div style='height:100px'></div><div style='height:100px'></div><div style='height:10px'></div>",
    );
    let second = &section.children[1];
    // 第 0 栏 y 100..140，第 1 栏 y 0..60：并集覆盖两栏。
    assert_eq!(
        (
            second.rect.x,
            second.rect.y,
            second.rect.width,
            second.rect.height
        ),
        (0., 0., 320., 140.)
    );
    assert_eq!(
        (section.children[2].rect.x, section.children[2].rect.y),
        (170., 60.)
    );
    // break-inside: avoid 的空块放不下时仍整体移到下一栏。
    let p = positions(
        "columns:2;column-gap:20px",
        "<div style='height:100px'></div><div style='height:60px;break-inside:avoid'></div>",
    );
    assert_eq!(p[1], (170., 0.));
}

#[test]
fn floats_do_not_stop_their_container_from_fragmenting() {
    // 含浮动的块容器照常按块级子盒断开；浮动按块起点所在的栏放置。
    let section = layout(
        "columns:2;column-gap:20px",
        "<div style='height:100px'></div><div><div style='float:left;width:10px;height:10px'></div><div style='height:100px'></div></div><div style='height:10px'></div>",
    );
    let outer = &section.children[1];
    assert_eq!(
        (outer.children[0].rect.x, outer.children[0].rect.y),
        (0., 100.)
    );
    assert_eq!((outer.rect.x, outer.rect.width), (0., 320.));
    assert_eq!(
        (section.children[2].rect.x, section.children[2].rect.y),
        (170., 60.)
    );
}

#[test]
fn vertical_inline_boxes_follow_their_own_lines_across_columns() {
    // 竖排多栏：块向尺寸 40px 每栏四行（Ahem 10px），行内方向 4 字一行。span 占第 4、5 行，
    // 分属两栏；各行片段跟随自己那一行，并集覆盖两栏。
    let opts = RenderOptions {
        case_id: "unit/columns-vertical-inline.html".into(),
        viewport_width: 360.,
        viewport_height: 640.,
        device_pixel_ratio: 1.,
        font_size_px: 16.,
        line_height: "normal".into(),
        matrix_injection: MatrixInjection::Layer,
        hyphen_data_dir: None,
        resource_root: Some(std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../.."
        ))),
    };
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus");
    let html = r#"<!doctype html><style>
      @font-face{font-family:Test;src:url(assets/ahem.woff)}
      body{margin:0}
      section{writing-mode:vertical-rl;columns:2;column-gap:10px;column-fill:auto;width:40px;height:90px}
      p{font-family:Test;font-size:10px;line-height:10px;word-break:break-all;margin:0}
      span{background:#123}
    </style><section><p>XXXXXXXXXXXX<span>XXXXXXXX</span>XXXX</p></section>"#;
    let out = render_html(html, &base, &opts).unwrap();
    let section = &out.layout_dump.root.children[1].children[0];
    let span = &section.children[0].children[0];
    assert_eq!(
        (span.rect.x, span.rect.y, span.rect.width, span.rect.height),
        (0., 0., 40., 90.)
    );
}

#[test]
fn three_line_paragraph_moves_intact_when_a_class_a_break_exists() {
    // CSS Fragmentation 3 §4.4 规则 3。前一块后有合法断点，剩余 29.5px 虽能放下
    // 两行，却不能给下一栏留下两行。只有显式降为 widows:1 才允许 2+1。
    for (widows, expected) in [
        (2, [(50., 0.), (50., 10.), (50., 20.)]),
        (1, [(0., 10.5), (0., 20.5), (50., 0.)]),
    ] {
        let section = ahem_columns(
            &format!("column-fill:auto;height:40px;orphans:2;widows:{widows}"),
            "<div style='height:10.5px'></div><p>XXXXXXXXXXXX</p>",
        );
        let paragraph = &section.children[1];
        let clusters = &paragraph.texts[0].clusters;
        for (line, (x, y)) in expected.into_iter().enumerate() {
            let rect = clusters[line * 4].rects[0];
            assert_eq!(
                (rect.x, rect.y),
                (x, y),
                "widows={widows}，第 {} 行",
                line + 1
            );
        }
        if widows == 2 {
            assert!(paragraph.fragments.is_empty());
            assert_eq!(
                (paragraph.rect.x, paragraph.rect.y, paragraph.rect.height),
                (50., 0., 30.)
            );
        } else {
            assert_eq!(paragraph.fragments.len(), 2);
        }
    }
}

#[test]
fn all_break_inside_nested_auto_height_columns_keeps_a_finite_height() {
    // CSS Fragmentation 4 §3.1：all 穿过内层栏，在最外层换栏。外层栏高由平衡得出，
    // 强制断点两侧各占一栏，栏高等于较高的一段。
    for (inner, height) in [
        ("", 20.),
        // slice 的内边距只落在首尾两段，clone 则每段都有。
        ("padding:5px 0", 25.),
        ("padding:5px 0;box-decoration-break:clone", 30.),
    ] {
        for depth in 1..=3 {
            let section = layout(
                "columns:2;height:auto;column-fill:balance",
                &format!(
                    "{}<div style='height:20px'></div>\
                     <div style='height:20px;break-before:all'></div>{}",
                    format!("<article style='columns:2;{inner}'>").repeat(depth),
                    "</article>".repeat(depth),
                ),
            );
            // 每层内边距逐层累加。
            let height = 20. + (height - 20.) * depth as f64;
            assert_eq!(section.rect.height, height, "{inner}，{depth} 层");
            let mut node = &section;
            for _ in 0..depth {
                node = &node.children[0];
            }
            assert_eq!(node.children[0].rect.x, 0., "{inner}，{depth} 层");
            assert_eq!(node.children[1].rect.x, 168., "{inner}，{depth} 层");
        }
    }
}

/// 外层两栏自动高度并平衡，内层两栏。块高都是 20px，`|` 处为 `break-before:all`。
/// 外层栏起点 0 与 170，内层栏起点再加 0 与 80。
fn nested_all(outer: &str, article: &str, blocks: &str) -> BoxNode {
    let mut children = String::new();
    for (i, group) in blocks.split('|').enumerate() {
        for (n, _) in group.chars().enumerate() {
            let at = if i > 0 && n == 0 {
                "break-before:all"
            } else {
                ""
            };
            children += &format!("<div style='height:20px;{at}'></div>");
        }
    }
    layout(
        &format!("columns:2;column-gap:20px;height:auto;column-fill:balance;{outer}"),
        &article.replace("[]", &children),
    )
}

fn article(style: &str) -> String {
    format!("<article style='columns:2;column-gap:10px;{style}'>[]</article>")
}

fn pieces(node: &BoxNode) -> Vec<(f64, f64, f64, f64)> {
    node.fragments
        .iter()
        .map(|r| (r.x, r.y, r.width, r.height))
        .collect()
}

fn spots(node: &BoxNode) -> Vec<(f64, f64)> {
    node.children.iter().map(|c| (c.rect.x, c.rect.y)).collect()
}

#[test]
fn block_size_limits_count_only_the_height_each_nested_row_uses() {
    let two = |a, b| vec![(0., 0., 150., a), (170., 0., 150., b)];
    for (outer, inner, expected) in [
        ("", "", two(40., 40.)),
        // 用不满的上限不起作用，外层确定高度也不改变平衡结果。
        ("", "max-height:1000px", two(40., 40.)),
        ("height:200px", "max-height:1000px", two(40., 40.)),
        // 确定高度由两片分担，等分时外栏最矮。
        ("", "height:50px", two(25., 25.)),
        ("", "height:100px", two(50., 50.)),
        ("height:200px", "height:100px", two(50., 50.)),
        // 首片越高末片越矮，h = 60 - h 时末片最高。
        ("", "max-height:60px", two(30., 30.)),
        // 首片用 h，末片还须容下 40px 的内容：上限 90 仍够。
        ("", "max-height:90px", two(40., 40.)),
    ] {
        let section = nested_all(outer, &article(inner), "x|xxxx");
        let label = format!("{outer} / {inner}");
        assert_eq!(pieces(&section.children[0]), expected, "{label}");
        if !outer.is_empty() {
            assert_eq!(section.rect.height, 200., "{label}");
        } else {
            assert_eq!(section.rect.height, expected[0].3, "{label}");
        }
    }
    let section = nested_all("", &article("height:100px"), "x|xxxx");
    assert_eq!(
        spots(&section.children[0]),
        [(0., 0.), (170., 0.), (170., 20.), (250., 0.), (250., 20.)]
    );
    // 上限在外面一层、断点在里面一层。
    let section = nested_all(
        "",
        "<article style='columns:2;column-gap:10px;max-height:1000px'>\
         <article style='columns:2;column-gap:10px'>[]</article></article>",
        "x|xxxx",
    );
    assert_eq!(section.rect.height, 20.);
    assert_eq!(pieces(&section.children[0]), two(20., 20.));
}

#[test]
fn balanced_nested_rows_are_not_a_minimum_for_the_outer_columns() {
    // 断点两侧 20px 与 80px，内层各自平衡后为 20px 与 40px，与外面包着什么无关。
    for (name, inner) in [
        ("直接", article("")),
        ("内层避免断开", article("break-inside:avoid")),
        (
            "避免断开的外包",
            format!("<div style='break-inside:avoid'>{}</div>", article("")),
        ),
        (
            "浮动",
            format!("<div style='float:left;width:150px'>{}</div>", article("")),
        ),
    ] {
        let section = nested_all("", &inner, "x|xxxx");
        assert_eq!(section.rect.height, 40., "{name}");
    }
    // 跨栏标题之后的匿名栏组另有首末边的下限，也不能取整排高度。
    for (blocks, height) in [("x|xxxx", 40.), ("xxxx|x", 40.), ("x|xx", 20.)] {
        let section = nested_all(
            "",
            &format!(
                "<h1 style='margin:0;height:10px;column-span:all'></h1>{}",
                article("")
            ),
            blocks,
        );
        assert_eq!(section.rect.height, 10. + height, "{blocks}");
        assert_eq!(
            pieces(&section.children[1]),
            [
                (0., 10., 150., height),
                (
                    170.,
                    10.,
                    150.,
                    if blocks == "xxxx|x" { 10. } else { height }
                )
            ],
            "{blocks}"
        );
    }
    // 末片仍须容下末行与其后的内边距。
    let section = nested_all(
        "",
        &format!(
            "<h1 style='margin:0;height:10px;column-span:all'></h1>{}",
            article("padding-bottom:30px")
        ),
        "x|xxxx",
    );
    assert_eq!(section.rect.height, 10. + 40. + 30.);
}

#[test]
fn avoided_segments_keep_their_height_when_a_forced_break_splits_the_box() {
    // 第三栏空着也不能把 30px 的避免断开盒拆成两片。
    let block = "<div style='height:30px;break-inside:avoid'></div>";
    let section = layout(
        "columns:3;column-gap:10px;height:auto;column-fill:balance",
        &format!(
            "<article style='columns:2;column-gap:10px'>{block}\
             <div style='height:20px;break-before:all'></div></article>"
        ),
    );
    assert_eq!(section.rect.height, 30.);
    assert_eq!(section.children[0].children[0].rect.height, 30.);
}

#[test]
fn every_row_before_an_all_break_is_balanced() {
    // CSS Multi-column 1 §7.1：栏高取放得下内容的最小值，断点两侧各排成 2×2。
    let section = nested_all("", &article(""), "xxxx|xxxx");
    assert_eq!(section.rect.height, 40.);
    assert_eq!(
        spots(&section.children[0]),
        [
            (0., 0.),
            (0., 20.),
            (80., 0.),
            (80., 20.),
            (170., 0.),
            (170., 20.),
            (250., 0.),
            (250., 20.),
        ]
    );
    let section = nested_all("", &article(""), "xx|x");
    assert_eq!(section.rect.height, 20.);
    assert_eq!(
        spots(&section.children[0]),
        [(0., 0.), (80., 0.), (170., 0.)]
    );
    // 再套一层时每个外栏里有四个内栏，四块各占一栏。
    let section = nested_all(
        "",
        &format!(
            "<article style='columns:2;column-gap:10px'>{}</article>",
            article("")
        ),
        "xxxx|xxxx",
    );
    assert_eq!(section.rect.height, 20.);
}

#[test]
fn minimum_block_size_spans_the_fragments_of_a_nested_multicol() {
    let after = |style| format!("{}<p style='margin:0;height:10px'></p>", article(style));
    // 100px 的盒与后面 10px 合计 110，两栏各 55：首片占满外栏，末片补足 45。
    let section = nested_all("", &after("min-height:100px"), "x|x");
    assert_eq!(section.rect.height, 55.);
    assert_eq!(
        pieces(&section.children[0]),
        [(0., 0., 150., 55.), (170., 0., 150., 45.)]
    );
    assert_eq!(
        (section.children[1].rect.x, section.children[1].rect.y),
        (170., 45.)
    );
    // 定高的顺序外栏里首片用 60，余下 40。最小高度大于上限时以最小高度为准。
    for style in ["min-height:100px", "min-height:100px;max-height:50px"] {
        let section = nested_all("height:60px;column-fill:auto", &after(style), "x|x");
        assert_eq!(
            pieces(&section.children[0]),
            [(0., 0., 150., 60.), (170., 0., 150., 40.)],
            "{style}"
        );
        assert_eq!(
            (section.children[1].rect.x, section.children[1].rect.y),
            (170., 40.),
            "{style}"
        );
    }
    // 余量超过一栏时续到更后面的外栏。
    let section = nested_all(
        "height:60px;column-fill:auto",
        &after("min-height:150px"),
        "x|x",
    );
    assert_eq!(
        pieces(&section.children[0]),
        [
            (0., 0., 150., 60.),
            (170., 0., 150., 60.),
            (340., 0., 150., 30.)
        ]
    );
    // 已经够高时不再加高。
    let section = nested_all("", &article("min-height:30px"), "x|x");
    assert_eq!(section.rect.height, 20.);
}

#[test]
fn vertical_nested_multicol_uses_minimum_and_maximum_width() {
    // vertical-lr：块轴向右，外层各栏沿 y 轴排开，栏距 20，每栏行内尺寸 90。
    for (inner, expected) in [
        ("max-width:1000px", [20., 10.]),
        ("min-width:100px", [50., 50.]),
    ] {
        let section = layout(
            "writing-mode:vertical-lr;width:auto;height:200px;columns:2;column-gap:20px;column-fill:balance",
            &format!(
                "<article style='columns:2;column-gap:10px;{inner}'>\
                 <div style='width:20px'></div><div style='width:20px;break-before:all'></div></article>"
            ),
        );
        assert_eq!(
            pieces(&section.children[0]),
            [(0., 0., expected[0], 90.), (0., 110., expected[1], 90.)],
            "{inner}"
        );
    }
}

#[test]
fn forced_segments_beyond_the_column_count_do_not_stretch_the_columns() {
    // 三段强制断开只有两栏可用，加高也不能少占一栏。栏高是各段平衡后的最大值 60，
    // 第三段溢出到 x = 340。
    let block =
        |h: u32, css: &str| format!("<div style='height:{h}px;break-inside:avoid;{css}'></div>");
    let all = "break-before:all";
    let body = [
        block(20, ""),
        block(20, ""),
        block(30, all),
        block(30, ""),
        block(30, ""),
        block(45, all),
        block(45, ""),
    ]
    .concat();
    for depth in 1..=2 {
        let section = layout(
            "columns:2;column-gap:20px;height:auto;column-fill:balance",
            &format!(
                "{}{body}{}",
                "<article style='columns:2;column-gap:10px'>".repeat(depth),
                "</article>".repeat(depth)
            ),
        );
        assert_eq!(section.rect.height, if depth == 1 { 60. } else { 45. });
        let article = &section.children[0];
        let x: Vec<f64> = article.fragments.iter().map(|r| r.x).collect();
        assert_eq!(x, [0., 170., 340.], "{depth} 层");
        let mut leaf = article;
        for _ in 1..depth {
            leaf = &leaf.children[0];
        }
        // 避免断开的盒都保持完整，末排也不例外。
        assert!(leaf.children.iter().all(|c| c.fragments.is_empty()));
    }
}

/// 排版不终止时按失败处理，不让测试一直挂着。
fn finishes(body: String) -> BoxNode {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || tx.send(Box::new(layout_body(&body))));
    *rx.recv_timeout(std::time::Duration::from_secs(60))
        .expect("连续排版没有终止")
}

/// body 的首个元素。视口 360×360，字号 10px，行高 20px。
fn layout_body(body: &str) -> BoxNode {
    let opts = RenderOptions {
        case_id: "unit/multicol-body.html".into(),
        viewport_width: 360.,
        viewport_height: 360.,
        device_pixel_ratio: 1.,
        font_size_px: 16.,
        line_height: "normal".into(),
        matrix_injection: MatrixInjection::Layer,
        hyphen_data_dir: None,
        resource_root: None,
    };
    let html = format!(
        "<!doctype html><style>body{{margin:0}}p{{margin:0;font-size:10px;line-height:20px}}\
         section{{column-gap:20px}}</style><body>{body}"
    );
    let root = render_html(&html, Path::new("."), &opts)
        .unwrap()
        .layout_dump
        .root;
    root.children[1].children[0].clone()
}

/// 同一份内容的横排与 `vertical-lr`。`{b}` 是块向尺寸属性，`{pad}` 是块轴两端的内边距。
/// 竖排结果换回横排坐标，两者应相同。
fn both_axes(columns: &str, body: &str) -> [(BoxNode, &'static str); 2] {
    let text = |b: &str, i: &str, pad: &str, wm: &str| {
        format!(
            "<section style='{wm};{i}:340px;{columns}'>{body}</section>",
            body = body.replace("{b}", b).replace("{pad}", pad)
        )
    };
    let across = finishes(text(
        "height",
        "width",
        "padding-top:20px;padding-bottom",
        "",
    ));
    let mut down = finishes(text(
        "width",
        "height",
        "padding-left:20px;padding-right",
        "writing-mode:vertical-lr",
    ));
    fn transpose(node: &mut BoxNode) {
        for r in std::iter::once(&mut node.rect).chain(&mut node.fragments) {
            (r.x, r.y, r.width, r.height) = (r.y, r.x, r.height, r.width);
        }
        node.children.iter_mut().for_each(transpose);
    }
    transpose(&mut down);
    [(across, "横排"), (down, "竖排")]
}

#[test]
fn a_block_size_used_up_by_earlier_rows_stops_stretching_the_outer_columns() {
    // 三段由强制断点分开，内层共 50px。首片用 h，第二片得 50 - h，h = 25 时最大，
    // 每栏一行，第三行沿行内轴溢出。再加高只会让第二片更矮。
    for limit in ["{b}:50px", "max-{b}:50px"] {
        let body = format!(
            "<section style='columns:2;{limit}'><p>x</p>\
             <p style='break-before:all'>x<br>x<br>x</p><p style='break-before:all'>x</p></section>"
        );
        for (outer, axis) in both_axes("columns:2", &body) {
            assert_eq!(outer.rect.height, 25., "{limit} {axis}");
            let inner = &outer.children[0];
            assert_eq!(
                pieces(inner)[..2],
                [(0., 0., 160., 25.), (180., 0., 160., 25.)],
                "{limit} {axis}"
            );
            assert_eq!(inner.fragments.len(), 3, "{limit} {axis}");
            assert_eq!(
                pieces(&inner.children[1])
                    .iter()
                    .map(|p| (p.0, p.1))
                    .collect::<Vec<_>>(),
                [(180., 0.), (270., 0.), (360., 0.)],
                "{limit} {axis}"
            );
        }
    }
}

#[test]
fn a_minimum_block_size_inside_a_used_up_limit_terminates() {
    // 留白续到后面的外栏时同样消耗最小高度的余量。
    for size in ["min-{b}:170px", "{b}:170px"] {
        let body = format!(
            "<section style='columns:2;max-{{b}}:50px'><section style='columns:2;{size}'>\
             <p>x</p><p style='break-before:all'>x</p></section></section>"
        );
        for (outer, axis) in both_axes("columns:2", &body) {
            assert!(
                (20. ..=50.).contains(&outer.rect.height),
                "{size} {axis} {}",
                outer.rect.height
            );
        }
    }
}

#[test]
fn an_all_break_without_a_sibling_beyond_it_changes_nothing() {
    // CSS Fragmentation 3 §4.1：首尾子盒的断点传播到父盒，到碎片化根仍没有兄弟就不起作用。
    for depth in 1..=3 {
        let nest = |inner: &str| {
            format!(
                "{}{inner}{}",
                "<section style='columns:2'>".repeat(depth),
                "</section>".repeat(depth)
            )
        };
        for at in ["break-before:all", "break-after:all"] {
            let marked = nest(&format!("<div style='{{b}}:60px;{at}'></div>"));
            let plain = nest("<div style='{b}:60px'></div>");
            let marked = both_axes("columns:2", &marked);
            let plain = both_axes("columns:2", &plain);
            for ((a, axis), (b, _)) in marked.iter().zip(&plain) {
                // 最内层两栏均分 60px，外面各层只有这一个不可分的盒。
                assert_eq!(a.rect.height, 30., "{at} {depth} 层 {axis}");
                assert_eq!(a, b, "{at} {depth} 层 {axis}");
            }
        }
    }
    // 断点传到有兄弟的一层时照常生效，只切开这一层以外的栏。
    let body = "<section style='columns:2'><section style='columns:2'>\
                <div style='{b}:20px;break-after:all'></div></section>\
                <div style='{b}:20px'></div></section>";
    for (outer, axis) in both_axes("columns:2", body) {
        assert_eq!(
            pieces(&outer.children[0]).len(),
            2,
            "断点在最外层换栏 {axis}"
        );
        assert_eq!(outer.children[0].children[1].rect.x, 180., "{axis}");
    }
}

fn no_avoided_box_is_split(node: &BoxNode) -> bool {
    (node.tag != "i" || node.fragments.is_empty())
        && node.children.iter().all(no_avoided_box_is_split)
}

#[test]
fn outer_columns_leave_room_for_the_edges_around_avoided_boxes() {
    let i = |h: u32, css: &str| {
        format!("<i style='display:block;{{b}}:{h}px;break-inside:avoid;{css}'></i>")
    };
    let all = "break-before:all";
    let padded =
        |items: String| format!("<section style='columns:2;{{pad}}:20px'>{items}</section>");
    let bordered = |items: String| {
        format!(
            "<section style='columns:3;border:2px solid'><section style='columns:3'>\
             {items}</section></section>"
        )
    };
    let wrapped = |after: &str| {
        format!(
            "<div style='padding:8px'>{}</div>{}",
            i(45, ""),
            i(35, after)
        )
    };
    for (columns, body, height) in [
        // 末尾的断点不起作用：整组不分片，20 + 60 + 20。
        (
            "columns:2",
            padded(i(10, "") + &i(60, "break-after:all")),
            100.,
        ),
        // 同上，内层单独平衡：45px 的盒独占一栏，加上下边框。
        ("columns:2", bordered(wrapped("break-after:all")), 49.),
        // 首片 20 + 60，末片 10 + 20。
        (
            "columns:2",
            padded(i(10, "") + &i(60, "") + &i(10, all)),
            80.,
        ),
        // 末片 60 + 20 更高。
        (
            "columns:2",
            padded(i(10, "") + &i(10, all) + &i(60, "")),
            80.,
        ),
        // 首片 2 + 61，末片 10 + 2。
        ("columns:2", bordered(wrapped("") + &i(10, all)), 63.),
        // 三个外栏够用时，60px 的盒单独占第二栏，不必为首片的内边距再加高。
        (
            "columns:3",
            padded(i(35, "") + &i(35, "") + &i(60, "") + &i(10, all)),
            60.,
        ),
    ] {
        for (outer, axis) in both_axes(columns, &body) {
            assert_eq!(outer.rect.height, height, "{axis} {body}");
            assert!(no_avoided_box_is_split(&outer), "{axis} {body}");
        }
    }
}

#[test]
fn balancing_an_earlier_row_does_not_split_avoided_boxes() {
    // `balance-all` 逐排压低栏高，47px 的盒与外面 2px 的边框都要留在首排。
    let body = "<section style='columns:3;column-fill:balance-all'>\
                <section style='columns:3;border:2px solid'>\
                <i style='display:block;{b}:47px;break-inside:avoid;break-after:all'></i>\
                <div style='{b}:41px'></div><p>x<br>x</p></section><p>x<br>x<br>x</p></section>";
    for (outer, axis) in both_axes("columns:2", body) {
        assert!(no_avoided_box_is_split(&outer), "{axis}");
    }
}

#[test]
fn lines_taller_than_a_fractional_column_take_one_column_each() {
    // 栏高 1.77% × 360 = 6.372px 不在 1/64 网格上，换栏后行的起点与栏顶只差舍入误差。
    // CSS Fragmentation 3 §4.4：放不下的行留在栏顶溢出，不能在同一行之前反复断开。
    // 块轴向左，10px 宽的列从右沿 6.372 起；栏宽 40px、栏距 10px，各栏向下错开 50px。
    let section = ahem_columns(
        "writing-mode:vertical-rl;width:1.77%;height:90px",
        "<p><span>aaaa</span><span>bbbb</span><span>cccc</span></p>",
    );
    let spans = &section.children[0].children;
    let at: Vec<_> = spans.iter().map(|s| s.rect.y).collect();
    assert_eq!(at, vec![0., 50., 100.]);
    for span in spans {
        assert!((span.rect.x + 3.628).abs() < 1. / 32., "{:?}", span.rect);
        assert_eq!((span.rect.width, span.rect.height), (10., 40.));
    }
}

#[test]
fn columns_shorter_than_one_pixel_still_consume_one_pixel_each() {
    // CSS Fragmentation 3：碎片容器的块向尺寸至少按 1px 计。3px 高的块占三栏，栏距步长 50px。
    let section = ahem_columns("height:0.25px", "<div style='height:3px'></div>");
    let rect = section.children[0].rect;
    assert_eq!((rect.x, rect.width, rect.height), (0., 140., 1.));
}

#[test]
fn floats_before_successive_column_breaks_stay_in_their_columns() {
    let section = layout(
        "columns:3; column-gap:10px",
        "<div style='height:30px'></div><i style='float:left;width:20px;height:20px'></i>\
         <div style='height:30px;break-before:column'></div><i style='float:left;width:20px;height:20px'></i>\
         <div style='height:30px;break-before:column'></div>",
    );
    for (index, x) in [(1, 0.), (3, 110.), (4, 220.)] {
        let r = section.children[index].rect;
        assert_eq!((r.x, r.y), (x, if index == 4 { 0. } else { 30. }));
    }
}
