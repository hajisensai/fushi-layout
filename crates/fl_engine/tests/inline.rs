//! 横排行内的跨节点文字处理与绘制回归。Ahem 来自随库提供的 WOFF 样本。
use fl_engine::display_list::DisplayItem;
use fl_engine::layout::LayoutOutput;
use fl_engine::style::MatrixInjection;
use fl_engine::{render_html, RenderOptions};
use std::path::Path;

fn render(css: &str, body: &str) -> LayoutOutput {
    let html = format!(
        r#"<!DOCTYPE html><html lang="en"><style>
        @font-face {{font-family:test; src:url("tests/corpus/assets/ahem.woff")}}
        body {{margin:0; font-family:test; font-size:16px; line-height:1}}
        {css}</style><body>{body}</body>"#
    );
    render_html(
        &html,
        Path::new(env!("CARGO_MANIFEST_DIR")),
        &RenderOptions {
            case_id: "inline".into(),
            viewport_width: 360.0,
            viewport_height: 640.0,
            device_pixel_ratio: 1.0,
            font_size_px: 16.0,
            line_height: "normal".into(),
            matrix_injection: MatrixInjection::Layer,
            hyphen_data_dir: None,
        },
    )
    .unwrap()
}

fn glyph_ids(frame: LayoutOutput) -> Vec<u16> {
    let mut glyphs = Vec::new();
    for item in frame.display_list.items {
        if let DisplayItem::GlyphRun { glyphs: run, .. } = item {
            glyphs.extend(run.into_iter().map(|g| g.glyph_id));
        }
    }
    assert!(!glyphs.is_empty());
    glyphs
}

#[test]
fn capitalize_uses_unicode_word_boundaries() {
    let input = "can&apos;t a-b rock&apos;n&apos;roll";
    let expected = "Can&apos;t A-B Rock&apos;n&apos;roll";
    let css = "body{text-transform:capitalize}";
    assert_eq!(
        glyph_ids(render(css, input)),
        glyph_ids(render("", expected))
    );
    assert_eq!(
        glyph_ids(render(css, "can&apos;<span>t</span>")),
        glyph_ids(render("", "Can&apos;<span>t</span>"))
    );
}

#[test]
fn wrapped_space_only_intersects_fragments_of_its_own_node() {
    let css = "body{width:32px}";
    for (text, count, first_y) in [
        ("xx xx", 2, 0.0),
        ("<span>xx</span> xx", 1, 16.0),
        ("xx <span>xx</span>", 1, 0.0),
    ] {
        let frame = render(css, text);
        let body = &frame.layout_dump.root.children[1];
        let space = body.texts[0]
            .clusters
            .iter()
            .find(|c| c.text == " ")
            .unwrap();
        assert_eq!(space.rects.len(), count);
        assert_eq!(space.rects[0].width, 0.0);
        assert_eq!(space.rects[0].y, first_y);
    }
}

#[test]
fn hyphens_none_suppresses_discretionary_breaks_inside_span() {
    let frame = render(
        "body{width:48px} span{hyphens:none}",
        "<span>xx&shy;xx</span>",
    );
    let span = &frame.layout_dump.root.children[1].children[0];
    assert_eq!(span.rect.height, 16.0);
    assert_eq!(span.rect.width, 64.0);
}

#[test]
#[ignore = "需要锁定 Noto Serif 字体"]
fn kerning_survives_paint_boundaries_but_paint_keeps_its_owner() {
    let css = r#"@font-face {font-family:serif-test;src:url("../../conformance/fonts/files/NotoSerif.ttf")}
        body{font-family:serif-test}span{color:#ff0000;text-decoration:underline}"#;
    let plain = render(css, "AV");
    let split = render(css, "<span>A</span>V");
    let letters = &plain.layout_dump.root.children[1].texts[0].clusters;
    let first = &split.layout_dump.root.children[1].children[0].texts[0].clusters[0];
    assert_eq!(first.rects, letters[0].rects);
    let colors: Vec<_> = split
        .display_list
        .items
        .iter()
        .filter_map(|item| match item {
            DisplayItem::GlyphRun { color, .. } => Some(*color),
            _ => None,
        })
        .collect();
    assert_eq!(colors.len(), 2);
    assert!(colors.contains(&[255, 0, 0, 255]));
    assert_ne!(colors[0], colors[1]);
}

#[test]
fn last_line_justification_is_applied_to_painted_positions() {
    let frame = render("body{width:160px;text-align-last:justify}", "X X X");
    let mut xs = Vec::new();
    for item in frame.display_list.items {
        if let DisplayItem::GlyphRun { glyphs, .. } = item {
            xs.extend(glyphs.iter().map(|g| g.x));
        }
    }
    assert_eq!(xs, [0.0, 16.0, 72.0, 88.0, 144.0]);
}

#[test]
#[ignore = "需要锁定 Noto 系列字体"]
fn a_precomposed_character_can_stay_in_the_primary_face() {
    let frame = render(
        r#"@font-face {font-family:jp;src:url("../../conformance/fonts/files/NotoSansJP.ttf")}
           @font-face {font-family:secondary;src:url("../../conformance/fonts/files/NotoSerif.ttf")}
           body{font-family:jp,secondary}"#,
        "źɪ",
    );
    let fonts: Vec<_> = frame
        .display_list
        .items
        .iter()
        .filter_map(|item| match item {
            DisplayItem::GlyphRun {
                font_family,
                glyphs,
                ..
            } => {
                assert!(glyphs.iter().all(|g| g.glyph_id != 0));
                Some(font_family.as_str())
            }
            _ => None,
        })
        .collect();
    assert_eq!(fonts, ["jp", "secondary"]);
}

#[test]
fn fractional_font_size_preserves_box_metrics_and_quantizes_shaping() {
    let frame = render("body{font-size:20.125px;line-height:1}", "XXXX");
    let body = &frame.layout_dump.root.children[1];
    assert_eq!(body.rect.height, 20.125);
    // 4 个 Ahem 方块按 20.12px 整形，最后向上量化至 1/64px。
    let last = body.texts[0].clusters.last().unwrap().rects[0];
    assert_eq!(last.x + last.width, 80.484375);
}

#[test]
#[ignore = "需要锁定 Noto Sans JP 字体"]
fn variable_kerning_keeps_fractional_design_units() {
    // 等宽设计单位的整数舍入会让多个字偶相加后的原点偏差超过 LayoutUnit。
    let frame = render(
        r#"@font-face {font-family:jp;src:url("../../conformance/fonts/files/NotoSansJP.ttf")}
           body{font-family:jp;font-weight:400;font-size:16px}"#,
        "cccccccccccccccc",
    );
    let glyphs = frame
        .display_list
        .items
        .iter()
        .find_map(|item| match item {
            DisplayItem::GlyphRun { glyphs, .. } => Some(glyphs.as_slice()),
            _ => None,
        })
        .unwrap();
    assert_eq!(glyphs.len(), 16);
    let design_units = glyphs[0].x_advance * 1000.0 / 16.0;
    assert!((design_units - design_units.round()).abs() > 0.1);
}

#[test]
#[ignore = "需要锁定 Noto 系列字体"]
fn a_restricted_face_does_not_supply_the_strut_for_an_explicit_line_height() {
    // CSS Fonts 4：行盒的主字体按空格匹配，实际绘制字形仍按字符匹配。
    // 在显式行高下，给同一个 & 指定不同 unicode-range 会改变行盒基线。
    fn metrics(range: &str) -> (f64, String) {
        let css = format!(
            r#"@font-face {{font-family:primary;src:url("../../conformance/fonts/files/NotoSerif.ttf")}}
               @font-face {{font-family:alternate;src:url("../../conformance/fonts/files/NotoSansJP.ttf");{range}}}
               body{{font-family:primary;font-size:100px;line-height:1.5}}
               span{{font-family:alternate,primary}}"#
        );
        let frame = render(&css, "A<span>&amp;</span>");
        let family = frame
            .display_list
            .items
            .iter()
            .find_map(|item| match item {
                DisplayItem::GlyphRun { font_family, .. } if font_family == "alternate" => {
                    Some(font_family.clone())
                }
                _ => None,
            })
            .expect("符号必须由 alternate 绘制");
        (frame.layout_dump.root.children[1].rect.height, family)
    }
    let restricted = metrics("unicode-range: U+26");
    let full = metrics("");
    assert_eq!(restricted.1, full.1);
    assert_eq!(restricted.0, 150.0);
    assert!(full.0 > restricted.0);
}

#[test]
#[ignore = "需要锁定 Noto Sans JP 字体"]
fn line_end_compression_distinguishes_closing_brackets_from_stops() {
    let css = r#"@font-face {font-family:jp;src:url("../../conformance/fonts/files/NotoSansJP.ttf")}
        body{font-family:jp;font-size:20px;width:2.5em}"#;
    for mark in ['、', '。', '）', '》'] {
        let frame = render(css, &format!("中文{mark}"));
        let clusters = &frame.layout_dump.root.children[1].texts[0].clusters;
        let first = clusters[0].rects[0];
        let last = clusters[2].rects[0];
        if matches!(mark, '）' | '》') {
            assert_eq!(last.y, first.y, "{mark}");
            assert_eq!(last.width, 10.0, "{mark}");
        } else {
            assert!(last.y > first.y, "{mark}");
            assert_eq!(last.width, 20.0, "{mark}");
        }
    }
}
