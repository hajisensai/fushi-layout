//! 未断开的 `<wbr>`、软连字符与 U+200B 不可见，两侧文字在间距规则中仍然相邻。
use super::{base_options, conformance_fonts_dir, render_html, BoxNode};
use fl_tree::Rect;

const MODES: [&str; 2] = ["horizontal-tb", "vertical-rl"];
const INVISIBLE: [&str; 3] = ["<wbr>", "&shy;", "&#x200B;"];

fn collect(node: &BoxNode, out: &mut Vec<Rect>) {
    for cluster in node.texts.iter().flat_map(|t| &t.clusters) {
        if !matches!(cluster.text.as_str(), "\u{ad}" | "\u{200b}") {
            out.extend(&cluster.rects);
        }
    }
    for child in &node.children {
        collect(child, out);
    }
}

/// 可见字素沿行内轴的（行内位置，前进宽度，块轴位置），按行序和行内位置排列。
fn layout(lang: &str, font: &str, css: &str, text: &str) -> Vec<[f64; 3]> {
    let fonts = conformance_fonts_dir().expect("锁定字体目录");
    let html = format!(
        r#"<!doctype html><html lang="{lang}"><link rel="stylesheet" href="fonts.css">
        <style>body{{margin:0;font:20px/1.6 var(--fl-font-{font})}}
        p{{margin:0;hyphens:manual;{css}}}</style><body><p>{text}</p>"#
    );
    let out = render_html(&html, &fonts, &base_options("spec/invisible.html")).unwrap();
    let p = &out.layout_dump.root.children[1].children[0];
    let mut rects = Vec::new();
    collect(p, &mut rects);
    // 元素内的文本在转储里排在子节点之后，不能按转储次序比较。
    let vertical = css.contains("vertical");
    let mut out: Vec<_> = rects
        .iter()
        .map(|r| {
            if vertical {
                [r.y, r.height, r.x]
            } else {
                [r.x, r.width, r.y]
            }
        })
        .collect();
    let line = |r: &[f64; 3]| if vertical { -r[2] } else { r[2] };
    out.sort_by(|a, b| line(a).total_cmp(&line(b)).then(a[0].total_cmp(&b[0])));
    out
}

fn assert_same(actual: &[[f64; 3]], expected: &[[f64; 3]], case: &str) {
    assert_eq!(actual.len(), expected.len(), "{case}");
    for (a, b) in actual.iter().zip(expected) {
        assert!(
            a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 2. / 64.),
            "{case}\n{actual:?}\n{expected:?}"
        );
    }
}

/// 两端对齐的单行里，`open` 所列字素之后均摊全部余量，其余字素不变。
fn assert_shares(lang: &str, font: &str, css: &str, inline: f64, text: &str, open: &[usize]) {
    let css = format!("inline-size:{inline}px;{css}");
    let start = layout(lang, font, &css, text);
    let justified = layout(
        lang,
        font,
        &format!("{css};text-align:justify;text-align-last:justify"),
        text,
    );
    let share = (inline - start.iter().map(|r| r[1]).sum::<f64>()) / open.len() as f64;
    assert!(share > 1.);
    for (i, (a, b)) in justified.iter().zip(&start).enumerate() {
        let expected = if open.contains(&i) { share } else { 0. };
        assert!(
            (a[1] - b[1] - expected).abs() < 0.1,
            "{lang} {css} {text} {i} {share} {justified:?}"
        );
    }
}

#[test]
fn invisible_separators_keep_the_syllable_opportunity() {
    for mode in MODES {
        // ก 的字宽为 12px，横排余量 220 - 36 分给两处，各 92px。
        if mode == MODES[0] {
            let css = "inline-size:220px;text-align:justify;text-align-last:justify";
            let rects = layout("th", "thai", css, "ก&#x200B;ก&#x200B;ก");
            assert!(
                (rects[1][0] - 104.).abs() < 0.1 && (rects[2][0] - 208.).abs() < 0.1,
                "{rects:?}"
            );
        }
        let css = format!("writing-mode:{mode}");
        for (lang, font, c) in [
            ("th", "thai", 'ก'),
            ("lo", "lao", 'ກ'),
            ("km", "khmer", 'ក'),
            ("my", "myanmar", 'က'),
        ] {
            for sep in ["", "<wbr>", "&shy;", "&#x200B;", "&#x200B;<wbr>"] {
                assert_shares(
                    lang,
                    font,
                    &css,
                    420.,
                    &format!("{c}{sep}{c}{sep}{c}"),
                    &[0, 1],
                );
                let text = format!("{c}{c}{sep}{c}{c} {c}{c}");
                assert_shares(lang, font, &css, 420., &text, &[0, 1, 2, 4, 5]);
            }
        }
    }
}

#[test]
fn khmer_lines_split_by_zwsp_justify_like_wbr() {
    let words = [
        "ភាសា",
        "ខ្មែរ",
        "ជា",
        "ភាសា",
        "ផ្លូវការ",
        "របស់",
        "ប្រទេស",
        "កម្ពុជា",
        "និង",
        "មាន",
        "អក្សរ",
        "ផ្ទាល់",
        "ខ្លួន",
    ];
    for mode in MODES {
        let css = format!("inline-size:230px;text-align:justify;writing-mode:{mode}");
        let plain = layout("km", "khmer", &css, &words.join("<wbr>"));
        let marked = layout("km", "khmer", &css, &words.join("&#x200B;"));
        assert!(plain.last().unwrap()[2] != plain[0][2], "应自动换行");
        assert_same(&marked, &plain, mode);
    }
}

#[test]
fn invisible_separators_do_not_open_a_numeral() {
    for mode in MODES {
        let css = format!("writing-mode:{mode};text-justify:inter-character");
        for lang in ["ja", "zh", "ko", "en"] {
            for sep in ["", "<wbr>", "&shy;", "&#x200B;"] {
                for (text, open) in [
                    (format!("漢1{sep}2漢"), &[0, 2][..]),
                    (format!("漢12{sep}3漢"), &[0, 3][..]),
                    (format!("漢25{sep}℃漢"), &[0, 3][..]),
                ] {
                    assert_shares(lang, "japanese", &css, 220., &text, open);
                }
            }
        }
    }
}

#[test]
fn automatic_justification_keeps_a_unit_attached() {
    for mode in MODES {
        for lang in ["ja", "zh"] {
            let css = format!(
                "inline-size:300px;writing-mode:{mode};text-align:justify;text-align-last:justify"
            );
            let plain = layout(lang, "japanese", &css, "漢字25℃漢字");
            for sep in INVISIBLE {
                let marked = layout(lang, "japanese", &css, &format!("漢字25{sep}℃漢字"));
                assert_same(&marked, &plain, &format!("{mode} {lang} {sep}"));
            }
        }
    }
}

#[test]
fn an_unused_wbr_keeps_autospace_and_punctuation_trimming() {
    // 和欧间距为四分字宽，即 5px。、「 合计挤压半个字宽，「 只占 10px。
    let css = "inline-size:300px";
    for sep in ["", "<wbr>", "<wbr><wbr>", "&shy;"] {
        let rects = layout("ja", "japanese", css, &format!("あ{sep}A{sep}い"));
        let widths: Vec<f64> = rects.iter().map(|r| r[1]).collect();
        assert!(
            (widths[0] - 25.).abs() <= 2. / 64.
                && (widths[1] - 17.17).abs() <= 2. / 64.
                && (widths[2] - 20.).abs() <= 2. / 64.,
            "{sep} {widths:?}"
        );
        let rects = layout("ja", "japanese", css, &format!("東京、{sep}「物語」と"));
        assert!((rects[3][1] - 10.).abs() <= 2. / 64., "{sep} {rects:?}");
    }
    for mode in MODES {
        for align in ["start", "justify"] {
            let css = format!("{css};writing-mode:{mode};text-align-last:{align}");
            for text in [
                "あ@A@い",
                "漢@12@字",
                "東京、@「物語」と",
                "「東京」@「物語」",
                "東京、@（物語）@。",
                "<b style='font-weight:inherit;letter-spacing:.01px'>東京、</b>@「物語",
                "<b style='font-weight:inherit;letter-spacing:.01px'>あ</b>@Aい",
            ] {
                let plain = layout("ja", "japanese", &css, &text.replace('@', ""));
                let marked = layout("ja", "japanese", &css, &text.replace('@', "<wbr>"));
                assert_same(&marked, &plain, &format!("{css} {text}"));
            }
        }
    }
}

#[test]
fn compression_reaches_across_an_unused_wbr() {
    // 自然宽 160px，版心 155px。两处句读后的空隙各可压缩 5px，追込 5px 时各减 2.5px。
    let css = "inline-size:155px;hanging-punctuation:none;text-align:justify";
    for mode in MODES {
        let css = format!("{css};text-align-last:justify;writing-mode:{mode}");
        for sep in ["", "<wbr>"] {
            let rects = layout(
                "ja",
                "japanese",
                &css,
                &format!("東京、{sep}大阪、{sep}京都"),
            );
            for (i, r) in rects.iter().enumerate() {
                let expected = if [2, 5].contains(&i) { 17.5 } else { 20. };
                assert!((r[1] - expected).abs() <= 2. / 64., "{css} {sep} {rects:?}");
                assert_eq!(r[2], rects[0][2], "{css} {sep}");
            }
        }
        // 西文空格的压缩同样只看两侧的字母。
        let css = css.replace("155px", "150px");
        let text = "漢字ab@ @cd@ @ef漢字漢";
        let plain = layout("ja", "japanese", &css, &text.replace('@', ""));
        let marked = layout("ja", "japanese", &css, &text.replace('@', "<wbr>"));
        assert_same(&marked, &plain, &css);
    }
}

#[test]
fn a_used_wbr_leaves_both_line_edges_unchanged() {
    // 这些位置本来就可以断行，加上标记不应改变断点，断开后行端也没有和欧间距。
    let text = "東京、「物語」と@Web@技術を、学ぶ。あ@A@い、漢字";
    for mode in MODES {
        for align in ["start", "justify"] {
            for inline in (60..=300).step_by(5) {
                let css = format!("inline-size:{inline}px;writing-mode:{mode};text-align:{align}");
                let plain = layout("ja", "japanese", &css, &text.replace('@', ""));
                let marked = layout("ja", "japanese", &css, &text.replace('@', "<wbr>"));
                assert_same(&marked, &plain, &css);
            }
        }
    }
}

#[test]
fn phrase_spaces_do_not_reach_across_an_atomic_box() {
    // 行内原子不是文字，它旁边的空格仍是词间空格，权重比为 3 : 0.35。
    let atom = "<i style='display:inline-block;width:10px;height:10px'></i>";
    let text = format!("กก {atom} กก");
    let css = "inline-size:220px;text-align:justify;text-align-last:";
    let start = layout("th", "thai", &format!("{css}start"), &text);
    let justified = layout("th", "thai", &format!("{css}justify"), &text);
    let gain = |i: usize| justified[i][1] - start[i][1];
    assert!(gain(0) > 1.);
    for space in [2, 3] {
        assert!(
            (gain(space) - gain(0) * 3. / 0.35).abs() < 0.2,
            "{justified:?}"
        );
    }
}
