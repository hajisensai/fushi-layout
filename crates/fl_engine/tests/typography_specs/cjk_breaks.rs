//! 中日韩行首禁则、引号外侧、行内取值与 break-spaces。
//! 依据 CLREQ 行首行尾禁则、KLREQ 글줄 시작 금칙、CSS Text 3 §3 与 §5。
use super::{base_options, conformance_fonts_dir, optimal_paragraph, render_html, BoxNode};
use fl_engine::style::{LineBreak, WhiteSpace, WordBreak};
use fl_engine::text::line_break_opportunities_with_white_space;
use LineBreak::{Anywhere, Auto, Loose, Normal, Strict};

fn split(text: &str, line: LineBreak, word: WordBreak, space: WhiteSpace, lang: &str) -> String {
    let mut out = String::new();
    let mut from = 0;
    for at in line_break_opportunities_with_white_space(text, line, word, space, Some(lang)) {
        out.push_str(&text[from..at]);
        if at < text.len() {
            out.push('|');
        }
        from = at;
    }
    out
}

fn normal(text: &str, line: LineBreak, lang: &str) -> String {
    split(text, line, WordBreak::Normal, WhiteSpace::Normal, lang)
}

fn collect(node: &BoxNode, out: &mut Vec<(String, f64, f64)>) {
    for c in node.texts.iter().flat_map(|t| &t.clusters) {
        if let Some(r) = c.rects.first() {
            out.push((c.text.clone(), r.x, r.y));
        }
    }
    for child in &node.children {
        collect(child, out);
    }
}

/// 逐行文字。每字 20px，行高 40px，`text` 里可带行内标签。
fn rows(lang: &str, css: &str, text: &str) -> Vec<String> {
    let html = format!(
        r#"<!doctype html><html lang="{lang}"><link rel="stylesheet" href="fonts.css">
        <style>body{{margin:0}} p{{margin:0;width:80px;font:20px/40px "FL Noto Sans KR";
            text-spacing-trim:space-all;hanging-punctuation:none;text-autospace:no-autospace;{css}}}
        :lang(ja) p{{font-family:"FL Noto Sans JP"}} :lang(zh) p{{font-family:"FL Noto Sans SC"}}
        </style><body><p>{text}</p>"#
    );
    let out = render_html(
        &html,
        &conformance_fonts_dir().unwrap(),
        &base_options("spec/cjk-breaks.html"),
    )
    .unwrap();
    let mut clusters = Vec::new();
    collect(&out.layout_dump.root.children[1], &mut clusters);
    clusters.sort_by(|a, b| {
        let line = |v: f64| (v / 40.).floor();
        line(a.2).total_cmp(&line(b.2)).then(a.1.total_cmp(&b.1))
    });
    let mut lines: Vec<(f64, String)> = Vec::new();
    for (text, _, y) in clusters {
        let line = (y / 40.).floor();
        match lines.last_mut() {
            Some((at, row)) if *at == line => row.push_str(&text),
            _ => lines.push((line, text)),
        }
    }
    lines.into_iter().map(|(_, row)| row).collect()
}

#[test]
fn connector_middle_dot_and_separator_never_start_a_chinese_or_korean_line() {
    for line in [Auto, Normal, Strict] {
        for lang in ["zh-Hans", "zh-Hant-TW", "zh-Hanb-TW"] {
            for (text, expected) in [
                ("卡尔·马克思", "卡|尔·|马|克|思"),
                ("三～四年", "三～|四|年"),
                ("北京—上海", "北|京—|上|海"),
                ("汉／字", "汉／|字"),
                // 破折号不是连接号，其前可断，内部不可断。
                ("上——下", "上|——|下"),
                ("a·b", "a·b"),
            ] {
                assert_eq!(normal(text, line, lang), expected, "{lang} {line:?}");
            }
        }
        for (text, expected) in [
            ("서울·부산", "서|울·|부|산"),
            ("삼～사", "삼～|사"),
            ("서울—부산", "서|울—|부|산"),
            // KLREQ 的行首禁则不含分隔号。
            ("서／부", "서|／|부"),
            ("a·b", "a·b"),
        ] {
            assert_eq!(normal(text, line, "ko"), expected, "{line:?}");
        }
        // JLREQ cl-03 未列 U+FF5E，日文不变。
        assert_eq!(normal("三～四", line, "ja"), "三|～|四");
    }
    let keep = |text, lang| split(text, Auto, WordBreak::KeepAll, WhiteSpace::Normal, lang);
    assert_eq!(keep("서울·부산", "ko"), "서울·|부산");
    assert_eq!(keep("卡尔·马克思", "zh-Hans"), "卡尔·|马克思");
    assert_eq!(
        split(
            "卡尔·a·b",
            Auto,
            WordBreak::BreakAll,
            WhiteSpace::Normal,
            "zh"
        ),
        "卡|尔·|a·|b"
    );
    assert_eq!(normal("卡尔·马", Loose, "zh-Hans"), "卡|尔|·|马");
}

#[test]
fn laid_out_lines_keep_the_middle_dot_with_the_preceding_name() {
    if conformance_fonts_dir().is_none() {
        return;
    }
    for wrap in ["auto", "stable", "balance"] {
        for mode in ["auto", "normal", "strict"] {
            for align in ["start", "justify"] {
                let css = format!("text-wrap-style:{wrap};line-break:{mode};text-align:{align}");
                for (lang, text, mark) in [
                    ("zh-Hans", "作者卡尔·马克思", '·'),
                    ("zh-Hans", "年份约三～四年前", '～'),
                    ("ko", "한국서울·부산", '·'),
                ] {
                    let lines = rows(lang, &css, text);
                    assert!(lines.len() > 1 && lines.concat() == text, "{css} {lines:?}");
                    assert!(
                        lines.iter().all(|row| !row.starts_with(mark)),
                        "{css} {lines:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn chinese_single_quotes_break_outside_like_double_quotes() {
    for lang in ["zh-Hans", "zh-Hant"] {
        for line in [Auto, Normal, Loose] {
            for (text, expected) in [
                ("汉“abc”汉", "汉|“abc”|汉"),
                ("汉‘abc’汉", "汉|‘abc’|汉"),
                ("汉‘字’汉", "汉|‘字’|汉"),
                // 撇号两侧不断，也不结束外层引号。
                ("说‘don’t go’了", "说|‘don’t |go’|了"),
                ("在’97年", "在’97|年"),
                // 引号内词首的撇号。结束引号不会紧跟空格或开始标点。
                ("说‘the ’90s’了", "说|‘the |’90s’|了"),
                ("说‘rock ’n’ roll’了", "说|‘rock |’n’ |roll’|了"),
                ("说‘’Tis so’了", "说|‘’Tis |so’|了"),
                ("说‘（’90年）’了", "说|‘（’90|年）’|了"),
                ("说“‘the ’90s’”了", "说|“‘the |’90s’”|了"),
                ("‘字’abc", "‘字’|abc"),
            ] {
                assert_eq!(normal(text, line, lang), expected, "{lang} {line:?}");
            }
        }
        assert_eq!(normal("汉‘abc’汉", Strict, lang), "汉‘abc’汉");
    }
    // 日文不用弯引号，保持 UAX #14 LB19a。
    assert_eq!(normal("漢‘abc’漢", Normal, "ja"), "漢‘abc’漢");
}

#[test]
fn anywhere_separates_ellipses_and_dashes() {
    for lang in ["zh-Hans", "ja", "ko"] {
        assert_eq!(normal("上……下", Anywhere, lang), "上|…|…|下");
        assert_eq!(normal("上——下", Anywhere, lang), "上|—|—|下");
        assert_eq!(normal("上……下", Auto, lang), "上……|下");
    }
    if conformance_fonts_dir().is_some() {
        let css = "line-break:anywhere;text-wrap-style:stable";
        assert_eq!(rows("zh-Hans", css, "他说道……好的"), ["他说道…", "…好的"]);
    }
}

#[test]
fn inline_line_break_and_language_control_their_own_text() {
    if conformance_fonts_dir().is_none() {
        return;
    }
    for wrap in ["stable", "auto"] {
        let case = |lang: &str, css: &str, text: &str| {
            rows(lang, &format!("text-wrap-style:{wrap};{css}"), text)
        };
        assert_eq!(
            case(
                "ja",
                "",
                "私は<span style='line-break:strict'>やあっと</span>着いた"
            ),
            ["私はや", "あっと着", "いた"],
            "{wrap}"
        );
        assert_eq!(
            case(
                "ja",
                "line-break:strict",
                "私は<span style='line-break:anywhere'>やあ、あ</span>着いた"
            ),
            ["私はやあ", "、あ着い", "た"],
            "{wrap}"
        );
        assert_eq!(
            case(
                "de",
                "line-break:loose;font-family:'FL Noto Sans JP'",
                "<span lang=ja>日本東京・大阪</span>"
            ),
            ["日本東京", "・大阪"],
            "{wrap}"
        );
        // 德语段落内的中文引文按中文规则在开引号前断行。
        let quote = "他对我说“hello”了";
        assert_eq!(
            case(
                "de",
                "width:100px;font-family:'FL Noto Sans SC'",
                &format!("<span lang=zh-Hans>{quote}</span>")
            ),
            case("zh-Hans", "width:100px", quote),
            "{wrap}"
        );
        // 反向：strict 只管自己的文字，外面的 っ 仍按段落的 auto。
        assert_eq!(
            case(
                "ja",
                "",
                "<b style='line-break:strict'>私は</b>やあっと着いた"
            ),
            case("ja", "", "私はやあっと着いた"),
            "{wrap}"
        );
    }
}

fn spaces(text: &str) -> String {
    split(text, Auto, WordBreak::Normal, WhiteSpace::BreakSpaces, "en")
}

#[test]
fn break_spaces_offers_a_break_after_each_preserved_space() {
    for (text, expected) in [
        ("a  b", "a | |b"),
        ("a \t b", "a |\t| |b"),
        ("a )", "a |)"),
        ("a\u{3000}\u{3000}b", "a\u{3000}|\u{3000}|b"),
        ("a\u{2003} b", "a\u{2003}| |b"),
        // CSS Text 3 §5：WJ、ZW、GL 的行为优先。
        ("a \u{2060}b", "a \u{2060}b"),
        ("a \u{200b}b", "a \u{200b}|b"),
        ("a\u{202f}b", "a\u{202f}b"),
        ("a\u{a0}b", "a\u{a0}b"),
    ] {
        assert_eq!(spaces(text), expected, "{text:?}");
    }
    let wrap = split("a  b", Auto, WordBreak::Normal, WhiteSpace::PreWrap, "en");
    assert_eq!(wrap, "a  |b");
}

/// CSS Text 3 §3：保留的空白序列末尾可断，制表符与空格相同，行首禁则不作用于它之后。
#[test]
fn marks_may_follow_a_preserved_tab_across_lines() {
    for mark in ["·", "～", "／", "—"] {
        for (space, glue) in [("\t", "|"), (" ", "|"), ("", "")] {
            let text = format!("汉{space}{mark}");
            let got = split(
                &text,
                Auto,
                WordBreak::Normal,
                WhiteSpace::PreWrap,
                "zh-Hans",
            );
            assert_eq!(got, format!("汉{space}{glue}{mark}"));
        }
    }
}

#[test]
fn break_spaces_wraps_the_spaces_that_do_not_fit() {
    // Ahem 每格 16px，每行 10 格。
    for wrap in ["auto", "stable", "pretty"] {
        for align in ["start", "justify"] {
            for (letters, count, kept) in [(7, 4, 3), (3, 10, 7)] {
                let text = format!("{}{}bbbb", "a".repeat(letters), " ".repeat(count));
                let own = format!("width:160px;text-align:{align};text-wrap-style:{wrap}");
                let plain = format!("{own};white-space:break-spaces");
                let inline = format!("<span style='white-space:break-spaces'>{text}</span>");
                for p in [
                    optimal_paragraph(&text, &plain),
                    optimal_paragraph(&inline, &own),
                ] {
                    let mut c = Vec::new();
                    collect(&p, &mut c);
                    let top = c[0].2;
                    let at = |i: usize| (c[i].1, c[i].2 - top);
                    assert_eq!(at(letters + kept - 1), (144., 0.), "{plain}");
                    assert_eq!(at(letters + kept), (0., 24.), "{plain}");
                    let second = (count - kept) as f64 * 16.;
                    assert_eq!(at(letters + count), (second, 24.), "{plain}");
                }
            }
        }
    }
    for axis in ["vertical-rl", "vertical-lr"] {
        let css = format!("height:160px;writing-mode:{axis};white-space:break-spaces");
        let mut c = Vec::new();
        collect(&optimal_paragraph("aaaaaaa    bbbb", &css), &mut c);
        assert_eq!((c[9].2, c[10].2, c[11].2), (144., 0., 16.), "{axis}");
        assert_ne!(c[10].1, c[9].1, "{axis}");
    }
    // 每 8 格一个制表位，`aa` 之后的制表符越过行宽。它后面仍可断，三段各占一行。
    for wrap in ["auto", "stable", "pretty"] {
        for width in [60, 80, 90, 100, 110, 120] {
            let css = format!("width:{width}px;text-wrap-style:{wrap};white-space:break-spaces");
            let mut c = Vec::new();
            collect(&optimal_paragraph("aa\taa\tbb", &css), &mut c);
            let top = c[0].2;
            let starts = [0, 3, 6].map(|i| (c[i].1, c[i].2 - top));
            assert_eq!(starts, [(0., 0.), (0., 24.), (0., 48.)], "{css}");
        }
    }
    // 最小内容宽度由最长的不可断段 `aa` 加其后一个空格决定。
    let p = optimal_paragraph("aa   b", "width:min-content;white-space:break-spaces");
    assert_eq!(p.rect.width, 48.);
}
