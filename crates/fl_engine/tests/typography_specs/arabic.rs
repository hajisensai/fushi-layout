//! ALREQ §7.2.5。由同一段的自然宽和对齐后字素矩形之差定位实际延展点。
use super::{
    base_options, conformance_fonts_dir, render_parsed_dom, Axes, BoxNode, Cluster, DisplayItem,
    DomTree,
};

// 这里的段落只包含纯文字或一串无嵌套的 span，逐个文本节点核对原文和矩形。
fn clusters(p: &BoxNode) -> Vec<&Cluster> {
    std::iter::once(p)
        .chain(&p.children)
        .flat_map(|node| &node.texts)
        .flat_map(|text| &text.clusters)
        .collect()
}

fn stretched(text: &str, method: &str) -> Vec<usize> {
    stretched_in("ar", text, method)
}

fn stretched_in(lang: &str, text: &str, method: &str) -> Vec<usize> {
    growth_in(lang, text, method)
        .0
        .into_iter()
        .enumerate()
        .filter_map(|(i, gain)| (gain > 1. / 64.).then_some(i))
        .collect()
}

fn growth_in(lang: &str, text: &str, method: &str) -> (Vec<f64>, f64) {
    let fonts = conformance_fonts_dir().expect("需要锁定的 Noto Naskh Arabic");
    let html = format!(
        r#"<!doctype html><html lang="{lang}" dir="rtl"><link rel="stylesheet" href="fonts.css">
        <style>body {{ margin:0; font:20px/1.6 var(--fl-font-arabic) }}
        p {{margin:0;width:180px}}
        .j {{text-align:justify;text-align-last:justify;text-justify:{method}}}</style>
        <body><p>{text}</p><p class="j">{text}</p></body></html>"#
    );
    let (output, _) = render_parsed_dom(
        DomTree::parse_document(&html),
        &fonts,
        &base_options("spec/arabic-word-boundary.html"),
        &Axes::default(),
    )
    .unwrap();
    let paragraphs = &output.layout_dump.root.children[1].children;
    let original = clusters(&paragraphs[0]);
    let justified = clusters(&paragraphs[1]);
    assert_eq!(original.len(), justified.len());
    let mut changes = Vec::new();
    let mut width = 0.;
    for (i, (before, after)) in original.iter().zip(justified).enumerate() {
        assert_eq!((before.offset, &before.text), (after.offset, &after.text));
        assert_eq!(before.rects.len(), after.rects.len());
        if before.rects.is_empty() {
            changes.push(0.);
            continue;
        }
        let diff = after.rects[0].width - before.rects[0].width;
        assert!(diff >= -1. / 64., "{text} {i} {diff}");
        changes.push(diff);
        width += after.rects[0].width;
    }
    (changes, width)
}

#[test]
fn element_boundaries_do_not_split_a_word() {
    for method in ["auto", "kashida"] {
        for word in [
            "نسخكتب",
            "<span>نسخ</span><span>كتب</span>",
            "<span>نسخ</span><span style='color:red'>كتب</span>",
            "<span style='display:contents'>نسخ</span><span>كتب</span>",
            // 未断开的 <wbr> 不产生词界。
            "نسخ<wbr>كتب",
        ] {
            assert_eq!(stretched(word, method), [1], "{method} {word}");
        }
        // 首选接缝恰在标签或 <wbr> 处时，与连续文本选同一处。
        for word in [
            "<span>نس</span><span>خكتب</span>",
            "نس<wbr>خكتب",
            "نس&shy;خكتب",
        ] {
            assert_eq!(stretched(word, method), [1], "{method} {word}");
        }
    }
}

#[test]
fn punctuation_separates_opportunities_without_a_space() {
    for method in ["auto", "kashida"] {
        for pair in [
            "نسخ،كتب",
            "نسخ/كتب",
            "نسخ،كَتَبَ",
            "<span>نسخ،</span><span>كتب</span>",
        ] {
            assert_eq!(stretched(pair, method), [1, 5], "{method} {pair}");
        }
        assert_eq!(stretched("عربي؟كتب!", method), [2, 6]);
    }
}

#[test]
fn persian_and_urdu_words_use_the_same_joining_rules() {
    for method in ["auto", "kashida"] {
        assert_eq!(stretched_in("fa", "گفتگو،کتاب", method), [1, 7]);
        assert_eq!(stretched_in("ur", "پہلی،کتب", method), [2, 6]);
        assert_eq!(stretched_in("fa", "می‌نویسم", method), [5]);
        assert_eq!(stretched_in("ur", "کشیدہ", method), [1]);
        assert_eq!(stretched("تَتُـِتْ", method), [1]);
        assert_eq!(stretched("نسخ،کتاب،کتب", method), [1, 5, 10]);
    }
}

#[test]
fn safe_join_is_selected_before_ranking() {
    for method in ["auto", "kashida"] {
        // 最优位置两侧颜色不同，基线带无法无痕相接，改用次优位置。
        assert_eq!(
            stretched("<span>س</span><span style='color:red'>كتب</span>", method),
            [2]
        );
        assert_eq!(stretched("ݐݑݒ", method), [1]);
        assert_eq!(stretched("سَلَام", method), [0]);
        assert_eq!(stretched("كـتب", method), [0]);
        assert_eq!(stretched("نسخ\u{200C}كتب", method), [1]);
        for blocked in ["لا", "ك\u{200C}ت", "ك\u{200D}ت", "ت", "ـ"] {
            assert!(stretched(blocked, method).is_empty(), "{method} {blocked}");
        }
    }
    for disabled in ["inter-word", "none"] {
        assert!(stretched("نسخكتب", disabled).is_empty(), "{disabled}");
    }
}

#[test]
fn an_inline_can_disable_elongation_without_disabling_the_next_word() {
    for root in ["auto", "kashida"] {
        for method in ["none", "inter-word", "inter-character"] {
            let disabled = format!("<span style='text-justify:{method}'>نسخ</span>");
            assert!(stretched(&disabled, root).is_empty(), "{root} {method}");
            let text = format!("{disabled}<span>،كتب</span>");
            assert_eq!(stretched(&text, root), [5], "{root} {method}");
        }
    }
}

#[test]
fn a_local_request_can_enable_elongation_without_enabling_other_words() {
    for outer in ["none", "inter-word"] {
        for method in ["kashida", "auto"] {
            let text = format!("<span style='text-justify:{method}'>نسخ</span><span>،كتب</span>");
            assert_eq!(stretched(&text, outer), [1], "{outer} {method}");
        }
    }
}

#[test]
fn style_filters_precede_the_one_join_per_word_choice() {
    for root in ["kashida", "auto"] {
        let text = "<span style='text-justify:none'>نسخ</span><span>كتب</span>";
        assert_eq!(stretched(text, root), [4], "{root}");
        let text = "<span>نسخ</span><span style='text-justify:none'>كتب</span>";
        assert_eq!(stretched(text, root), [1], "{root}");
    }
}

#[test]
fn explicit_and_automatic_extensions_follow_their_own_limits() {
    let text =
        "<span style='text-justify:auto'>نسخ</span><span style='text-justify:kashida'>،كتب</span>";
    let (gains, width) = growth_in("ar", text, "none");
    assert_eq!(gains.len(), 7);
    assert!(gains[1] > 1. && gains[1] <= 15. + 1. / 64., "{gains:?}");
    assert!(gains[5] > 15. + 1. / 64., "{gains:?}");
    assert!((width - 180.).abs() < 0.15, "{width} {gains:?}");
}

#[test]
fn mixed_elongation_leaves_the_word_separator_its_share() {
    let text="<span style='text-justify:auto'>نسخ</span><span> </span><span style='text-justify:kashida'>كتب</span>";
    let (gains, width) = growth_in("ar", text, "inter-word");
    assert_eq!(gains.len(), 7);
    let total: f64 = gains.iter().sum();
    assert!(gains[1] > 1. && gains[1] <= 15. + 1. / 64., "{gains:?}");
    assert!((gains[3] - total * 0.15).abs() < 0.1, "{gains:?}");
    assert!(gains[5] > 15. + 1. / 64., "{gains:?}");
    assert!((width - 180.).abs() < 0.15, "{width} {gains:?}");
}

/// 行宽 `width` 的单行中各字素矩形的（左边，宽度），以及绘制的字形与接缝基线带。
struct Line {
    rects: Vec<(f64, f64)>,
    glyphs: Vec<(u16, f64)>,
    bands: Vec<(f64, f64)>,
}

fn line(text: &str, css: &str) -> Line {
    let fonts = conformance_fonts_dir().expect("需要锁定的 Noto Naskh Arabic");
    let html = format!(
        r#"<!doctype html><html lang="ar" dir="rtl"><link rel="stylesheet" href="fonts.css">
        <style>body {{ margin:0; font:20px/1.6 var(--fl-font-arabic) }}
        p {{margin:0;width:220px;text-align:justify;text-align-last:justify;{css}}}</style>
        <body><p>{text}</p></body></html>"#
    );
    let (output, _) = render_parsed_dom(
        DomTree::parse_document(&html),
        &fonts,
        &base_options("spec/arabic-seam.html"),
        &Axes::default(),
    )
    .unwrap();
    let mut out = Line {
        rects: clusters(&output.layout_dump.root.children[1].children[0])
            .iter()
            .filter(|c| c.text != "\u{ad}")
            .flat_map(|c| &c.rects)
            .map(|r| (r.x, r.width))
            .collect(),
        glyphs: Vec::new(),
        bands: Vec::new(),
    };
    for item in &output.display_list.items {
        match item {
            DisplayItem::GlyphRun { glyphs, .. } => {
                // <wbr> 的 U+200B 字形不可见，也不占宽度。
                let visible = glyphs.iter().filter(|g| g.x_advance != 0.);
                out.glyphs.extend(visible.map(|g| (g.glyph_id, g.x)));
            }
            DisplayItem::FillRect { rect, .. } if rect.height < 5. => {
                out.bands.push((rect.x, rect.width));
            }
            _ => {}
        }
    }
    out.glyphs.sort_by(|a, b| a.1.total_cmp(&b.1));
    out.bands.sort_by(|a, b| a.0.total_cmp(&b.0));
    // 元素内的文本在转储里排在子节点之后，统一按视觉次序从右到左比较。
    out.rects.sort_by(|a, b| b.0.total_cmp(&a.0));
    out
}

/// 一行至多拆成四段，每段宽度各向上取整到 1/64px。
fn assert_close(actual: &[(f64, f64)], expected: &[(f64, f64)], case: &str) {
    assert_eq!(actual.len(), expected.len(), "{case}");
    for (a, b) in actual.iter().zip(expected) {
        assert!(
            (a.0 - b.0).abs() <= 4. / 64. && (a.1 - b.1).abs() <= 4. / 64.,
            "{case} {actual:?} {expected:?}"
        );
    }
}

#[test]
fn a_seam_between_paint_segments_is_shared_like_continuous_text() {
    // 有词间空格时，显式延展占余量的 85%，两词各半，空格得其余 15%。
    let natural = line("بت بت", "text-align-last:start");
    let slack = 220. - natural.rects.iter().map(|r| r.1).sum::<f64>();
    for color in ["#111", "rgba(17,17,17,.5)"] {
        let css = format!("text-justify:kashida;color:{color}");
        let plain = line("بت بت", &css);
        let gains: Vec<f64> = plain
            .rects
            .iter()
            .zip(&natural.rects)
            .map(|(a, b)| a.1 - b.1)
            .collect();
        for (gain, share) in gains.iter().zip([0.425, 0., 0.15, 0.425, 0.]) {
            assert!((gain - slack * share).abs() < 0.1, "{gains:?} {slack}");
        }
        for text in [
            "ب<wbr>ت ب<wbr>ت",
            "ب&shy;ت ب&shy;ت",
            "<span>ب</span><span>ت</span> <b style='font-weight:inherit'>ب</b>ت",
        ] {
            let split = line(text, &css);
            assert_close(&split.rects, &plain.rects, text);
            // 右侧字形平移，接缝处的平铺字形或基线带与连续文本落在同一处。
            assert_eq!(split.glyphs.len(), plain.glyphs.len(), "{text}");
            for (a, b) in split.glyphs.iter().zip(&plain.glyphs) {
                assert_eq!(a.0, b.0, "{text}");
                assert!((a.1 - b.1).abs() <= 4. / 64., "{text} {a:?} {b:?}");
            }
            assert_close(&split.bands, &plain.bands, text);
            if color != "#111" {
                assert_eq!(split.bands.len(), 2, "{text}");
            }
        }
    }
}

#[test]
fn automatic_elongation_keeps_its_place_and_limit_across_a_wbr() {
    // 自动延展至多 0.75em，即 15px，落在词尾 ت 之前的 ي 上。
    let natural = line("بيت", "text-align-last:start");
    for text in [
        "بيت",
        "ب<wbr>ي<wbr>ت",
        "بي<wbr>ت",
        "ب<wbr>يت",
        "بي<wbr><wbr>ت",
        "بي<span>ت</span>",
    ] {
        let stretched = line(text, "");
        let gains: Vec<f64> = stretched
            .rects
            .iter()
            .zip(&natural.rects)
            .map(|(a, b)| a.1 - b.1)
            .collect();
        for (gain, expected) in gains.iter().zip([0., 15., 0.]) {
            assert!((gain - expected).abs() <= 2. / 64., "{text} {gains:?}");
        }
    }
}

#[test]
fn a_seam_needs_the_same_ink_on_both_sides() {
    // 首选接缝在 س 之后。两侧墨迹不能无痕相接时改用词尾 ب 之前的次选。
    for method in ["auto", "kashida"] {
        for css in [
            "color:red",
            "font-size:19px",
            "vertical-align:3px",
            "position:relative;top:3px",
            "opacity:.5",
            "padding-right:1px",
        ] {
            let text = format!("<span>نس</span><span style='{css}'>خكتب</span>");
            assert_eq!(stretched(&text, method), [4], "{method} {css}");
        }
    }
}

#[test]
fn the_common_ancestor_controls_a_seam_between_elements() {
    // CSS Text 3 §6.4.1。两侧元素自身的声明不影响它们之间的接缝。
    let text = "<span style='text-justify:none'>نس</span><span>خ</span>";
    assert_eq!(stretched(text, "kashida"), [1]);
    let text =
        "<span style='text-justify:kashida'>نس</span><span style='text-justify:kashida'>خ</span>";
    assert_eq!(stretched(text, "inter-word"), [0]);
}
