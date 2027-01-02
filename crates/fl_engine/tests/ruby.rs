//! 注音几何和绘制的回归测试。锁定字体通过与其他引擎测试相同的环境准备。
use fl_engine::{display_list::DisplayItem, render_html, style::MatrixInjection, RenderOptions};
use std::path::Path;

fn options() -> RenderOptions {
    RenderOptions {
        case_id: "ruby-nested.html".to_owned(),
        viewport_width: 360.0,
        viewport_height: 640.,
        device_pixel_ratio: 2.,
        font_size_px: 20.,
        line_height: "1.5".to_owned(),
        matrix_injection: MatrixInjection::Layer,
        hyphen_data_dir: None,
        resource_root: Some(std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../.."
        ))),
    }
}

#[test]
#[ignore = "需要锁定的日文字体"]
fn nested_spans_are_bounded_by_their_own_ruby_layer() {
    for (writing, dimension) in [("horizontal-tb", false), ("vertical-rl", true)] {
        let html = format!(
            r#"<!doctype html><html lang="ja"><link rel="stylesheet" href="fonts.css">
        <style>body{{font-family:var(--fl-font-japanese);writing-mode:{writing}}}</style>
        <body><span><ruby><span><span>漢</span></span>字<rt><span>かん</span>じ</rt></ruby></span>後</body></html>"#
        );
        let frame = render_html(
            &html,
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/fonts"),
            &options(),
        )
        .unwrap();
        let outer = &frame.layout_dump.root.children[1].children[0];
        let ruby = &outer.children[0];
        let base = &ruby.children[0];
        let rt = &ruby.children[1];
        let kana = &rt.children[0];
        assert_eq!(outer.rect, ruby.rect);
        assert_eq!(base.rect, base.children[0].rect);
        assert_eq!(base.rect, base.children[0].texts[0].clusters[0].rects[0]);
        assert!(kana.rect.height > 0. && kana.rect.width > 0.);
        if dimension {
            assert_eq!(kana.rect.x, rt.rect.x);
            assert!(kana.rect.x > base.rect.x);
            assert!(kana.rect.height < rt.rect.height);
        } else {
            assert_eq!(kana.rect.y, rt.rect.y);
            assert!(kana.rect.y < base.rect.y);
            assert!(kana.rect.width < rt.rect.width);
        }
        let count = frame
            .display_list
            .items
            .iter()
            .filter_map(|item| {
                if let DisplayItem::GlyphRun { glyphs, .. } = item {
                    Some(glyphs.len())
                } else {
                    None
                }
            })
            .sum::<usize>();
        assert_eq!(count, 6, "基文、注音及同行普通文本各绘制一次");
    }
}

#[test]
fn ruby_align_is_inherited_and_overridable() {
    use fl_engine::{
        dom::DomTree,
        fonts::FontRegistry,
        style::{load_document_styles, RubyAlign},
    };
    let dom=DomTree::parse("<style>ruby{ruby-align:center}rt:last-child{ruby-align:space-between}</style><ruby>灯<rt>とう</rt>台<rt>だい</rt></ruby>");
    let styles = load_document_styles(&dom, Path::new("."), None, &mut FontRegistry::new())
        .unwrap()
        .compute_tree_with_viewport(&dom, 360., 640.);
    let mut rt = styles
        .iter()
        .filter_map(|(&id, s)| (dom.tag_name(id) == Some("rt")).then_some(s.ruby_align));
    assert_eq!(rt.next(), Some(RubyAlign::Center));
    assert_eq!(rt.next(), Some(RubyAlign::SpaceBetween));
}

#[test]
#[ignore = "需要锁定的拉丁字体"]
fn latin_ruby_uses_normalized_typographic_metrics() {
    let html = r#"<!doctype html><link rel="stylesheet" href="fonts.css">
      <style>body {font-family:var(--fl-font-latin);font-size:64px;line-height:5}</style>
      <body>a<ruby>b<rt>c</rt></ruby>d</body>"#;
    let frame = render_html(
        html,
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/fonts"),
        &options(),
    )
    .unwrap();
    let ruby = &frame.layout_dump.root.children[1].children[0];
    let rt = &ruby.children[0];
    assert_eq!(ruby.rect.y - rt.rect.y, 24.);
}

#[test]
#[ignore = "需要锁定的日文字体"]
fn top_padding_reserves_room_for_annotation() {
    let html = r#"<!doctype html><html lang="ja"><link rel="stylesheet" href="fonts.css">
      <style>body{margin:0;font-family:var(--fl-font-japanese)}div{padding-top:16px}</style>
      <body><div><ruby>木<rt>き</rt></ruby></div></body>"#;
    let frame = render_html(
        html,
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/fonts"),
        &options(),
    )
    .unwrap();
    let div = &frame.layout_dump.root.children[1].children[0];
    assert_eq!(div.children[0].rect.y - div.rect.y, 16.);
    assert_eq!(div.rect.height, 46.);
}

#[test]
#[ignore = "需要锁定的日文字体"]
fn fractional_size_uses_a_shared_rounded_em() {
    let html = r#"<!doctype html><html lang="ja"><link rel="stylesheet" href="fonts.css">
      <style>body{font-family:var(--fl-font-japanese);font-size:16.8px}</style>
      <body><ruby>灯<rt>とう</rt></ruby></body></html>"#;
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/fonts");
    // 默认 Exact 后端保留 16.8px 与 8.4px 双精度（不截断为 16.79px），间距为 8px；
    // 归档 Blink 后端经 1/100 px 截断后为 7px。
    let exact = render_html(html, &base, &options()).unwrap();
    let exact_ruby = &exact.layout_dump.root.children[1].children[0];
    assert_eq!(exact_ruby.rect.y - exact_ruby.children[0].rect.y, 8.);

    let legacy = fl_engine::glyph_metrics::with_backend(
        fl_engine::glyph_metrics::GlyphMetricsBackend::FreeType,
        || render_html(html, &base, &options()),
    )
    .unwrap();
    let legacy_ruby = &legacy.layout_dump.root.children[1].children[0];
    assert_eq!(legacy_ruby.rect.y - legacy_ruby.children[0].rect.y, 7.);
}

#[test]
#[ignore = "需要锁定的日文字体"]
fn short_grouped_ruby_moves_as_a_whole() {
    // 基文 3 个字形、注音 5 个字形，属于 Blink `IsMonolithicRuby` 的整块：整列移到下一行，不在柱内断开。
    let html = r#"<!doctype html><html lang="ja"><link rel="stylesheet" href="fonts.css">
      <style>body{font-family:var(--fl-font-japanese);width:4em}</style>
      <body>海風<ruby>川山林<rt>a b c</rt></ruby></body></html>"#;
    let frame = render_html(
        html,
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/fonts"),
        &options(),
    )
    .unwrap();
    let body = &frame.layout_dump.root.children[1];
    let ruby = &body.children[0];
    let bases = &ruby.texts[0].clusters;
    assert!(body.texts[0].clusters[0].rects[0].y < bases[0].rects[0].y);
    assert_eq!(bases[0].rects[0].y, bases[2].rects[0].y);
    let reading = &ruby.children[0].texts[0].clusters;
    assert!(reading.iter().all(|c| c.rects.len() == 1));
}

#[test]
#[ignore = "需要锁定的日文字体"]
fn grouped_ruby_wraps_at_shared_opportunities() {
    // 注音 11 个字形，超过 Blink `IsMonolithicRuby` 的 8 字形上限，可在柱内断开。
    // Chrome：「川山 / aaa」留在首行，「林 / bbb ccc」折到第二行。
    let html = r#"<!doctype html><html lang="ja"><link rel="stylesheet" href="fonts.css">
      <style>body{font-family:var(--fl-font-japanese);width:4em}</style>
      <body>海風<ruby>川山林<rt>aaa bbb ccc</rt></ruby></body></html>"#;
    let frame = render_html(
        html,
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/fonts"),
        &options(),
    )
    .unwrap();
    let ruby = &frame.layout_dump.root.children[1].children[0];
    let bases = &ruby.texts[0].clusters;
    let rt = &ruby.children[0];
    let reading = &rt.texts[0].clusters;
    assert_eq!(bases[0].rects[0].y, bases[1].rects[0].y);
    assert!(bases[1].rects[0].y < bases[2].rects[0].y);
    assert_eq!(reading[3].rects.len(), 2);
    assert!(reading[3].rects.iter().all(|r| r.width == 0.0));
    assert_eq!(reading[3].rects[0].y, reading[2].rects[0].y);
    assert_eq!(reading[3].rects[1].y, reading[4].rects[0].y);
    assert!(rt.rect.height > reading[0].rects[0].height);
}

#[test]
#[ignore = "需要锁定的日文字体"]
fn mixed_size_headword_uses_shared_baseline() {
    let html = r#"<!doctype html><html lang="ja"><link rel="stylesheet" href="fonts.css">
      <style>body{margin:0;font-family:var(--fl-font-japanese);font-size:14px;line-height:1.5}strong{font-size:1.9em}</style>
      <body><span><strong><ruby>風<rt>かざ</rt></ruby></strong></span></body>"#;
    let frame = render_html(
        html,
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/fonts"),
        &options(),
    )
    .unwrap();
    let body = &frame.layout_dump.root.children[1];
    let outer = &body.children[0];
    let inner = &outer.children[0];
    let ruby = &inner.children[0];
    assert_eq!(outer.rect.height, 20.);
    assert_eq!(inner.rect, ruby.rect);
    assert_eq!(ruby.rect.height, 39.);
    assert_eq!(body.rect.height, 46.890625);
    assert_eq!(outer.rect.y - ruby.rect.y, 15.);
}

#[test]
#[ignore = "需要锁定的日文字体"]
fn ruby_layout_unit_remainder_does_not_widen_last_glyph() {
    let html = r#"<!doctype html><html lang="ja"><link rel="stylesheet" href="fonts.css">
      <style>body{font-family:var(--fl-font-japanese);font-size:25px;margin:0}</style>
      <body><ruby>漢字<rt>かんじ</rt></ruby></body>"#;
    // 期望值按 DirectWrite 的整数前进宽度推导；FreeType 模型见 tests/glyph_metrics.rs。
    let frame = fl_engine::glyph_metrics::with_backend(
        fl_engine::glyph_metrics::GlyphMetricsBackend::DirectWrite,
        || {
            render_html(
                html,
                &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/fonts"),
                &options(),
            )
        },
    )
    .unwrap();
    let ruby = &frame.layout_dump.root.children[1].children[0];
    let rt = &ruby.children[0];
    let last = rt.texts[0].clusters[2].rects[0];
    assert_eq!(last.x, 35.421875);
    assert_eq!(last.x + last.width, 50.);
}

#[test]
fn exact_ruby_uses_the_last_layout_unit_on_both_tracks() {
    for vertical in [false, true] {
        for (base, reading) in [(0.015625, 0.), (0., 0.015625)] {
            let axis = if vertical {
                "vertical-rl"
            } else {
                "horizontal-tb"
            };
            let html = format!(
                r#"<!doctype html><style>
                @font-face{{font-family:Square;src:url(ahem.woff)}}
                body{{margin:0;writing-mode:{axis};font:20px/2 Square;text-orientation:upright;letter-spacing:{base}px}}
                rt{{font-size:20px;letter-spacing:{reading}px}}
                </style><body><ruby>X<rt>a</rt></ruby></body>"#
            );
            let frame = render_html(
                &html,
                &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/assets"),
                &options(),
            )
            .unwrap();
            let ruby = &frame.layout_dump.root.children[1].children[0];
            for n in [ruby, &ruby.children[0]] {
                let r = n.texts[0].clusters[0].rects[0];
                let (start, size, text_start, text_size) = if vertical {
                    (n.rect.y, n.rect.height, r.y, r.height)
                } else {
                    (n.rect.x, n.rect.width, r.x, r.width)
                };
                assert_eq!(size, 20.015625, "{axis} {base} {reading} {}", n.tag);
                assert_eq!((start, size), (text_start, text_size));
            }
        }
    }
}

/// 选择框具有 1/64 px 边界，但绘制笔尖必须保留完整的整形精度。
/// 使用仓库内的等宽字体，不需要下载对照字体或启用 Skia。
#[test]
fn horizontal_annotation_keeps_glyph_precision() {
    let html = r#"<!doctype html><style>
        @font-face { font-family: LocalAhem; src: url('ahem.woff') format('woff'); }
        body { font-family: LocalAhem; }
        rt { font-size: 8.8px; }
        </style><body><ruby>X<rt>ab</rt></ruby></body>"#;
    let frame = render_html(
        html,
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/assets"),
        &options(),
    )
    .unwrap();
    let glyphs = frame
        .display_list
        .items
        .iter()
        .find_map(|item| match item {
            DisplayItem::GlyphRun { glyphs, .. } if glyphs.len() == 2 => Some(glyphs),
            _ => None,
        })
        .expect("注音应有两个字形");
    let next = glyphs[0].x + glyphs[0].x_advance;
    assert!((next * 64.0 - (next * 64.0).round()).abs() > 1e-5);
    assert!((glyphs[1].x - next).abs() < 1e-9);
    let rt = &frame.layout_dump.root.children[1].children[0].children[0];
    let edge = rt.texts[0].clusters[1].rects[0].x;
    assert_eq!(edge, (next * 64.0).floor() / 64.0);
}

#[test]
fn ruby_preserves_independent_paint_fragments() {
    let html = r#"<!doctype html><style>
        @font-face { font-family: LocalAhem; src: url('ahem.woff') format('woff'); }
        body { font-family: LocalAhem; font-size: 17.6px; }
        .accent { color: #a63434; }
        </style><body><ruby>X<span class="accent">Y</span><rt>a<span class="accent">b</span>cd</rt></ruby></body>"#;
    let frame = render_html(
        html,
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/assets"),
        &options(),
    )
    .unwrap();
    let mut accent_sizes = Vec::new();
    for item in &frame.display_list.items {
        if let DisplayItem::GlyphRun {
            font_size,
            glyphs,
            color: [166, 52, 52, 255],
            ..
        } = item
        {
            assert_eq!(glyphs.len(), 1);
            let origin = glyphs[0].x;
            assert_eq!(
                origin * 64.0,
                (origin * 64.0).round(),
                "新文字片段从自己的布局边界开始"
            );
            accent_sizes.push(*font_size);
        }
    }
    assert_eq!(accent_sizes.len(), 2);
    assert!(accent_sizes.iter().any(|size| *size > 10.0));
    assert!(accent_sizes.iter().any(|size| *size < 10.0));
}

const RUBY_ROW: &str = "<ruby>X<rp>(</rp><rt>x</rt><rp>)</rp></ruby>Y";
fn ruby_columns(rule: &str, body: &str) -> fl_tree::BoxNode {
    let html = format!(
        r#"<!doctype html><style>
    @font-face{{font-family:A;src:url(ahem.woff)}}
    body{{margin:0;font:20px/1.5 A}}rt{{font-size:10px}}
    div{{columns:2;column-gap:0;width:640px;height:210px;column-fill:auto}}
    p{{margin:0 0 22px}}{rule}</style><div>{body}</div>"#
    );
    let result = render_html(
        &html,
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/assets"),
        &options(),
    )
    .unwrap();
    result.layout_dump.root.children[1].children[0].clone()
}

#[test]
fn fragment_start_uses_only_space_from_its_own_column() {
    let paragraphs = format!("<p>{RUBY_ROW}</p>").repeat(16);
    for (rule, first, second) in [
        ("", 35., 30.),
        ("p{padding-top:2px}", 35., 32.),
        ("p{padding-top:2px;box-decoration-break:clone}", 35., 32.),
        ("p{height:35px}", 35., 35.),
        ("div{column-fill:balance}", 35., 35.),
    ] {
        let div = ruby_columns(rule, &paragraphs);
        for i in [0, 4, 8, 12] {
            let p = &div.children[i];
            assert_eq!(
                (p.rect.x, p.rect.y, p.rect.height),
                (320. * (i / 4) as f64, 0., first),
                "{rule}"
            );
            let ruby = &p.children[0];
            assert_eq!(ruby.children[1].rect.y, 0., "{rule}");
            assert_eq!((ruby.children[0].rect.x, ruby.children[2].rect.y), (0., 0.));
            assert_eq!(div.children[i + 1].rect.y, first + 22.);
            assert_eq!(div.children[i + 1].rect.height, second);
        }
    }
    let forced = ruby_columns("p:nth-child(3n+1){break-before:column}", &paragraphs);
    assert_eq!(forced.children[3].rect.height, 35.);
    let margin = ruby_columns(
        "p{margin:12px 0}p:nth-child(3n+1){break-before:column}",
        &paragraphs,
    );
    assert_eq!(
        (margin.children[3].rect.y, margin.children[3].rect.height),
        (12., 30.)
    );
}

#[test]
fn continuation_accounts_for_its_own_annotation_before_testing_capacity() {
    let text = vec![RUBY_ROW; 16].join("<br>");
    let div = ruby_columns("rt{font-size:20px}", &format!("<p>{text}</p>"));
    let p = &div.children[0];
    let rubies: Vec<_> = p.children.iter().filter(|c| c.tag == "ruby").collect();
    assert_eq!(rubies.len(), 16);
    for (index, column) in [(0, 0), (5, 1), (10, 2), (14, 3)] {
        let ruby = rubies[index];
        let rt = &ruby.children[1];
        assert_eq!((rt.rect.x, rt.rect.y), (320. * column as f64, 0.));
        assert_eq!(ruby.rect.y, 20.);
        assert_eq!(p.children[2 * index + 1].rect.y, 20.);
    }
}

#[test]
fn nested_first_lines_and_vertical_columns_restart_annotation_clearance() {
    let body = format!("<section><p>{RUBY_ROW}</p></section>").repeat(16);
    let nested = ruby_columns("", &body);
    assert_eq!(nested.children[1].rect.height, 30.);
    assert_eq!(nested.children[4].rect.height, 35.);
    assert_eq!(
        nested.children[4].children[0].children[0].children[1]
            .rect
            .y,
        0.
    );
    let paras = format!("<p>{RUBY_ROW}</p>").repeat(16);
    for rule in [
        "div{writing-mode:vertical-rl;width:210px;height:640px}p{margin:0 0 0 22px}",
        "div{writing-mode:vertical-lr;width:210px;height:640px}p{margin:0 22px 0 0}ruby{ruby-position:under}"
    ]{
        let div=ruby_columns(rule,&paras);
        assert_eq!(div.children[4].rect.y,320.);
        assert_eq!(div.children[0].rect.width,div.children[4].rect.width);
        assert_eq!(div.children[0].children[0].children[1].rect.x,div.children[4].children[0].children[1].rect.x);
    }
}

#[test]
fn page_start_recomputes_ruby_space_after_width_changes() {
    let body = format!("<p>{RUBY_ROW}</p>").repeat(16);
    let html = format!(
        r#"<!doctype html><style>
    @font-face{{font-family:A;src:url(ahem.woff)}}
    @page{{size:320px 210px;margin:0}}@page:left{{size:280px 210px}}
    body{{font:20px/1.5 A;margin:0}}p{{margin:0 0 22px}}rt{{font-size:10px}}
    </style><body>{body}"#
    );
    let result = fl_engine::pipeline::render_paged(
        &html,
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/assets"),
        &options(),
        &fl_engine::pipeline::Axes::default(),
        &fl_engine::paged::PageOptions::new(),
    )
    .unwrap();
    let blocks = &result.output.layout_dump.root.children[1].children;
    assert_eq!(result.pages.len(), 4);
    assert_eq!(blocks.len(), 16);
    for (i, page) in result.pages.iter().enumerate() {
        let area = page.page_area;
        assert_eq!(area.width, if i % 2 == 0 { 320. } else { 280. });
        let first = &blocks[4 * i];
        assert_eq!(
            (first.rect.x, first.rect.y, first.rect.height),
            (area.x, area.y, 35.)
        );
        assert_eq!(first.children[0].children[1].rect.y, area.y);
        assert_eq!(blocks[4 * i + 1].rect.y, area.y + 57.);
    }
}

/// 直接兄弟可借前一行的字形留白，嵌套首子只能继承两块间真正折叠的外边距。
#[test]
fn nested_annotations_do_not_borrow_the_previous_siblings_font_space() {
    for margin in [0, 1, 3, 5, 22] {
        let css = format!("div{{columns:auto}}p{{margin:0 0 {margin}px}}");
        let direct = ruby_columns(&css, &format!("<p>{RUBY_ROW}</p>").repeat(2));
        assert_eq!(direct.children[1].rect.height, 30.);
        for tag in ["section", "li"] {
            let nested = ruby_columns(&css, &format!("<{tag}><p>{RUBY_ROW}</p></{tag}>").repeat(2));
            let second = &nested.children[1].children[0];
            assert_eq!(second.rect.y, 35. + f64::from(margin));
            assert_eq!(
                second.rect.height,
                35. - f64::from(margin.min(5)),
                "{tag} {margin}"
            );
        }
    }
}

fn render_ahem_exact(css: &str, body: &str) -> fl_engine::layout::LayoutOutput {
    let html = format!(
        r#"<!doctype html><html lang="en"><style>
        @font-face{{font-family:A;src:url(ahem.woff)}}
        body,p{{margin:0}}
        p{{font:16px/24px A;hyphenate-character:"-";{css}}}
        </style><body>{body}</body></html>"#
    );
    fl_engine::glyph_metrics::with_backend(
        fl_engine::glyph_metrics::GlyphMetricsBackend::Exact,
        || {
            render_html(
                &html,
                &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/assets"),
                &options(),
            )
            .unwrap()
        },
    )
}

/// Issue #500（1）：含注音的横排行在软连字符 / 自动断字处断开时，断字符必须生成与普通行
/// 一致的命中矩形，并同时附加给断点前后两个字素簇与外层行内盒边界。
#[test]
fn horizontal_ruby_line_hyphen_has_hit_rect_and_expands_inline_bounds() {
    let plain = render_ahem_exact("width:80px", "<p>aaaa&shy;bbb</p>");
    let ruby = render_ahem_exact("width:80px", "<p><ruby>a<rt>x</rt></ruby>aaa&shy;bbb</p>");

    let plain_clusters = &plain.layout_dump.root.children[1].children[0].texts[0].clusters;
    let ruby_clusters = &ruby.layout_dump.root.children[1].children[0].texts[0].clusters;
    // 普通行 `aaaa\u{00ad}bbb`（&shy; 在下标 4，b 在下标 5）与注音行 `aaa\u{00ad}bbb`（&shy; 在下标 3，b 在下标 4）。
    let plain_shy = &plain_clusters[4];
    let ruby_shy = &ruby_clusters[3];
    let plain_b = &plain_clusters[5];
    let ruby_b = &ruby_clusters[4];
    assert_eq!(ruby_shy.text, "\u{00ad}");
    assert_eq!(
        ruby_shy.rects.len(),
        2,
        "软连字符应包含自身零宽矩形与生成的断字符矩形"
    );
    assert_eq!(ruby_shy.rects[0].width, 0.);
    assert_eq!(ruby_shy.rects[1].width, 16.);
    assert_eq!(ruby_shy.rects[1].x, 64.);
    assert_eq!(ruby_shy.rects[1].width, plain_shy.rects[1].width);
    assert_eq!(ruby_shy.rects[1].x, plain_shy.rects[1].x);
    assert_eq!(ruby_shy.rects[1].height, plain_shy.rects[1].height);
    assert_eq!(
        ruby_b.rects.len(),
        2,
        "下一行首字素应包含行尾断字符矩形与自身矩形"
    );
    assert_eq!(ruby_b.rects[0], ruby_shy.rects[1]);
    assert_eq!(ruby_b.rects[1].x, 0.);
    assert!(ruby_b.rects[1].y > ruby_b.rects[0].y);
    assert_eq!(ruby_b.rects[0].width, plain_b.rects[0].width);
    // 生成的断字符字形在显示列表中只绘制一次，且 x 坐标与命中矩形一致。
    let ruby_glyphs: Vec<_> = ruby
        .display_list
        .items
        .iter()
        .filter_map(|item| match item {
            DisplayItem::GlyphRun { glyphs, .. } => Some(glyphs),
            _ => None,
        })
        .flatten()
        .collect();
    // a(基文) + x(注音) + aaa + -(断字符) + bbb = 9 个字形。
    assert_eq!(ruby_glyphs.len(), 9);
    assert!(
        ruby_glyphs
            .iter()
            .any(|g| (g.x - ruby_shy.rects[1].x).abs() < 1e-6),
        "断字符字形起点应与命中矩形对齐"
    );

    // 含注音行中被 <span> 包裹的断字（分别测试被剔除与带背景的行内盒）：首行边界应涵盖断字符。
    for span_style in ["", "background:#eee"] {
        let wrapped = render_ahem_exact(
            "width:80px",
            &format!(
                "<p><ruby>a<rt>x</rt></ruby><span style=\"{span_style}\">aaa&shy;bbb</span></p>"
            ),
        );
        let span = &wrapped.layout_dump.root.children[1].children[0].children[1];
        assert_eq!(span.tag, "span");
        assert_eq!(span.fragments.len(), 2, "span_style={span_style}");
        assert_eq!(
            (span.fragments[0].x, span.fragments[0].width),
            (16., 64.),
            "span 首行片段应包含行尾 16px 断字符（span_style={span_style}）"
        );
        assert_eq!(
            span.rect.x + span.rect.width,
            80.,
            "span_style={span_style}"
        );
    }

    // RTL 词在含注音横排行中断字：断字符命中矩形位于词的左侧，且前后字素簇共享同一矩形。
    let rtl = render_ahem_exact(
        "width:80px;text-wrap:stable",
        "<p>x <ruby>y<rt>r</rt></ruby><bdo dir=rtl>a&shy;defgh</bdo></p>",
    );
    let bdo = &rtl.layout_dump.root.children[1].children[0].children[1];
    let bdo_clusters = &bdo.texts[0].clusters;
    let rtl_shy = &bdo_clusters[1];
    let rtl_d = &bdo_clusters[2];
    assert_eq!(rtl_shy.text, "\u{00ad}");
    assert_eq!(rtl_shy.rects.len(), 2);
    assert_eq!(rtl_shy.rects[0].width, 0.);
    assert_eq!((rtl_shy.rects[1].x, rtl_shy.rects[1].width), (48., 16.));
    assert_eq!(rtl_d.rects.len(), 2);
    assert_eq!(rtl_d.rects[0], rtl_shy.rects[1]);

    // 空连字符串：仍向断点两侧暴露零宽矩形，不伪造可见宽度。
    let empty = render_ahem_exact(
        r#"width:64px;hyphenate-character:"""#,
        "<p><ruby>a<rt>x</rt></ruby>aaa&shy;bbb</p>",
    );
    let empty_clusters = &empty.layout_dump.root.children[1].children[0].texts[0].clusters;
    assert_eq!(empty_clusters[3].rects.len(), 2);
    assert_eq!(empty_clusters[3].rects[1].width, 0.);
    assert_eq!(empty_clusters[4].rects.len(), 2);
    assert_eq!(empty_clusters[4].rects[0], empty_clusters[3].rects[1]);

    // 自动断字（hyphens: auto，无 &shy;）与多字符连字符串（"=="）在含注音行下同样生成命中矩形。
    let multi = render_ahem_exact(
        r#"width:96px;hyphenate-character:"==""#,
        "<p><ruby>a<rt>x</rt></ruby>aaa&shy;bbb</p>",
    );
    let multi_clusters = &multi.layout_dump.root.children[1].children[0].texts[0].clusters;
    assert_eq!(multi_clusters[3].rects.len(), 2);
    assert_eq!(
        (
            multi_clusters[3].rects[1].x,
            multi_clusters[3].rects[1].width
        ),
        (64., 32.)
    );
    assert_eq!(multi_clusters[4].rects[0], multi_clusters[3].rects[1]);

    let auto_hyp = render_ahem_exact(
        "width:160px;hyphens:auto;text-wrap:stable",
        "<p><ruby>a<rt>x</rt></ruby> internationalization end</p>",
    );
    let auto_clusters = &auto_hyp.layout_dump.root.children[1].children[0].texts[0].clusters;
    let break_after = auto_clusters
        .iter()
        .position(|c| c.rects.len() == 2 && c.rects[1].width == 16.)
        .expect("含注音行的自动断字应产出 16px 断字符命中矩形");
    assert_eq!(
        auto_clusters[break_after + 1].rects[0],
        auto_clusters[break_after].rects[1]
    );
    assert!(
        auto_clusters[break_after + 1].rects[1].y > auto_clusters[break_after].rects[1].y,
        "断字后下一字素应在第二行"
    );
}

/// Issue #500（2）：竖排注音基文里的替换元素（`<img>`）与行内块（`inline-block`）
/// 必须正常排版、按行内轴前进并计入列宽与镜像坐标，不得退化为 0×0。
#[test]
fn vertical_ruby_base_keeps_replaced_and_inline_block_geometry() {
    // 1. 复现用例：竖排注音基文含 <img>。
    let img_out = render_ahem_exact(
        "writing-mode:vertical-rl",
        "<p><ruby>b<img width=16 height=16>c<rt>x</rt></ruby></p>",
    );
    let p = &img_out.layout_dump.root.children[1].children[0];
    let ruby = &p.children[0];
    let img = &ruby.children[0];
    assert_eq!(img.tag, "img");
    let b_rect = ruby.texts[0].clusters[0].rects[0];
    let c_rect = ruby.texts[1].clusters[0].rects[0];
    assert_eq!((img.rect.width, img.rect.height), (16., 16.));
    assert_eq!(img.rect.x, b_rect.x);
    assert_eq!(b_rect.y, 0.);
    assert_eq!(img.rect.y, 16.);
    assert_eq!(c_rect.y, 32.);
    assert_eq!(ruby.rect.height, 48.);

    // 2. 竖排注音基文含 inline-block（内部文字随原子盒整体平移到位）。
    let ib_out = render_ahem_exact(
        "writing-mode:vertical-rl",
        r#"<p><ruby>b<span style="display:inline-block">de</span>c<rt>x</rt></ruby></p>"#,
    );
    let ib_ruby = &ib_out.layout_dump.root.children[1].children[0].children[0];
    let ib = &ib_ruby.children[0];
    let ib_b = ib_ruby.texts[0].clusters[0].rects[0];
    let ib_c = ib_ruby.texts[1].clusters[0].rects[0];
    let ib_d = ib.texts[0].clusters[0].rects[0];
    let ib_e = ib.texts[0].clusters[1].rects[0];
    assert_eq!(ib.rect.height, 32.);
    assert_eq!(ib_b.y, 0.);
    assert_eq!(ib.rect.y, 16.);
    assert_eq!(ib_d.y, 16.);
    assert_eq!(ib_e.y, 32.);
    assert_eq!(ib_c.y, 48.);
    assert_eq!(ib_ruby.rect.height, 64.);

    // 3. 非正方形图片加外边距：行内轴前进取 margin_height，列块轴宽取 margin_width。
    let rect_out = render_ahem_exact(
        "writing-mode:vertical-rl",
        r#"<p><ruby>b<img width=40 height=12 style="margin:2px 4px">c<rt>x</rt></ruby></p>"#,
    );
    let rect_p = &rect_out.layout_dump.root.children[1].children[0];
    let rect_ruby = &rect_p.children[0];
    let rect_img = &rect_ruby.children[0];
    let rb = rect_ruby.texts[0].clusters[0].rects[0];
    let rc = rect_ruby.texts[1].clusters[0].rects[0];
    assert_eq!((rect_img.rect.width, rect_img.rect.height), (40., 12.));
    assert_eq!(rb.y, 0.);
    assert_eq!(rect_img.rect.y, 18.);
    assert_eq!(rc.y, 32.);
    assert!(
        rect_p.rect.width >= 48.,
        "列宽应容纳 40+8px 外边距盒：{}",
        rect_p.rect.width
    );
    assert!(
        rect_img.rect.x >= rect_p.rect.x + 4. - 0.5,
        "图片左外边距不得溢出列左缘：img={:?} p={:?}",
        rect_img.rect,
        rect_p.rect
    );

    // 4. 注音长于基文时，原子盒随基文对齐内缩居中。
    let center_out = render_ahem_exact(
        "writing-mode:vertical-rl",
        "<p><ruby><img width=16 height=16><rt>xxxxxx</rt></ruby></p>",
    );
    let center_ruby = &center_out.layout_dump.root.children[1].children[0].children[0];
    let center_img = &center_ruby.children[0];
    assert_eq!((center_img.rect.width, center_img.rect.height), (16., 16.));
    assert_eq!(center_img.rect.y, 16.);
    assert_eq!(center_ruby.rect.height, 48.);

    // 5. vertical-lr、sideways-rl 与 sideways-lr（镜像）均保留 16×16 且位于 b、c 之间。
    for wm in ["vertical-lr", "sideways-rl", "sideways-lr"] {
        let out = render_ahem_exact(
            &format!("writing-mode:{wm};height:80px"),
            "<p><ruby>b<img width=16 height=16>c<rt>x</rt></ruby></p>",
        );
        let r = &out.layout_dump.root.children[1].children[0].children[0];
        let im = &r.children[0];
        let b = r.texts[0].clusters[0].rects[0];
        let c = r.texts[1].clusters[0].rects[0];
        assert_eq!((im.rect.width, im.rect.height), (16., 16.), "{wm}");
        let lo = b.y.min(c.y);
        let hi = b.y.max(c.y);
        assert!(
            im.rect.y > lo && im.rect.y < hi,
            "{wm}: img 应位于 b 与 c 之间：b={b:?} img={:?} c={c:?}",
            im.rect
        );
    }

    // 6. 竖排收缩适应高度（inline-block 自动高度）正确计入注音基文里的图片高度。
    let fit_out = render_ahem_exact(
        "writing-mode:vertical-rl",
        r#"<p><span style="display:inline-block"><ruby>b<img width=16 height=20>c<rt>x</rt></ruby></span></p>"#,
    );
    let fit_box = &fit_out.layout_dump.root.children[1].children[0].children[0];
    assert_eq!(fit_box.rect.height, 52.);

    // 7. 竖排注音基文内被 <span> 包裹的图片同样保留外层行内盒几何与占位。
    let span_img_out = render_ahem_exact(
        "writing-mode:vertical-rl",
        "<p><ruby>b<span><img width=16 height=16></span>c<rt>x</rt></ruby></p>",
    );
    let span_ruby = &span_img_out.layout_dump.root.children[1].children[0].children[0];
    let inner_span = &span_ruby.children[0];
    let inner_img = &inner_span.children[0];
    assert_eq!(inner_span.tag, "span");
    assert_eq!(inner_img.tag, "img");
    assert_eq!((inner_img.rect.width, inner_img.rect.height), (16., 16.));
    assert_eq!(inner_img.rect.y, 16.);
    assert_eq!((inner_span.rect.y, inner_span.rect.height), (16., 16.));
}
