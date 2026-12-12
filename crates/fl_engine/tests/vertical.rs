//! 竖排逻辑尺寸、纵中横与标点挤压的机制回归。

use fl_engine::style::MatrixInjection;
use fl_engine::{render_html, RenderOptions};
use fl_tree::BoxNode;
use std::path::Path;

fn body(html: &str) -> BoxNode {
    let opts = RenderOptions {
        case_id: "unit/vertical.html".to_owned(),
        viewport_width: 360.0,
        viewport_height: 640.0,
        device_pixel_ratio: 2.0,
        font_size_px: 16.0,
        line_height: "normal".to_owned(),
        matrix_injection: MatrixInjection::Layer,
        hyphen_data_dir: None,
    };
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/fonts");
    let mut output = render_html(html, &base, &opts).unwrap();
    output.layout_dump.root.children.remove(1)
}

#[test]
fn vertical_size_constraints_resolve_before_child_percentages() {
    let node = body(
        r#"<!doctype html><style>
        body {writing-mode:vertical-rl;margin:0;height:400px;width:300px;padding:10px;box-sizing:border-box}
        section {padding:4px;border:2px solid;box-sizing:border-box}
        .max {inline-size:260px;max-inline-size:50%;block-size:40%;min-block-size:125px}
        .min {inline-size:10px;min-inline-size:60px;max-inline-size:25px;max-block-size:75px}
        .auto {max-inline-size:25%;min-block-size:65px}
        div {inline-size:50%;block-size:50%}
        .min div {inline-size:30px;block-size:80px}
        .auto div {block-size:10px}
        </style><body><section class="max"><div></div></section><section class="min"><div></div></section><section class="auto"><div></div></section></body>"#,
    );
    let max = &node.children[0];
    // 父内容高度 380，子边框盒高度上限 190，孙元素行内尺寸 (190 - 12) / 2。
    assert_eq!((max.rect.width, max.rect.height), (125.0, 190.0));
    let child = max.children[0].rect;
    assert_eq!((child.width, child.height), (56.5, 89.0));

    // 最小值优先。无论内容溢出或小于最小尺寸，块轴起点始终靠右。
    for (section, width, height) in [
        (&node.children[1], 75.0, 60.0),
        (&node.children[2], 65.0, 95.0),
    ] {
        assert_eq!((section.rect.width, section.rect.height), (width, height));
        let inner = section.children[0].rect;
        assert_eq!(inner.x + inner.width, section.rect.x + width - 6.0);
    }
}

#[test]
fn vertical_alignment_positions_breaks_and_inherited_combinations() {
    let node = body(
        r#"<!doctype html><style>
        body {margin:0;writing-mode:vertical-rl;height:300px;text-align:center}
        span {text-combine-upright:all}
        </style><body><span><b>89</b></span><br><span>42</span></body>"#,
    );
    let outer = &node.children[0];
    assert_eq!(outer.children[0].rect, outer.rect);
    assert_eq!(outer.rect.y, 142.);
    assert_eq!(node.children[2].rect.y, 142.);
    let br = node.children[1].rect;
    assert_eq!((br.y, br.height), (158., 0.));
    assert_eq!(br.x, outer.rect.x);
}

#[test]
fn orthogonal_available_height_uses_parent_content_box() {
    let node = body(
        r#"<!doctype html><style>
        section {max-height:80px;overflow:hidden;padding:10px 0;box-sizing:border-box}
        div {writing-mode:vertical-rl}
        span {text-combine-upright:all}
        </style><body><section><div><span>12</span><span>34</span><span>56</span><span>78</span></div></section></body>"#,
    );
    assert_eq!(node.children[0].children[0].rect.height, 60.);
}

#[test]
#[ignore = "需先运行 node conformance/fonts/fetch_fonts.mjs"]
fn vertical_wrapping_keeps_both_carets_and_fractional_leading() {
    let node = body(
        r#"<!doctype html><html lang="zh-CN"><link rel="stylesheet" href="fonts.css">
        <style>body {margin:0;writing-mode:vertical-rl;font-family:var(--fl-font-han-simplified);font-size:22px;line-height:1.65;height:66px}</style>
        <body>春夏   秋冬</body>"#,
    );
    let clusters = &node.texts[0].clusters;
    let before = clusters[1].rects[0];
    let after = clusters[5].rects[0];
    assert_eq!(clusters[3].rects, clusters[2].rects[1..]);
    assert_eq!(clusters[4].rects, clusters[2].rects[1..]);
    assert_eq!(before.x, 326.);
    assert_eq!(before.x - after.x, 36.296875);
    let carets = &clusters[2].rects;
    assert_eq!(carets.len(), 2);
    assert_eq!(
        (carets[0].x, carets[0].y, carets[0].height),
        (before.x, 44., 0.)
    );
    assert_eq!(
        (carets[1].x, carets[1].y, carets[1].height),
        (after.x, 0., 0.)
    );
}

#[test]
#[ignore = "需先运行 node conformance/fonts/fetch_fonts.mjs"]
fn text_combine_preserves_narrow_text_and_fits_wide_runs() {
    let node = body(
        r#"<!doctype html><html lang="ja"><link rel="stylesheet" href="fonts.css">
        <style>body {writing-mode:vertical-rl;font-family:var(--fl-font-japanese);font-size:20px}
        span {text-combine-upright:all}</style><body><span>!?</span><span>12</span><span>108</span></body>"#,
    );
    let widths = |i: usize| -> Vec<f64> {
        node.children[i].texts[0]
            .clusters
            .iter()
            .map(|c| c.rects[0].width)
            .collect()
    };
    let narrow = widths(0);
    assert!(narrow[0] < narrow[1] && narrow[1] < 10.);
    assert_eq!(widths(1), [10., 10.]);
    assert!((widths(2).iter().sum::<f64>() - 22.).abs() <= 1. / 64.);
}

#[test]
#[ignore = "需先运行 node conformance/fonts/fetch_fonts.mjs"]
fn scaled_digit_positions_are_quantized_independently_of_width() {
    let node = body(
        r#"<!doctype html><html lang="ja"><link rel="stylesheet" href="fonts.css">
        <style>body {writing-mode:vertical-rl;font-family:var(--fl-font-japanese);font-size:24px}
        span {text-combine-upright:all}</style><body><span>345</span></body>"#,
    );
    let combined = &node.children[0];
    let last = combined.texts[0].clusters[2].rects[0];
    // Chrome 158 的等宽三位数，第三位的左边缘和宽度各自在 1/64px 网格中量化。
    assert!((last.x - combined.rect.x - 21.875).abs() <= 1. / 64.);
    assert!((last.width - 8.8125).abs() <= 1. / 64.);
}

#[test]
#[ignore = "需先运行 node conformance/fonts/fetch_fonts.mjs"]
fn vertical_spacing_respects_ink_of_rotated_punctuation() {
    let node = body(
        r#"<!doctype html><html lang="zh-CN"><link rel="stylesheet" href="fonts.css">
        <style>body {writing-mode:vertical-rl;font-family:var(--fl-font-han-simplified)}</style>
        <body>天：「天。「</body>"#,
    );
    let clusters = &node.texts[0].clusters;
    assert_eq!(clusters[2].rects[0].height, 16.);
    assert_eq!(clusters[5].rects[0].height, 8.);
}
