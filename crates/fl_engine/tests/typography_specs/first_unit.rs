use super::{base_options, conformance_fonts_dir, glyphs_with_color, render_html};

#[test]
fn first_letter_keeps_an_orthographic_unit_across_inline_nodes() {
    let Some(fonts_dir) = conformance_fonts_dir() else {
        return;
    };
    for (lang, font, start, continuation, rest) in [
        ("hi", "devanagari", "क्", "ष", "त"),
        ("bn", "bengali", "ক্", "ষ্মী", "ক"),
        ("ta", "tamil", "ஸ்", "ரீ", "ரா"),
        ("te", "telugu", "క్", "ష", "త"),
        ("gu", "gujarati", "ક્", "ષ", "ત"),
        ("si", "sinhala", "ක්", "\u{200d}ෂ", "ක"),
        ("th", "thai", "เ", "มื", "อง"),
        ("lo", "lao", "ເ", "ມື", "ອງ"),
        ("km", "khmer", "ខ្", "មែ", "រ"),
        ("my", "myanmar", "လိ", "ပ်", "လိ"),
        ("bo", "tibetan", "ས", "ྐད་", "བོད་"),
        ("en", "latin", "e", "\u{301}", "te"),
        ("ru", "cyrillic", "и", "\u{306}", "од"),
        ("el", "greek", "α", "\u{301}", "λ"),
        ("ar", "arabic", "ب", "\u{650}", "ت"),
    ] {
        let unit = format!("{start}{continuation}");
        assert_eq!(
            fl_engine::akshara::first_akshara_len(&format!("{unit}{rest}")),
            unit.len(),
            "{lang}"
        );
        for declaration in [
            "font-size:40px",
            "initial-letter:2",
            "float:left;font-size:40px",
        ] {
            let render = |text: &str| {
                let html = format!(
                    r#"<!doctype html><html lang="{lang}"><link rel="stylesheet" href="fonts.css">
                    <style>body{{margin:0;font:20px/1.6 var(--fl-font-{font})}}
                    p{{margin:0;color:#111}} p::first-letter{{{declaration};color:#e01010}}</style>
                    <body><p>{text}</p>"#
                );
                let out = render_html(
                    &html,
                    &fonts_dir,
                    &base_options("spec/first-letter-unit.html"),
                )
                .unwrap();
                let first = glyphs_with_color(&out.display_list, [224, 16, 16, 255]);
                let tail = glyphs_with_color(&out.display_list, [17, 17, 17, 255]);
                (first, tail)
            };
            let reference = render(&format!("{unit}{rest}"));
            assert!(
                !reference.0.is_empty() && !reference.1.is_empty(),
                "{lang} {declaration} {reference:?}"
            );
            let split = render(&format!("{start}<span>{continuation}{rest}</span>"));
            assert_eq!(split, reference, "{lang} {declaration}");
        }
    }
}

fn selected(lang: &str, text: &str, css: &str) -> Vec<u16> {
    let dir = conformance_fonts_dir().expect("语种测试需要锁定字体");
    let html = format!(
        r#"<!doctype html><html lang="{lang}"><link rel="stylesheet" href="fonts.css">
        <style>body{{margin:0;font:20px/2 var(--fl-font-latin)}}p{{margin:0;color:#111}}p::first-letter{{color:#e01010}}{css}</style>
        <body><p>{text}</p>"#
    );
    let out = render_html(&html, &dir, &base_options("spec/letter-range.html")).unwrap();
    super::glyph_ids_with_color(&out.display_list, [224, 16, 16, 255])
}

#[test]
fn dutch_digraph_uses_the_blocks_language_and_keeps_each_cluster() {
    for (source, expected) in [
        ("IJssel", "IJ"),
        ("ij<span>s</span>", "ij"),
        ("i<span>Jssel</span>", "iJ"),
        ("<span lang='en'>I</span>jzer", "Ij"),
        (
            "<span>I</span><span>\u{301}J\u{301}sel</span>",
            "I\u{301}J\u{301}",
        ),
        ("“ij.” thee", "“ij.”"),
        ("I<!--同一个元素-->Jssel", "IJ"),
        ("Ĳssel", "Ĳ"),
        ("i j", "i"),
        ("it", "i"),
    ] {
        let reference = selected("en", expected, "p{color:#e01010}");
        assert!(!reference.is_empty(), "{source}");
        for lang in ["nl", "NL-nl", "nl-BE"] {
            assert_eq!(selected(lang, source, ""), reference, "{lang} {source}");
        }
    }
    for lang in ["en", "nld", "de", ""] {
        assert_eq!(
            selected(lang, "<span lang='nl'>i</span>js", ""),
            selected("en", "i", ""),
            "{lang}"
        );
    }
}

#[test]
fn inline_context_defines_which_text_may_join_the_letter() {
    let together = selected("en", "e\u{301}t", "");
    let alone = selected("en", "et", "");
    assert!(!alone.is_empty() && alone != together);
    for text in [
        "<span>e</span><span>\u{301}t</span>",
        "<span style='display:contents'>e</span>\u{301}t",
        "e<span hidden>X</span>\u{301}t",
        "e<span style='position:absolute'>X</span>\u{301}t",
        "e<span style='float:left'>X</span>\u{301}t",
        "e<br style='display:none'>\u{301}t",
        "e<!--x-->\u{301}t",
    ] {
        assert_eq!(selected("en", text, ""), together, "{text}");
    }
    assert_eq!(
        selected("en", "\u{301}t", "p::before{content:'e'}"),
        together
    );
    for barrier in [
        "<br>",
        "<wbr>",
        "<span style='display:inline-block'>X</span>",
        "<img alt='x'>",
        "<ruby>X<rt>Y</rt></ruby>",
    ] {
        let text = format!("e{barrier}\u{301}t");
        assert_eq!(selected("en", &text, ""), alone, "{barrier}");
    }
    // CSS Pseudo 4 §2.2.3 允许跨元素的标点选择第一个元素。与现有
    // pseudo-first-letter-range 对照一致，不能把另一元素内独立的字也搬走。
    assert_eq!(
        selected("en", "“<span>B</span>” cd", ""),
        selected("en", "“", "p{color:#e01010}")
    );
    assert_eq!(
        selected("en", "B<span>”</span> cd", ""),
        selected("en", "B", "")
    );
    assert_eq!(
        selected("en", "“<!--x-->B<!--y-->” cd", ""),
        selected("en", "“B” cd", "")
    );
}

#[test]
fn split_letter_keeps_the_line_origin_in_rtl_and_both_vertical_flows() {
    let Some(dir) = conformance_fonts_dir() else {
        return;
    };
    for (lang, font, split, joined, dir_css) in [
        (
            "hi",
            "devanagari",
            "<span>क</span><span>्</span>षत्रिय",
            "क्षत्रिय",
            "ltr",
        ),
        (
            "ar",
            "arabic",
            "<span>ب</span><span>\u{650}</span>ت",
            "ب\u{650}ت",
            "rtl",
        ),
        (
            "en",
            "latin",
            "<span>e</span><span>\u{301}</span>x",
            "e\u{301}x",
            "ltr",
        ),
        ("nl", "latin", "<span>i</span><span>j</span>s", "ijs", "ltr"),
    ] {
        for mode in ["horizontal-tb", "vertical-rl", "vertical-lr"] {
            for style in [
                "font-size:40px",
                "initial-letter:2",
                "float:left;font-size:40px",
            ] {
                let render = |text: &str| {
                    let html = format!(
                        r#"<!doctype html><html lang="{lang}"><link rel="stylesheet" href="fonts.css">
                    <style>body{{writing-mode:{mode};direction:{dir_css};margin:0;font:20px/1.6 var(--fl-font-{font})}}
                    p{{margin:0;color:#111}} p::first-letter{{{style};color:#e01010}}</style>
                    <body><p>{text}</p>"#
                    );
                    let out =
                        render_html(&html, &dir, &base_options("spec/letter-axis.html")).unwrap();
                    let letter = glyphs_with_color(&out.display_list, [224, 16, 16, 255]);
                    let rest = glyphs_with_color(&out.display_list, [17, 17, 17, 255]);
                    (letter, rest)
                };
                let expected = render(joined);
                assert!(
                    !expected.0.is_empty() && !expected.1.is_empty(),
                    "{lang} {mode} {style}"
                );
                assert_eq!(render(split), expected, "{lang} {mode} {style}");
            }
        }
    }
}

/// CSS Pseudo 4 §2.2.1 的首字文本不含 U+3000。同一节点与单独包裹时版面相同。
#[test]
fn ideographic_indent_before_an_inline_first_letter_keeps_the_body_size() {
    let Some(dir) = conformance_fonts_dir() else {
        return;
    };
    for (mode, vertical) in [("horizontal-tb", false), ("vertical-rl", true)] {
        for text in [
            "　　从前有座山",
            "\n 　　从前有座山",
            "<b>　　</b>从前有座山",
        ] {
            let html = format!(
                r#"<!doctype html><html lang="zh-Hans"><link rel="stylesheet" href="fonts.css">
                <style>body{{margin:0;font:20px/40px "FL Noto Sans SC"}} b{{font-weight:inherit}}
                p{{margin:0;height:400px;color:#111;writing-mode:{mode}}}
                p::first-letter{{font-size:60px;line-height:60px;color:#e01010;background:#0f0}}</style>
                <body><p>{text}</p>"#
            );
            let out = render_html(&html, &dir, &base_options("spec/letter-indent.html")).unwrap();
            let clusters: Vec<_> = out.layout_dump.root.children[1].children[0]
                .clone()
                .texts_deep()
                .into_iter()
                .filter(|c| !matches!(c.0.as_str(), "\n" | " "))
                .collect();
            let mut along: Vec<_> = clusters
                .iter()
                .map(|(t, r)| {
                    let (at, size) = if vertical {
                        (r.y, r.height)
                    } else {
                        (r.x, r.width)
                    };
                    (t.as_str(), at, size)
                })
                .collect();
            // 导出按 DOM 层级排列，行内标签里的文字排在后面。
            along.sort_by(|a, b| a.1.total_cmp(&b.1));
            assert_eq!(
                along[..4],
                [
                    ("　", 0., 20.),
                    ("　", 20., 20.),
                    ("从", 40., 60.),
                    ("前", 100., 20.)
                ],
                "{mode} {text:?}"
            );
            assert_eq!(
                glyphs_with_color(&out.display_list, [224, 16, 16, 255]).len(),
                1,
                "{mode} {text:?}"
            );
        }
    }
}

trait Texts {
    fn texts_deep(&self) -> Vec<(String, fl_tree::Rect)>;
}

impl Texts for fl_tree::BoxNode {
    fn texts_deep(&self) -> Vec<(String, fl_tree::Rect)> {
        let mut out: Vec<_> = self
            .texts
            .iter()
            .flat_map(|t| &t.clusters)
            .filter_map(|c| Some((c.text.clone(), *c.rects.first()?)))
            .collect();
        out.extend(self.children.iter().flat_map(Texts::texts_deep));
        out
    }
}
