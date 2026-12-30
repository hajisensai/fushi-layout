//! CSS Fonts 4 §2.1.1、§5.1（#421、#428）。从同一份 HTML 走完字体登记、断行和 CPU 绘制。
//! 参照页只用无歧义的族名。栈末为 Ahem，避免字体漏载却仍与参照页相同。
use fl_engine::{
    dom::DomTree,
    glyph_metrics::{with_backend, GlyphMetricsBackend},
    pipeline::{render_parsed_frame, Axes},
    rasterize,
    style::MatrixInjection,
    RenderOptions,
};
use std::path::Path;

const SERIF: &str = "conformance/fonts/files/NotoSerif.ttf";
const SANS: &str = "conformance/fonts/files/NotoSansSC.ttf";
const AHEM: &str = "crates/fl_engine/tests/corpus/assets/ahem.woff";

struct Sample {
    height: f64,
    ch: f64,
    rects: Vec<[f64; 4]>,
    pixels: Vec<u8>,
}

impl Sample {
    #[track_caller]
    fn assert_matches(&self, expected: &Self, family: &str) {
        assert_eq!(self.height, expected.height, "{family} 段落高度");
        assert_eq!(self.ch, expected.ch, "{family} 计算样式阶段的 1ch");
        assert_eq!(self.rects, expected.rects, "{family} 字素位置与断行");
        assert!(self.pixels == expected.pixels, "{family} CPU 位图不一致");
    }
}

fn render(faces: &[(&str, &str)], family: &str, lang: &str, weight: u16) -> Sample {
    let mut css = format!("@font-face{{font-family:Last;src:url({AHEM})}}");
    for (name, file) in faces {
        css.push_str(&format!("@font-face{{font-family:{name};src:url({file})}}"));
    }
    let html = format!(
        r#"<!doctype html><html lang="{lang}"><style>
        {css}
        body,p{{margin:0;background:white;color:black}}
        p,div{{font-size:20px;line-height:30px;word-break:break-all;
           font-weight:{weight};font-family:{family},Last}}
        p{{width:112px}}div{{width:1ch}}
        </style><body><p>mmmmmmmmmmmm</p><div></div></body></html>"#
    );
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let options = RenderOptions {
        case_id: "unit/family-names.html".into(),
        viewport_width: 128.,
        viewport_height: 100.,
        device_pixel_ratio: 1.,
        font_size_px: 20.,
        line_height: "normal".into(),
        matrix_injection: MatrixInjection::Layer,
        hyphen_data_dir: None,
        resource_root: None,
    };
    let (output, pixels) = with_backend(GlyphMetricsBackend::Exact, || {
        let (output, fonts, frame) = render_parsed_frame(
            DomTree::parse_document(&html),
            &root,
            &options,
            &Axes::default(),
        )
        .unwrap();
        assert!(fonts.get("Last").is_some(), "未加载 Ahem");
        (output, rasterize(&frame, &fonts).unwrap().data().to_vec())
    });
    let [p, measure] = output.layout_dump.root.children[1].children.as_slice() else {
        panic!("{family} 缺少段落或 1ch 测量盒");
    };
    assert_eq!((p.tag.as_str(), measure.tag.as_str()), ("p", "div"));
    let clusters = &p.texts[0].clusters;
    assert_eq!(clusters.len(), 12, "{family} 字素数");
    let rects = clusters
        .iter()
        .map(|c| {
            let [r] = c.rects.as_slice() else {
                panic!("{family} 字素矩形缺失或重复")
            };
            [r.x, r.y, r.width, r.height]
        })
        .collect();
    assert!(
        pixels
            .chunks_exact(4)
            .any(|rgba| rgba[3] == 255 && rgba[0] < 128),
        "{family} 位图空白"
    );
    Sample {
        height: p.rect.height,
        ch: measure.rect.width,
        rects,
        pixels,
    }
}

#[test]
fn locked_faces_have_distinct_wraps_and_ink() {
    let sans = render(&[("Control", SANS)], "Control", "en", 400);
    let serif = render(&[("Control", SERIF)], "Control", "en", 400);
    let fallback = render(&[], "Missing", "en", 400);
    assert_eq!(sans.height, 60.);
    assert_eq!(serif.height, 90.);
    assert_ne!(sans.ch, serif.ch);
    assert_eq!(fallback.ch, 20.);
    assert!(sans.pixels != serif.pixels);
    assert!(fallback.pixels != sans.pixels && fallback.pixels != serif.pixels);
}

#[test]
fn literal_quotes_and_spaces_survive_both_registration_orders() {
    let plain = render(&[("Control", SANS)], "Control", "en", 400);
    let literal = render(&[("Control", SERIF)], "Control", "en", 400);
    for (name, request) in [
        (r#"'"Book"'"#, r#""\"Book\"""#),
        (r#""'Book'""#, r#"\27 Book\27"#),
        (r#""\"Book""#, r#"\22 Book"#),
        (r#""Book\"""#, r#"Book\22"#),
        (r#"" Book ""#, r#""\20 Book\20""#),
        (r#"" Book""#, r#"\20 Book"#),
        (r#""Book ""#, r#"Book\20"#),
    ] {
        let a = (r#""Book""#, SANS);
        let b = (name, SERIF);
        for faces in [[a, b], [b, a]] {
            for family in ["Book", "'Book'", r#"\42 ook"#] {
                render(&faces, family, "en", 400).assert_matches(&plain, family);
            }
            render(&faces, request, "en", 400).assert_matches(&literal, request);
        }
    }
}

#[test]
fn a_missing_literal_family_cannot_fall_back_to_a_trimmed_alias() {
    let fallback = render(&[], "Missing", "en", 400);
    for (registered, missing) in [
        ("Book", r#"'"Book"'"#),
        (r#"\22 Book\22"#, "Book"),
        ("' Book '", "Book"),
        ("Book", "' Book '"),
    ] {
        render(&[(registered, SERIF)], missing, "en", 400).assert_matches(&fallback, missing);
    }
}

#[test]
fn weighted_faces_retain_literal_quotes_and_full_case_folding() {
    let regular = render(&[("Control", SERIF)], "Control", "en", 400);
    let bold = render(&[("Control", SERIF)], "Control", "en", 700);
    assert!(regular.pixels != bold.pixels);
    let faces = [(r#"\22 Stra\df e\22"#, SERIF), ("STRASSE", SANS)];
    let query = r#"'"STRASSE"'"#;
    render(&faces, query, "en", 700).assert_matches(&bold, query);
    let sans = render(&[("Control", SANS)], "Control", "en", 700);
    render(&faces, "Straße", "en", 700).assert_matches(&sans, "Straße");
}

#[test]
fn decoded_identifiers_join_with_one_space_but_strings_keep_their_spaces() {
    let faces = [("First   Book", SANS), ("'First  Book'", SERIF)];
    for (family, file) in [
        ("'First Book'", SANS),
        ("First\t   Book", SANS),
        (r#"First\20 Book"#, SANS),
        (r#""First  Book""#, SERIF),
        (r#"First\ \ Book"#, SERIF),
    ] {
        let control = render(&[("Control", file)], "Control", "en", 400);
        render(&faces, family, "en", 400).assert_matches(&control, family);
    }
}

#[test]
fn a_quoted_generic_name_cannot_capture_the_generic_keyword() {
    let faces = [("'serif'", SERIF), ("RealSans", SANS)];
    let generic = render(&[("RealSans", SANS)], "serif,RealSans", "en", 400);
    let named = render(&[("Control", SERIF)], "Control", "en", 400);
    assert!(generic.pixels != named.pixels);
    for family in ["SERIF,RealSans", r#"s\65 rif,RealSans"#] {
        render(&faces, family, "en", 400).assert_matches(&generic, family);
    }
    for family in [r#""SeRiF",RealSans"#, r#""s\65 rif",RealSans"#] {
        render(&faces, family, "en", 400).assert_matches(&named, family);
    }
}

#[test]
fn only_ascii_keywords_are_generic_even_when_a_name_folds_to_serif() {
    // CSS Values 4 §4.1。U+017F 不是 ASCII 字母，裸 ſerif 是具体名。具体名之间按
    // CSS Fonts 4 §5.1 完整折叠后相等。1ch 求值时的未绑定族栈也必须保留这个区别。
    let generic = render(&[("RealSans", SANS)], "serif,RealSans", "en", 400);
    let named = render(&[("Control", SERIF)], "Control", "en", 400);
    assert_ne!(generic.ch, named.ch);
    for registration in ["ſerif", "'serif'"] {
        let faces = [(registration, SERIF), ("RealSans", SANS)];
        render(&faces, "serif,RealSans", "en", 400).assert_matches(&generic, registration);
        for family in [
            "'serif',RealSans",
            "ſerif,RealSans",
            r#"\17f erif,RealSans"#,
        ] {
            render(&faces, family, "en", 400).assert_matches(&named, family);
        }
    }
}

#[test]
fn unicode_full_folding_matches_across_scripts_and_in_turkish_documents() {
    let control = render(&[("Control", SERIF)], "Control", "tr", 400);
    for (name, request) in [
        ("Café", "CAFÉ"),
        ("Straße", "STRASSE"),
        ("κόσμος", "ΚΌΣΜΟΣ"),
        ("σ", "ς"),
        ("Книга", "КНИГА"),
        ("Ꭰ", "ꭰ"),
        ("İ", "i\u{307}"),
        ("I", "i"),
    ] {
        for (registered, family) in [(name, request), (request, name)] {
            let faces = [(registered, SERIF), ("RealSans", SANS)];
            let query = format!(r#""{family}",RealSans"#);
            render(&faces, &query, "tr", 400).assert_matches(&control, &query);
        }
    }
}

#[test]
fn equivalent_spellings_share_the_same_face_order() {
    // CSS Fonts 4 §4.5.1。覆盖相同字符的同族分片按声明逆序选择，精确拼写没有额外优先级。
    let sans = render(&[("Control", SANS)], "Control", "en", 400);
    let serif = render(&[("Control", SERIF)], "Control", "en", 400);
    for (a, b) in [("Café", "CAFÉ"), ("Straße", "STRASSE")] {
        for family in [a, b] {
            render(&[(a, SANS), (b, SERIF)], family, "en", 400).assert_matches(&serif, family);
            render(&[(b, SERIF), (a, SANS)], family, "en", 400).assert_matches(&sans, family);
        }
    }
}

#[test]
fn matching_does_not_normalize_unicode_or_apply_turkish_tailoring() {
    let plain = render(&[("Control", SANS)], "Control", "tr", 400);
    let other = render(&[("Control", SERIF)], "Control", "tr", 400);
    for (a, b) in [("Café", "Cafe\u{301}"), ("I", "ı"), ("İ", "i")] {
        for faces in [[(a, SANS), (b, SERIF)], [(b, SERIF), (a, SANS)]] {
            render(&faces, a, "tr", 400).assert_matches(&plain, a);
            render(&faces, b, "tr", 400).assert_matches(&other, b);
        }
    }
}
