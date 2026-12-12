//! 双向段、软换行及字体脚本边界处的几何回归。
use fl_engine::{render_html, style::MatrixInjection, RenderOptions};
use fl_tree::Cluster;
use std::path::Path;

fn clusters(face: &str, text: &str, width: u32) -> Vec<Cluster> {
    let html = format!(
        r#"<!DOCTYPE html><html lang="ar" dir="rtl"><style>
    @font-face{{font-family:test;src:url("{face}")}}
    body{{font-size:16px;line-height:1;font-family:test;margin:0;width:{width}px}}
    </style><body>{text}</body>"#
    );
    let mut out = render_html(
        &html,
        Path::new(env!("CARGO_MANIFEST_DIR")),
        &RenderOptions {
            case_id: "arabic".into(),
            viewport_width: 360.,
            viewport_height: 640.,
            device_pixel_ratio: 2.,
            font_size_px: 16.,
            line_height: "normal".into(),
            matrix_injection: MatrixInjection::Layer,
            hyphen_data_dir: None,
        },
    )
    .unwrap();
    out.layout_dump.root.children[1].texts.remove(0).clusters
}

#[test]
fn wrapped_space_follows_the_resolved_direction_of_the_run() {
    let runs = clusters("tests/corpus/assets/ahem.woff", "abc def", 48);
    assert_eq!(runs[3].rects.len(), 2);
    let before = runs[2].rects[0];
    let after = runs[4].rects[0];
    assert_eq!(runs[3].rects[0].x, before.x + before.width);
    assert_eq!(runs[3].rects[1].x, after.x);
}

#[test]
#[ignore = "需要锁定的 Noto Naskh Arabic 字体"]
fn common_punctuation_keeps_script_across_bidi_and_line_boundaries() {
    let face = "../../conformance/fonts/files/NotoNaskhArabic.ttf";
    let latin = clusters(face, "word: a", 220);
    let mixed = clusters(face, "س word: ب", 220);
    let arabic = clusters(face, "س: ب", 220);
    let width =
        |runs: &[Cluster], text: &str| runs.iter().find(|c| c.text == text).unwrap().rects[0].width;
    assert!((width(&mixed, ":") - width(&latin, ":")).abs() <= 1. / 64.);
    assert!(width(&mixed, ":") > width(&arabic, ":"));
    let version = clusters(face, "word 1.2", 48);
    let same_line = clusters(face, "word 1.2", 220);
    assert_eq!(version[4].rects.len(), 2);
    assert!((width(&version, ".") - width(&same_line, ".")).abs() <= 1. / 64.);
    let joined = clusters(face, "word: \u{200d}ب\u{200d}", 220);
    let standalone = clusters(face, "س: \u{200d}ب\u{200d}", 220);
    assert!((width(&joined, "ب\u{200d}") - width(&standalone, "ب\u{200d}")).abs() <= 1. / 64.);
}
