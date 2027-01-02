//! UAX #9 §3.4（L1、L2）按段落求解层级，CSS Text 3 §5.4 连字符、§6.4 对齐余量、§8.2 行尾空白。
//! Ahem 每个可见字符占一个字号宽，下列位置都由手算得出。
use super::{
    base_options, conformance_fonts_dir, glyph_metrics, render_html, render_parsed_dom, Axes,
    BoxNode, Cluster, DisplayItem, DisplayList, DomTree, GlyphMetricsBackend, Path,
};
use fl_engine::paged::PageOptions;
use fl_engine::render_html_paged;

/// `tests/corpus/assets/ahem.woff` 里 U+002D 的字形号。
const AHEM_HYPHEN: u16 = 15;

struct Rendered {
    paragraph: BoxNode,
    list: DisplayList,
}

fn find_paragraph(node: &BoxNode) -> Option<&BoxNode> {
    if node.tag == "p" {
        return Some(node);
    }
    node.children.iter().find_map(find_paragraph)
}

fn ahem_html(body: &str, css: &str) -> String {
    format!(
        r#"<!doctype html><style>
        @font-face {{font-family: Probe; src:url("tests/corpus/assets/ahem.woff")}}
        body,p {{margin:0}}
        p {{font:16px/24px Probe;hyphenate-character:"-";text-wrap:stable;{css}}}
        </style><body>{body}</body>"#
    )
}

fn ahem(body: &str, css: &str) -> Rendered {
    let out = glyph_metrics::with_backend(GlyphMetricsBackend::Exact, || {
        render_html(
            &ahem_html(body, css),
            Path::new(env!("CARGO_MANIFEST_DIR")),
            &base_options("spec/paragraph-bidi.html"),
        )
    })
    .unwrap();
    Rendered {
        paragraph: find_paragraph(&out.layout_dump.root).unwrap().clone(),
        list: out.display_list,
    }
}

/// 用锁定的 Noto 字体排一个段落。字体未下载时返回 `None`。
fn noto(p: &str) -> Option<Rendered> {
    let fonts = conformance_fonts_dir()?;
    let html = format!(
        r#"<!doctype html><link rel="stylesheet" href="fonts.css">
        <style>body,p {{margin:0}}</style><body>{p}</body>"#
    );
    let mut options = base_options("spec/paragraph-bidi-noto.html");
    options.resource_root = Some(fonts.clone());
    let (out, _) = glyph_metrics::with_backend(GlyphMetricsBackend::Exact, || {
        render_parsed_dom(
            DomTree::parse_document(&html),
            &fonts,
            &options,
            &Axes::default(),
        )
    })
    .unwrap();
    Some(Rendered {
        paragraph: find_paragraph(&out.layout_dump.root).unwrap().clone(),
        list: out.display_list,
    })
}

fn clusters<'a>(node: &'a BoxNode, out: &mut Vec<&'a Cluster>) {
    out.extend(node.texts.iter().flat_map(|text| &text.clusters));
    for child in &node.children {
        clusters(child, out);
    }
}

impl Rendered {
    /// 首个文字为 `text` 的字素的 `(x, y, 宽, 高)`。
    fn at(&self, text: &str) -> (f64, f64, f64, f64) {
        self.all(text)[0]
    }

    fn all(&self, text: &str) -> Vec<(f64, f64, f64, f64)> {
        let mut all = Vec::new();
        clusters(&self.paragraph, &mut all);
        let found: Vec<_> = all
            .into_iter()
            .filter(|c| c.text == text)
            .flat_map(|c| &c.rects)
            .map(|r| (r.x, r.y, r.width, r.height))
            .collect();
        assert!(!found.is_empty(), "找不到 {text:?}");
        found
    }

    fn x(&self, text: &str) -> f64 {
        self.at(text).0
    }

    fn xs(&self, texts: &[&str]) -> Vec<f64> {
        texts.iter().map(|text| self.x(text)).collect()
    }

    /// 字形的 `(字形号, x, y, 前进)`，按绘制顺序。
    fn glyphs(&self) -> Vec<(u16, f64, f64, f64)> {
        self.list
            .items
            .iter()
            .filter_map(|item| match item {
                DisplayItem::GlyphRun { glyphs, .. } => Some(glyphs),
                _ => None,
            })
            .flatten()
            .map(|g| (g.glyph_id, g.x, g.y, g.x_advance))
            .collect()
    }

    fn hyphens(&self) -> Vec<(f64, f64)> {
        self.glyphs()
            .iter()
            .filter(|g| g.0 == AHEM_HYPHEN)
            .map(|g| (g.1, g.2))
            .collect()
    }

    /// 与 `text` 同行的全部字素的左右边。
    fn line_extent(&self, text: &str) -> (f64, f64) {
        let y = self.at(text).1;
        let mut all = Vec::new();
        clusters(&self.paragraph, &mut all);
        all.iter()
            .flat_map(|c| &c.rects)
            .filter(|r| (r.y - y).abs() < 0.5 && r.width > 0.)
            .fold((f64::MAX, f64::MIN), |(start, end), r| {
                (start.min(r.x), end.max(r.x + r.width))
            })
    }
}

fn near(actual: f64, expected: f64) -> bool {
    (actual - expected).abs() <= 0.05
}

#[test]
fn wrapped_lines_keep_the_levels_of_the_whole_paragraph() {
    // !? 两侧都是 R，N1 得 RTL。逐行求解时下一行的 R 不可见，会落到段落的 LTR。
    let p = ahem("<p>\u{200f}!? \u{200f}x</p>", "width:48px");
    assert_eq!(p.xs(&["?", "!", "x"]), [0., 16., 0.]);
    // L1 把行尾空白重置为段落层级，但空白已折叠且不计宽。
    assert!(p.at("x").1 > p.at("!").1);

    // 隔离段内的中性字符夹在两组 L 之间，换行后仍是 L。
    let p = ahem("<p><bdi dir=rtl>ab !! cd</bdi></p>", "width:80px");
    assert_eq!(p.xs(&["a", "b"]), [0., 16.]);
    assert_eq!(
        p.all("!").iter().map(|r| r.0).collect::<Vec<_>>(),
        [48., 64.]
    );
    assert_eq!(p.xs(&["c", "d"]), [0., 16.]);

    // CSS Ruby 1 §3.5：注音列在段落里等同一个对象替换符，横竖排都要带段落层级。
    let ruby = "<p>\u{200f}<ruby>a<rt>r</rt></ruby>!? \u{200f}x</p>";
    let p = ahem(ruby, "width:64px");
    assert_eq!(p.xs(&["?", "!", "a"]), [0., 16., 32.]);
    let p = ahem(ruby, "writing-mode:vertical-rl;height:64px");
    assert_eq!(["?", "!", "a"].map(|t| p.at(t).1), [0., 16., 32.]);

    // 覆盖跨行，每行各自反转。
    let p = ahem("<p><bdo dir=rtl>abc def</bdo></p>", "width:64px");
    assert_eq!(p.xs(&["c", "b", "a"]), [0., 16., 32.]);
    assert_eq!(p.xs(&["f", "e", "d"]), [0., 16., 32.]);
    assert!(p.at("d").1 > p.at("a").1);
}

#[test]
fn forced_breaks_end_the_bidi_paragraph_but_first_line_styles_do_not() {
    // CSS Writing Modes 4 §2.4：强制换行分隔双向段落。!? 之后没有 R，取段落的 LTR。
    for br in ["<br>", "<span style='white-space:pre'>\n</span>"] {
        let p = ahem(&format!("<p>\u{200f}!?{br}\u{200f}x</p>"), "width:200px");
        assert_eq!(p.xs(&["!", "?", "x"]), [0., 16., 0.], "{br:?}");
        // 前一段的 R 也不影响下一段。
        let p = ahem(&format!("<p>\u{200f}?{br}!x</p>"), "width:200px");
        assert_eq!(p.xs(&["!", "x"]), [0., 16.], "{br:?}");
    }
    let p = ahem(
        "<style>p::first-line{font-size:24px}</style><p>\u{200f}!? \u{200f}x</p>",
        "width:80px",
    );
    assert_eq!(p.xs(&["?", "!", "x"]), [0., 24., 0.]);
}

#[test]
fn resumed_pages_keep_the_levels_of_the_paragraph() {
    // 三行各占一页。中间一行的 !? 夹在上一页与下一页的 R 之间。
    let pages = |rule: &str| {
        let html = ahem_html(
            &format!("<style>@page{{size:200px 24px;margin:0}} {rule}</style><p>x\u{200f} !? \u{200f}x</p>"),
            "orphans:1;widows:1;padding-right:0",
        )
        .replace("<body>", "<body style='width:48px'>");
        let mut options = base_options("spec/paragraph-bidi-paged.html");
        options.viewport_width = 200.;
        options.viewport_height = 24.;
        glyph_metrics::with_backend(GlyphMetricsBackend::Exact, || {
            render_html_paged(
                &html,
                Path::new(env!("CARGO_MANIFEST_DIR")),
                &options,
                &PageOptions::default(),
            )
        })
        .unwrap()
    };
    // 第二种情形的后续页宽不同，从断点重新排版。
    for rule in ["", "@page:first{margin-right:100px}"] {
        let out = pages(rule);
        assert_eq!(out.pages.len(), 3, "{rule}");
        let p = Rendered {
            paragraph: find_paragraph(&out.output.layout_dump.root)
                .unwrap()
                .clone(),
            list: out.output.display_list,
        };
        let x_of = |id: u16| p.glyphs().iter().find(|g| g.0 == id).unwrap().1;
        // ! 与 ? 的字形号分别为 4、33。
        assert_eq!(x_of(4) - x_of(33), 16., "{rule}");
    }
}

#[test]
fn hebrew_neutrals_and_numbers_follow_the_paragraph_across_lines() {
    let Some(_) = conformance_fonts_dir() else {
        return;
    };
    let css = "font:20px/2 'FL Noto Serif','FL Noto Sans Hebrew','FL Noto Color Emoji';\
               text-wrap:stable";
    let line = |dir: &str, width: u32, text: &str| {
        noto(&format!(
            "<p dir={dir} style=\"{css};width:{width}px\">{text}</p>"
        ))
        .unwrap()
    };
    // W7：数字前最近的强字符是 L，数字按 L 处理，整行为 "12 34"。
    let p = line("rtl", 90, "גג abcdef 12 34");
    let digits = p.xs(&["1", "2", "3", "4"]);
    assert!(digits.windows(2).all(|w| w[0] < w[1]), "{digits:?}");
    let (x, _, width, _) = p.at("4");
    assert!(near(x + width, 90.), "{x} {width}");
    // N1：😀 与 !!! 两侧都是 R，排在所在行的左端。
    let p = line("ltr", 70, "אבגד😀 הוז");
    assert!(near(p.x("😀"), 0.), "{}", p.x("😀"));
    assert!(p.at("ה").1 > p.at("א").1);
    let p = line("ltr", 60, "אבגד!!! הוז");
    assert!(p.all("!").iter().any(|r| near(r.0, 0.)));
    assert!(p.all("!").iter().all(|r| r.0 < p.x("ד")));
    // N1：! 两侧都是 L，紧随 d 之后。
    let p = line("rtl", 60, "abcd! efgh");
    let (x, _, width, _) = p.at("d");
    assert!(near(p.x("!"), x + width));
}

#[test]
fn hyphens_take_the_level_of_the_word_they_break() {
    // CSS Text 3 §5.4：连字符位于断开的词尾。RTL 词的尾端在左。
    for (body, css, hyphen, letters) in [
        ("<p dir=rtl><bdo dir=rtl>abc&shy;def</bdo></p>", "width:64px", 0., [48., 32., 16.]),
        (
            "<p dir=rtl><ruby><bdo dir=rtl>ab</bdo><rt>r</rt></ruby><bdo dir=rtl>c&shy;def</bdo></p>",
            "width:64px",
            0.,
            [48., 32., 16.],
        ),
    ] {
        let p = ahem(body, css);
        assert_eq!(p.xs(&["a", "b", "c"]), letters, "{body}");
        let marks = p.hyphens();
        assert_eq!(marks.len(), 1, "{body}");
        assert_eq!(marks[0].0, hyphen, "{body}");
    }
    // LTR 段落以 RTL 词断行时，连字符仍属于该词，在词的左侧而非行的右端。
    for (body, a) in [
        ("<p>x <bdo dir=rtl>ab&shy;defgh</bdo></p>", 64.),
        (
            "<p>x <ruby>y<rt>r</rt></ruby><bdo dir=rtl>a&shy;defgh</bdo></p>",
            64.,
        ),
    ] {
        let p = ahem(body, "width:80px");
        assert_eq!(p.x("a"), a, "{body}");
        let hyphen = if body.contains("ruby") { 48. } else { 32. };
        let marks = p.hyphens();
        assert_eq!(
            marks.iter().map(|m| m.0).collect::<Vec<_>>(),
            [hyphen],
            "{body}"
        );
    }
    // 竖排的行内轴是 y。
    let p = ahem(
        "<p>x <bdo dir=rtl>ab&shy;defgh</bdo></p>",
        "writing-mode:vertical-rl;height:80px",
    );
    assert_eq!((p.at("a").1, p.at("b").1), (64., 48.));
    assert_eq!(p.hyphens().iter().map(|m| m.1).collect::<Vec<_>>(), [32.]);
}

#[test]
fn inter_character_lines_ending_in_arabic_and_a_hyphen_reach_the_edge() {
    let Some(_) = conformance_fonts_dir() else {
        return;
    };
    // 逐字对齐不能在阿拉伯字母与连字符之间扩展。只有连写词的行没有机会，
    // CSS Text 3 §6.4.3 规定按 text-align-last 的起始对齐处理。
    let css = "font:20px/2 'FL Noto Naskh Arabic','FL Noto Serif';text-align:justify;\
               text-justify:inter-character;text-wrap:stable;hyphenate-character:'-'";
    let p = noto(&format!(
        "<p dir=rtl style=\"{css};width:90px\">مستشفى&shy;مستشفى</p>"
    ))
    .unwrap();
    let (_, end) = p.line_extent("م");
    assert!(near(end, 90.), "{end}");
    for width in [90., 100., 110., 120.] {
        let p = noto(&format!(
            "<p style=\"{css};width:{width}px\">aa مستشفى&shy;مستشفى</p>"
        ))
        .unwrap();
        let (_, y, _, _) = p.at("a");
        let hyphen_y = p.at("م").1;
        assert!(near(y, hyphen_y), "{width} 首行应容纳阿拉伯词");
        let first: Vec<_> = {
            let glyphs = p.glyphs();
            let top = glyphs.iter().map(|g| g.2).fold(f64::MAX, f64::min);
            glyphs.into_iter().filter(|g| g.2 < top + 24.).collect()
        };
        let start = first.iter().map(|g| g.1).fold(f64::MAX, f64::min);
        let end = first.iter().map(|g| g.1 + g.3).fold(f64::MIN, f64::max);
        assert!(near(start, 0.) && near(end, width), "{width} {start} {end}");
    }
}

#[test]
fn letter_gaps_follow_each_letter_in_its_own_direction() {
    // 每字 16px，余量 32px 分给 a|b、b|c 两处。RTL 的行首在右。
    let css = "width:80px;text-align:justify;text-align-last:justify;text-justify:inter-character";
    // 字素矩形含其后的空隙，所以直接看字形。a、b、c 的字形号为 67、68、69。
    let x_of =
        |p: &Rendered| [67, 68, 69].map(|id| p.glyphs().iter().find(|g| g.0 == id).unwrap().1);
    assert_eq!(x_of(&ahem("<p>abc</p>", css)), [0., 32., 64.]);
    let p = ahem("<p dir=rtl><bdo dir=rtl>abc</bdo></p>", css);
    assert_eq!(x_of(&p), [64., 32., 0.]);
}

#[test]
fn justification_never_gives_space_to_hanging_spaces() {
    // 可见内容 ab c 为 64px，余量 32px 全给词中空格，c 的末端恰为 96px。
    let kept = "white-space:pre-wrap;";
    for (text, extra) in [("ab c   ef gh", kept), ("ab c\u{3000}ef gh", "")] {
        let css = format!("{extra}text-align:justify;width:96px");
        let p = ahem(&format!("<p>{text}</p>"), &css);
        assert_eq!(p.xs(&["a", "b", "c", "e"]), [0., 16., 80., 0.], "{text:?}");
        let p = ahem(&format!("<p dir=rtl><bdo dir=rtl>{text}</bdo></p>"), &css);
        assert_eq!(p.xs(&["a", "b", "c", "e"]), [80., 64., 0., 80.], "{text:?}");
        // 注音列另有一处机会，余量按 b 前与空格平分为 8px、24px。
        let ruby = text.replacen('a', "<ruby>a<rt>r</rt></ruby>", 1);
        let p = ahem(&format!("<p>{ruby}</p>"), &css);
        assert_eq!(p.x("c"), 80., "{text:?}");
        assert_eq!(p.at("e").0, 0., "{text:?}");

        let css = format!("{extra}text-align:justify;height:96px;writing-mode:vertical-rl");
        for body in [text, ruby.as_str()] {
            let p = ahem(&format!("<p>{body}</p>"), &css);
            assert_eq!((p.at("a").1, p.at("c").1), (0., 80.), "{body:?}");
        }
        let p = ahem(&format!("<p dir=rtl><bdo dir=rtl>{text}</bdo></p>"), &css);
        assert_eq!((p.at("a").1, p.at("c").1), (80., 0.), "{text:?}");
    }
    // 悬挂的每个空格保持自然宽。
    let p = ahem(
        "<p>ab c   ef gh</p>",
        "white-space:pre-wrap;text-align:justify;width:96px",
    );
    let spaces = p.all(" ");
    assert_eq!(
        spaces[1..4].iter().map(|r| (r.0, r.2)).collect::<Vec<_>>(),
        [(96., 16.), (112., 16.), (128., 16.)]
    );
    // §4.1.3：强制换行前只在溢出时悬挂。112px 的行仅容 7 个字，三格全部计宽，行已填满。
    let p = ahem(
        "<p>ab c   <br>ef gh</p>",
        "white-space:pre-wrap;text-align:justify;text-align-last:justify;width:112px",
    );
    assert_eq!(p.xs(&["a", "c"]), [0., 48.]);
}

#[test]
fn optimal_justification_measures_split_ligatures() {
    let render = |extra: &str| {
        noto(&format!(
            "<p style=\"font:16px 'FL Noto Serif';width:120px;text-align:justify;\
             text-align-last:justify;text-justify:inter-character;{extra}\">office fine flow office</p>"
        ))
    };
    let Some(auto) = render("") else { return };
    // 首行的少量余白只分给词间，保留连字。末行只有一个词，须拆开连字。
    let forced = render("font-feature-settings:'liga' 1").unwrap().glyphs();
    let split = render("font-variant-ligatures:none").unwrap().glyphs();
    let glyphs = auto.glyphs();
    let first = |g: &[(u16, f64, f64, f64)]| g.partition_point(|item| item.2 == g[0].2);
    assert!(first(&forced) < first(&split));
    assert_eq!(glyphs.len() - first(&glyphs), 6);
    assert_eq!(glyphs[..first(&glyphs)], forced[..first(&forced)]);
    assert_eq!(glyphs[first(&glyphs)..], split[first(&split)..]);
}

#[test]
fn letter_spacing_from_justification_splits_optional_ligatures_only() {
    let Some(_) = conformance_fonts_dir() else {
        return;
    };
    // CSS Text 3 §6.4.3 与 §8：字间加了空隙后不能再用可选连字。
    let css = "font:40px 'FL Noto Serif';text-align:justify;text-align-last:justify;\
               text-justify:inter-character";
    for axis in ["width:390px", "height:390px;writing-mode:vertical-rl"] {
        for body in [
            "office fin",
            "office <ruby>x<rt>r</rt></ruby> fin",
            "of<b style='font-weight:400'>fi</b>ce fin",
        ] {
            let render = |extra: &str| {
                noto(&format!("<p style=\"{css};{axis};{extra}\">{body}</p>"))
                    .unwrap()
                    .glyphs()
            };
            let (auto, none) = (render(""), render("font-variant-ligatures:none"));
            assert_eq!(auto.len(), none.len(), "{axis} {body}");
            for (a, b) in auto.iter().zip(&none) {
                assert_eq!(a.0, b.0, "{axis} {body}");
                assert!(
                    near(a.1, b.1) && near(a.2, b.2),
                    "{axis} {body} {a:?} {b:?}"
                );
            }
            // 作者强制的连字整体算一个字，内部不插空隙。
            let forced = render("font-feature-settings:'liga' 1");
            assert!(forced.len() < none.len(), "{axis} {body}");
        }
    }
    // 没有字间扩展时连字照常。
    let plain = noto("<p style=\"font:40px 'FL Noto Serif'\">office fin</p>").unwrap();
    assert!(plain.glyphs().len() < 10);
}

/// 拆开连字前的那趟整形已记下跨节点合字，重排后不得留下这些标记，范围标注会据此切分字形。
#[test]
fn splitting_a_ligature_across_nodes_drops_its_recorded_parts() {
    let Some(fonts) = conformance_fonts_dir() else {
        return;
    };
    let parts = |css: &str, body: &str| {
        let dom = DomTree::parse_document(&format!(
            r#"<!doctype html><link rel="stylesheet" href="fonts.css"><body>
            <p style="font:40px 'FL Noto Serif';width:300px;{css}">{body}</p></body>"#
        ));
        let mut options = base_options("spec/split-ligature-marks.html");
        options.resource_root = Some(fonts.clone());
        let (out, _) = glyph_metrics::with_backend(GlyphMetricsBackend::Exact, || {
            render_parsed_dom(dom, &fonts, &options, &Axes::default())
        })
        .unwrap();
        // 文档只有十来个节点。
        (0..32)
            .filter_map(|node| out.hit_map.ligature_part(node, 0))
            .collect::<Vec<_>>()
    };
    let spread = "text-align-last:justify;text-justify:inter-character";
    for body in [
        "f<span>i</span>",
        "f<span>i</span> <ruby>x<rt>r</rt></ruby>",
    ] {
        assert_eq!(parts("", body), [(0, 2), (1, 2)], "{body}");
        assert_eq!(parts(spread, body), [], "{body}");
        // 作者强制的连字没有拆开，标记照旧。
        let forced = format!("{spread};font-feature-settings:'liga' 1");
        assert_eq!(parts(&forced, body), [(0, 2), (1, 2)], "{body}");
    }
}

#[test]
fn slanted_nastaliq_joins_are_not_stretched() {
    let Some(_) = conformance_fonts_dir() else {
        return;
    };
    let render = |text: &str, css: &str| {
        noto(&format!(
            "<p dir=rtl lang=ur style=\"font:40px/2.2 'FL Noto Nastaliq Urdu';width:380px;{css}\">{text}</p>"
        ))
        .unwrap()
    };
    let justify = "text-align:justify;text-align-last:justify";
    let bars = |p: &Rendered| {
        p.list
            .items
            .iter()
            .filter(|item| matches!(item, DisplayItem::FillRect { rect, .. } if rect.width < 100.))
            .count()
    };
    let text = "نسخ پہلی کتب";
    let (natural, justified) = (render(text, ""), render(text, justify));
    assert_eq!(bars(&justified), 0);
    // CSS Text 3 §6.4：扩展不能破坏连接。每个词内部只允许整体平移。
    let words = |p: &Rendered| {
        // 3 是该字体空格的字形号。
        p.glyphs()
            .split(|g| g.0 == 3)
            .map(|word| {
                word.iter()
                    .map(|g| (g.0, g.1 - word[0].1, g.2 - word[0].2))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
    };
    let (a, b) = (words(&natural), words(&justified));
    assert_eq!((a.len(), b.len()), (3, 3));
    for (a, b) in a.iter().zip(&b) {
        assert_eq!(a.len(), b.len());
        for (a, b) in a.iter().zip(b) {
            assert!(
                a.0 == b.0 && near(a.1, b.1) && near(a.2, b.2),
                "{a:?} {b:?}"
            );
        }
    }
    let (start, end) = justified.line_extent("ن");
    assert!(near(start, 0.) && near(end, 380.), "{start} {end}");
    // محمد 的最后一处连接在基线上，仍可延展，每词一条。
    assert_eq!(bars(&render("محمد محمد", justify)), 2);
}

#[test]
fn ruby_lines_draw_with_the_same_context_they_measure() {
    let Some(_) = conformance_fonts_dir() else {
        return;
    };
    // 行首破折号承接上一行末字的文字系统，绘制宽度必须与断行、对齐所用的一致。
    let css = "font:13px 'FL Noto Sans JP','FL Noto Sans Mongolian','FL Noto Sans Hebrew',\
               'FL Noto Sans Devanagari'";
    for last in ["ᠡ", "א", "अ"] {
        let p = noto(&format!(
            "<p lang=ja style=\"{css};width:130px;text-align:justify;text-align-last:justify\">\
             漢漢漢漢漢漢漢{last} ——、、<ruby>漢字漢字<rt>あ</rt></ruby><br>一</p>"
        ))
        .unwrap();
        let (start, end) = p.line_extent("、");
        assert!(near(start, 0.) && near(end, 130.), "{last} {start} {end}");
    }
    for width in [95., 96.] {
        let p = noto(&format!(
            "<p lang=ja style=\"{css};width:{width}px\">\
             漢漢漢漢漢अ ——、、<ruby>漢字漢字<rt>あ</rt></ruby></p>"
        ))
        .unwrap();
        let (_, end) = p.line_extent("、");
        assert!(end <= width + 0.05, "{width} {end}");
    }
}

#[test]
fn columns_of_one_ruby_stay_in_one_box_until_reordering_separates_them() {
    fn ruby(node: &BoxNode) -> Option<&BoxNode> {
        if node.tag == "ruby" {
            return Some(node);
        }
        node.children.iter().find_map(ruby)
    }
    for (body, x) in [
        ("<p>x<ruby>a<rt>r</rt>b<rt>r</rt></ruby>y</p>", 16.),
        // RTL 段落里的 LTR 注音列仍按段落次序相接。右起为 x、a、b、y。
        (
            "<p dir=rtl><bdo dir=rtl>x<ruby>a<rt>r</rt>b<rt>r</rt></ruby>y</bdo></p>",
            16.,
        ),
    ] {
        let p = ahem(body, "width:64px");
        let node = ruby(&p.paragraph).unwrap();
        assert!(node.fragments.is_empty(), "{body} {:?}", node.fragments);
        assert_eq!((node.rect.x, node.rect.width), (x, 32.), "{body}");
    }
}
