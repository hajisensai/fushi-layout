//! 全段断行的回归用例。Ahem 每字恰为 1em，期望值由手算得出。
use super::{base_options, conformance_fonts_dir, render_html, BoxNode, Path};
use fl_engine::paged::PageOptions;

/// 注音柱需要在字间断开，西文基文用 break-all 提供断点。
fn ahem(css: &str, content: &str) -> String {
    format!(
        r#"<!doctype html><style>
        @font-face{{font-family:Probe;src:url("tests/corpus/assets/ahem.woff")}}
        body,p{{margin:0}} p{{font:16px/40px Probe;orphans:1;widows:1;{css}}}
        ruby{{word-break:break-all}} rt{{font-size:8px;word-break:break-all}}
        </style><body><p>{content}</p>"#
    )
}

fn paragraph(css: &str, content: &str) -> BoxNode {
    render_html(
        &ahem(css, content),
        Path::new(env!("CARGO_MANIFEST_DIR")),
        &base_options("spec/line-solver.html"),
    )
    .unwrap()
    .layout_dump
    .root
    .children[1]
        .children
        .remove(0)
}

fn axis(vertical: bool, size: u32) -> String {
    if vertical {
        format!("writing-mode:vertical-rl;height:{size}px")
    } else {
        format!("width:{size}px")
    }
}

/// 正文字符的块向行号、行内坐标与内容，跳过注音。
fn glyphs(node: &BoxNode, vertical: bool, annotation: bool) -> Vec<(i64, i64, String)> {
    fn walk(node: &BoxNode, annotation: bool, inside: bool, out: &mut Vec<fl_tree::Cluster>) {
        let inside = inside || node.tag == "rt" || node.tag == "rtc";
        if inside == annotation {
            for text in &node.texts {
                out.extend(text.clusters.iter().cloned());
            }
        }
        for child in &node.children {
            walk(child, annotation, inside, out);
        }
    }
    let mut out = Vec::new();
    walk(node, annotation, false, &mut out);
    let mut rows: Vec<_> = out
        .into_iter()
        .filter_map(|c| {
            let r = c.rects.last()?;
            let (inline, block) = if vertical {
                (
                    r.y - node.rect.y,
                    node.rect.x + node.rect.width - r.x - r.width / 2.,
                )
            } else {
                (r.x - node.rect.x, r.y + r.height / 2. - node.rect.y)
            };
            let text = c.text.trim().replace(['\u{ad}', '\u{200b}'], "");
            (!text.is_empty()).then(|| ((block / 40.).floor() as i64, inline.round() as i64, text))
        })
        .collect();
    rows.sort();
    rows
}

fn rows(node: &BoxNode, vertical: bool) -> Vec<String> {
    let mut out: Vec<(i64, String)> = Vec::new();
    for (row, _, text) in glyphs(node, vertical, false) {
        match out.last_mut().filter(|last| last.0 == row) {
            Some(last) => last.1.push_str(&text),
            None => out.push((row, text)),
        }
    }
    out.into_iter().map(|row| row.1).collect()
}

#[test]
fn a_split_ruby_column_keeps_anchors_past_the_dropped_trailing_space() {
    // CSS Text 3 §4.1.2：段尾可折叠空格被移除，其后的空行内元素、脱流盒与
    // 折叠空格只能锚在末个可见项上。12em 分三行，每行 4em。
    let ruby = "<ruby>aaaaaa<rt>xxxxxxxxxxxx</rt></ruby>bbbbbb";
    for tail in [
        "",
        "  ",
        " <b></b>",
        " <span> </span>",
        " <i style='position:absolute'>x</i> ",
        "\n<!-- c -->\n",
        " <a id=x></a>\n",
    ] {
        for wrap in ["auto", "pretty", "balance", "stable"] {
            for vertical in [false, true] {
                for nested in [false, true] {
                    let css = format!(
                        "{};word-break:break-all;text-wrap-style:{wrap}",
                        axis(vertical, 64)
                    );
                    let text = if nested {
                        format!("\n<span>{ruby}{tail}</span>\n")
                    } else {
                        format!("{ruby}{tail}")
                    };
                    let p = paragraph(&css, &text);
                    let mut lines = rows(&p, vertical);
                    if tail.contains("<i") {
                        // 脱流盒的内容紧随末行，不参与断行。
                        lines = lines.iter().map(|l| l.replace('x', "")).collect();
                        lines.retain(|l| !l.is_empty());
                    }
                    assert_eq!(lines, ["aaaa", "aabb", "bbbb"], "{css} {text:?}");
                }
            }
        }
    }
    // 空行内元素的矩形落在末行末字之后。
    let p = paragraph(
        "width:80px;word-break:break-all",
        &format!("{ruby}c <b></b>"),
    );
    assert_eq!(rows(&p, false).last().unwrap(), "bbc");
    let b = p.children.iter().find(|n| n.tag == "b").unwrap().rect;
    assert_eq!((b.x, (b.y / 40.).floor(), b.width), (48., 2., 0.));
}

#[test]
fn split_ruby_columns_continue_across_columns_and_pages() {
    // 每行 4em，每栏或每页两行。第 i 个基文字在第 i/8 栏、第 i/4%2 行，
    // 注音 12px 前后各半，始终与对应基文同栏同行。段尾附带被丢弃的空格与空元素。
    let text =
        "<ruby>aaaaaaaaaaaaaaaaaa<rt>xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx</rt></ruby>bb <b></b>\n";
    for vertical in [false, true] {
        for wrap in ["auto", "balance", "stable"] {
            let place = |i: usize, em: f64, per: usize| {
                let (line, at) = (i / per, (i % per) as f64 * em);
                let (column, row) = ((line / 2) as f64, (line % 2) as f64 * 40.);
                (column, row, at)
            };
            let check = |body: &BoxNode, column_step: (f64, f64), extent: f64, label: &str| {
                let p = &body.children[0];
                let p = p.children.first().filter(|n| n.tag == "p").unwrap_or(p);
                let ruby = &p.children[0];
                let base = ruby.texts[0].clusters.iter().map(|c| (c, 16., 4));
                let tail = p.texts.iter().flat_map(|t| &t.clusters);
                let tail = tail.filter(|c| c.text == "b");
                let base = base.chain(tail.map(|c| (c, 16., 4))).enumerate();
                let reading = ruby.children[0].texts[0].clusters.iter();
                let reading = reading.map(|c| (c, 8., 8)).enumerate();
                let mut count = 0;
                for (i, (c, em, per)) in base.chain(reading) {
                    assert_eq!(c.rects.len(), 1, "{label} {i}");
                    let r = c.rects[0];
                    let (column, row, at) = place(i, em, per);
                    let (dx, dy) = (column * column_step.0, column * column_step.1);
                    if vertical {
                        assert_eq!(r.y - dy, at, "{label} {i}");
                        let from_right = extent - (r.x - dx) - r.width / 2.;
                        assert!((row..row + 40.).contains(&from_right), "{label} {i} {r:?}");
                    } else {
                        assert_eq!(r.x - dx, at, "{label} {i}");
                        let mid = r.y - dy + r.height / 2.;
                        assert!((row - 1. ..row + 40.).contains(&mid), "{label} {i} {r:?}");
                    }
                    count += 1;
                }
                assert_eq!(count, 20 + 36, "{label}");
            };
            let root = Path::new(env!("CARGO_MANIFEST_DIR"));
            let options = base_options("spec/line-solver-fragments.html");
            let label = format!("{vertical} {wrap}");

            let (mode, size, step) = if vertical {
                (
                    "writing-mode:vertical-rl;",
                    "width:80px;height:192px",
                    (0., 64.),
                )
            } else {
                ("", "width:192px;height:80px", (64., 0.))
            };
            let html = ahem(
                &format!("word-break:break-all;text-wrap-style:{wrap}"),
                text,
            )
            .replace(
                "<p>",
                &format!("<div style='{mode}{size};columns:3;column-gap:0;column-fill:auto'><p>"),
            );
            let out = render_html(&html, root, &options).unwrap();
            check(
                &out.layout_dump.root.children[1],
                step,
                80.,
                &format!("分栏 {label}"),
            );

            let (page, mode) = if vertical {
                ("80px 64px", "html{writing-mode:vertical-rl}")
            } else {
                ("64px 80px", "")
            };
            let html = ahem(
                &format!("word-break:break-all;text-wrap-style:{wrap}"),
                text,
            )
            .replace(
                "<style>",
                &format!("<style>@page{{size:{page};margin:0}}{mode}"),
            );
            let out =
                fl_engine::render_html_paged(&html, root, &options, &PageOptions::new()).unwrap();
            assert_eq!(out.pages.len(), 3, "分页 {label}");
            let (a, b) = (out.pages[0].page_box, out.pages[1].page_box);
            let step = (b.x - a.x, b.y - a.y);
            check(
                &out.output.layout_dump.root.children[1],
                step,
                a.x + a.width,
                &format!("分页 {label}"),
            );
        }
    }
}

#[test]
fn overflow_wrap_applies_at_both_sides_of_a_ruby_column() {
    // CSS Text 3 §5.5：行内没有其他可接受断点时可在任意处断开。注音柱作为
    // 一个单元，两侧同样可断。容器 5em。
    for vertical in [false, true] {
        let axis = axis(vertical, 80);
        let ruby = |s: &str| format!("<ruby style='word-break:normal'>{s}<rt>x</rt></ruby>");
        for (text, wrap, expected) in [
            // 都断两次。末行不计时 4|5|3 的余白为 1，balance 计入末行，4|4|4 为 3。
            (
                format!("aaaa{}cccc", ruby("bbbb")),
                "auto",
                vec!["aaaa", "bbbbc", "ccc"],
            ),
            (
                format!("aaaa{}cccc", ruby("bbbb")),
                "stable",
                vec!["aaaa", "bbbbc", "ccc"],
            ),
            (
                format!("aaaa{}cccc", ruby("bbbb")),
                "balance",
                vec!["aaaa", "bbbb", "cccc"],
            ),
            (
                format!("aaaaa{}", ruby("bbbb")),
                "auto",
                vec!["aaaaa", "bbbb"],
            ),
            (
                format!("{}cccc", ruby("bbbbb")),
                "auto",
                vec!["bbbbb", "cccc"],
            ),
            // 已有空格断点时不得应急断开。
            (format!("aa {}c", ruby("bbbb")), "auto", vec!["aa", "bbbbc"]),
        ] {
            let css = format!("{axis};overflow-wrap:anywhere;text-wrap-style:{wrap}");
            assert_eq!(
                rows(&paragraph(&css, &text), vertical),
                expected,
                "{css} {text}"
            );
        }
        // 未声明 overflow-wrap 时柱侧没有断点。
        let text = format!("aaaa{}", ruby("bbbb"));
        assert_eq!(rows(&paragraph(&axis, &text), vertical), ["aaaabbbb"]);
        // 柱内断点不算应急断开：4+8+2 em 依次占满各行。
        let text = "aaaa<ruby>bbbbbbbb<rt>xxxxxxxxxxxxxxxx</rt></ruby>cc";
        for wrap in ["auto", "stable"] {
            let css = format!("{axis};overflow-wrap:anywhere;text-wrap-style:{wrap}");
            let p = paragraph(&css, text);
            assert_eq!(rows(&p, vertical), ["aaaab", "bbbbb", "bbcc"], "{css}");
        }
    }
    let Some(fonts) = conformance_fonts_dir() else {
        return;
    };
    // 5em 的 あ漢字漢字 放得进 90px，6em 放不下。
    for wrap in ["auto", "stable"] {
        let html = format!(
            r#"<!doctype html><html lang="ja"><link rel="stylesheet" href="fonts.css">
            <style>body,p{{margin:0}}p{{font:16px/40px var(--fl-font-japanese);width:90px;
            word-break:keep-all;overflow-wrap:anywhere;text-wrap-style:{wrap}}}</style>
            <body><p>あ<ruby>漢字漢字<rt>かんじ</rt></ruby>の本です。</p>"#
        );
        let out = render_html(&html, &fonts, &base_options("spec/ruby-sides.html")).unwrap();
        let p = &out.layout_dump.root.children[1].children[0];
        assert_eq!(rows(p, false), ["あ漢字漢字", "の本です。"], "{wrap}");
    }
}

#[test]
fn long_bases_break_when_the_annotation_has_nothing_left_to_split() {
    // CSS Ruby 1 §3.2 断行：基文有断点且各注音在此有断点或已到末尾即可折行。
    // 空注音不约束基文，单个断行单位整体留在首片。
    let b = |n: usize| "b".repeat(n);
    for vertical in [false, true] {
        for wrap in ["auto", "pretty", "stable"] {
            let css = format!(
                "{};word-break:break-all;text-wrap-style:{wrap}",
                axis(vertical, 160)
            );
            let split = |text: &str| {
                let p = paragraph(&css, text);
                (rows(&p, vertical), glyphs(&p, vertical, true))
            };
            let b17 = b(17);
            for text in [
                format!("<ruby>{b17}<rt></rt></ruby>"),
                format!("<ruby>{b17}<rt> </rt></ruby>"),
                format!("<ruby>{b17}</ruby>"),
            ] {
                assert_eq!(split(&text), (vec![b(10), b(7)], vec![]), "{css} {text}");
            }
            for text in [
                format!("<ruby>a<rt>x</rt>{b17}<rt></rt>c<rt>y</rt></ruby>"),
                format!("<ruby>a<rt>x</rt>{b17}</ruby>c"),
            ] {
                let (lines, readings) = split(&text);
                assert_eq!(lines, [format!("a{}", b(9)), format!("{}c", b(8))], "{css}");
                // 注音留在首字上方。
                assert_eq!((readings[0].0, readings[0].2.as_str()), (0, "x"), "{css}");
                assert!((0..=8).contains(&readings[0].1), "{css}");
            }
            let (lines, readings) = split(&format!("<ruby>{b17}<rt>x</rt></ruby>"));
            assert_eq!(lines, [b(10), b(7)], "{css}");
            assert_eq!((readings.len(), readings[0].0), (1, 0), "{css}");
            // 三行以上：注音每片至少前进一个单位，用完之后各片没有注音。
            let (lines, readings) = split(&format!("<ruby>{}<rt>xy</rt></ruby>", b(40)));
            assert_eq!(lines, vec![b(10); 4], "{css}");
            let at: Vec<_> = readings.iter().map(|r| (r.0, r.2.as_str())).collect();
            assert_eq!(at, [(0, "x"), (1, "y")], "{css}");
            // 整柱放得进一行的短群组仍整体换行。
            let (lines, _) = split(&format!("{}<ruby>cccc<rt>x</rt></ruby>", "a".repeat(8)));
            assert_eq!(lines, ["a".repeat(8), "cccc".into()], "{css}");
        }
        // 前文占去半行，末行计入 balance：a5+b5 | b10 的余白为零。
        let css = format!(
            "{};word-break:break-all;text-wrap-style:balance",
            axis(vertical, 160)
        );
        let p = paragraph(&css, &format!("aaaaa<ruby>{}<rt>x</rt></ruby>", b(15)));
        assert_eq!(rows(&p, vertical), [format!("aaaaa{}", b(5)), b(10)]);
    }
}

#[test]
fn exhausted_annotations_resume_on_later_pages() {
    // 页宽从 4em 变为 6em，每页一行。续排点之前的注音已经用完，不得重排到后页。
    for (rt, readings) in [("", 0), ("x", 1), ("xy", 2)] {
        let html = ahem(
            "",
            &format!("<ruby>{}<rt>{rt}</rt></ruby>c", "b".repeat(15)),
        )
        .replace(
            "<style>",
            "<style>@page{size:64px 45px;margin:0}@page:left{size:96px 45px}",
        );
        let out = fl_engine::render_html_paged(
            &html,
            Path::new(env!("CARGO_MANIFEST_DIR")),
            &base_options("spec/line-solver-pages.html"),
            &PageOptions::new(),
        )
        .unwrap();
        let ruby = &out.output.layout_dump.root.children[1].children[0].children[0];
        let page_of = |c: &fl_tree::Cluster| {
            assert_eq!(c.rects.len(), 1, "{rt} {c:?}");
            let r = c.rects[0];
            out.pages
                .iter()
                .position(|p| {
                    let b = p.page_box;
                    (b.x..b.x + b.width).contains(&(r.x + r.width / 2.))
                        && (b.y..b.y + b.height).contains(&(r.y + r.height / 2.))
                })
                .expect("字形必须落在页面内")
        };
        // 4 | 6 | 4 | 1+c。
        let base: Vec<_> = ruby.texts[0].clusters.iter().map(page_of).collect();
        assert_eq!(base, [0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 3], "{rt}");
        let marks: Vec<_> = ruby.children[0]
            .texts
            .iter()
            .flat_map(|t| &t.clusters)
            .map(page_of)
            .collect();
        assert_eq!(marks, (0..readings).collect::<Vec<_>>(), "{rt}");
    }
}

#[test]
fn evading_limit_last_never_beats_a_line_that_fits() {
    // CSS Text 4 hyphenate-limit-last 禁止末行前一行带连字符。跨过软连字符会超宽时，
    // 在连字符后的余文里应急断开仍满足 CSS Text 3 §5.5，且没有溢出。
    let nowrap = |s: &str| format!("<span style='white-space:nowrap'>{s}</span>");
    let normal = |s: &str| format!("<span style='overflow-wrap:normal'>{s}</span>");
    for vertical in [false, true] {
        for (size, wrap, text, expected) in [
            (
                160,
                "auto",
                format!("{}&shy;{}bbbb", nowrap("aaaaaa"), nowrap("cccccc")),
                vec!["aaaaaa", "ccccccbbb", "b"],
            ),
            (
                160,
                "auto",
                format!("{}&shy;{}bbb", normal("aaaaaa"), normal("cccccc")),
                vec!["aaaaaa", "ccccccbb", "b"],
            ),
            // 计入末行：7|3 的余白平方和为 58，8|2 为 68。
            (
                160,
                "balance",
                format!("{}&shy;{}bbbb", nowrap("aaaaaa"), nowrap("cccccc")),
                vec!["aaaaaa", "ccccccb", "bbb"],
            ),
            // 只应急断开一次，不切开放得下的 aa。
            (
                96,
                "auto",
                format!("aa&shy;{}cc", nowrap("bbbb")),
                vec!["aa", "bbbbc", "c"],
            ),
        ] {
            let css = format!(
                "{};overflow-wrap:anywhere;hyphenate-limit-last:always;text-wrap-style:{wrap}",
                axis(vertical, size)
            );
            let p = paragraph(&css, &text);
            assert_eq!(rows(&p, vertical), expected, "{css} {text}");
            let edge = glyphs(&p, vertical, false).iter().map(|g| g.1 + 16).max();
            assert!(edge.unwrap() <= i64::from(size), "{css} {text}");
        }
    }
}

#[test]
fn invisible_breaks_at_line_edges_do_not_change_hanging_or_trimming() {
    // CSS Text 3 §5.1、JLREQ §3.8.2：断行标记没有字形，行首行尾的标点仍位于行缘。
    let Some(fonts) = conformance_fonts_dir() else {
        return;
    };
    let layout = |css: &str, text: &str| {
        let html = format!(
            r#"<!doctype html><html lang="ja"><link rel="stylesheet" href="fonts.css">
            <style>body{{margin:40px}}p{{margin:0;font:20px/40px var(--fl-font-japanese);{css}}}</style>
            <body><p>{text}</p>"#
        );
        let out = render_html(&html, &fonts, &base_options("spec/edge-marks.html")).unwrap();
        out.layout_dump.root.children[1].children[0].clone()
    };
    let marks = ["<wbr>", "\u{200b}", "<span><wbr></span>", "<wbr><wbr>"];
    for vertical in [false, true] {
        let axis = |size| axis(vertical, size);
        for extra in [
            "",
            "text-align:justify",
            "text-wrap-style:stable",
            "text-wrap-style:balance",
            "hanging-punctuation:force-end",
        ] {
            // 65px 容三字，读点悬挂在行尾外侧。
            for size in [65, 70] {
                let css = format!("{};{extra}", axis(size));
                let plain = glyphs(&layout(&css, "技術を、学ぶ。"), vertical, false);
                assert_eq!(plain[3].2, "、");
                assert_eq!((plain[3].0, plain[4].0), (0, 1), "{css}");
                for mark in marks {
                    let marked = layout(&css, &format!("技術を、{mark}学ぶ。"));
                    assert_eq!(glyphs(&marked, vertical, false), plain, "{css} {mark:?}");
                }
            }
        }
        // 行末闭括号减半后恰好放进 70px：20×3+10。
        for wrap in ["auto", "stable"] {
            let css = format!(
                "{};hanging-punctuation:none;text-spacing-trim:normal;text-wrap-style:{wrap}",
                axis(70)
            );
            let plain = glyphs(&layout(&css, "東西北」南山"), vertical, false);
            assert_eq!((plain[3].0, plain[4].0), (0, 1), "{css}");
            for mark in marks {
                let marked = layout(&css, &format!("東西北」{mark}南山"));
                assert_eq!(glyphs(&marked, vertical, false), plain, "{css} {mark:?}");
            }
        }
        // 段首开括号收窄为半字，或整字悬挂到 30px 内边距里。
        for (css, step) in [
            ("text-spacing-trim:trim-start", 10),
            ("hanging-punctuation:first;padding:30px", 30),
        ] {
            let css = format!("{};{css}", axis(300));
            let plain = glyphs(&layout(&css, "「東」、「物」"), vertical, false);
            assert_eq!(plain[1].1, step, "{css}");
            for mark in marks {
                let marked = layout(&css, &format!("{mark}「東」<wbr>、<b><wbr>「物」</b>"));
                assert_eq!(glyphs(&marked, vertical, false), plain, "{css} {mark:?}");
            }
        }
    }
}

#[test]
fn repeated_solving_rounds_do_not_reuse_stale_ruby_slices() {
    // 不可断的后文超宽，求解器须重搜。注音柱缓存的片段在各轮之间必须仍然有效。
    // 每行 3em，前 25 字至少占 9 行，连字符另需余地，后文独占末行。
    for rt in ["", "<rt></rt>", "<rt>xxxxxxxxxxxxxx</rt>"] {
        for vertical in [false, true] {
            for wrap in ["auto", "pretty", "balance"] {
                let css = format!(
                    "{};text-align:justify;text-wrap-style:{wrap}",
                    axis(vertical, 48)
                );
                let text = format!(
                    "aa<ruby>{}{rt}<rtc>yyyyyyyyyyyyyy</rtc></ruby>&shy;cccccccccccc",
                    "b".repeat(23)
                );
                let p = paragraph(&css, &text);
                let lines = rows(&p, vertical);
                assert_eq!(lines.last().unwrap(), &"c".repeat(12), "{css} {rt}");
                let body = &lines[..lines.len() - 1];
                assert_eq!(body.concat(), format!("aa{}", "b".repeat(23)), "{css} {rt}");
                assert!(body.iter().all(|l| l.len() <= 3), "{css} {rt} {lines:?}");
                assert_eq!(body.len(), 9, "{css} {rt} {lines:?}");
            }
        }
    }
}
