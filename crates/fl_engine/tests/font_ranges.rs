//! 使用随引擎回归语料分发的 Ahem 文件，普通 CI 也能检查分片选择。
use std::path::Path;

use fl_engine::dom::DomTree;
use fl_engine::fonts::FontRegistry;
use fl_engine::style::load_document_styles;

fn registry(css: &str) -> FontRegistry {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/assets");
    let dom = DomTree::parse(&format!("<style>{css}</style>"));
    let mut fonts = FontRegistry::new();
    load_document_styles(&dom, &root, None, &mut fonts).unwrap();
    fonts
}

#[test]
fn ranges_filter_characters_before_trying_the_next_family() {
    let fonts = registry(
        r#"
        @font-face {font-family: special;src:url("ahem.woff");unicode-range:u+41-42, U+44, U+5?}
        @font-face {font-family: base;src:url("ahem.woff2")}
        "#,
    );
    let stack = ["special".into(), "base".into()];
    for ch in "ABDPZ".chars() {
        assert_eq!(
            fonts.resolve_for_char(&stack, ch).unwrap().family,
            "special",
            "{ch}"
        );
    }
    for ch in "CEa ".chars() {
        assert_eq!(
            fonts.resolve_for_char(&stack, ch).unwrap().family,
            "base",
            "{ch}"
        );
    }
    assert_eq!(fonts.primary_font(&stack).unwrap().family, "base");
    assert!(fonts.resolve_for_char(&stack[..1], 'C').is_none());
}

#[test]
fn same_family_respects_source_order_and_retains_the_selected_file() {
    let fonts = registry(
        r#"
        @font-face {font-family: mixed;src:url("ahem.woff")}
        @font-face {font-family: mixed;src:url("ahem.woff2");unicode-range:U+26, U+41-42}
        "#,
    );
    let stack = ["MIXED".into()];
    let base = fonts.resolve_for_char(&stack, 'D').unwrap();
    let special = fonts.resolve_for_char(&stack, '&').unwrap();
    assert_ne!(base.family, special.family);
    for font in [base, special] {
        assert!(std::ptr::eq(font, fonts.get(&font.family).unwrap()));
    }
    assert!(std::ptr::eq(
        special,
        fonts.resolve_for_char(&stack, 'B').unwrap()
    ));
    assert!(std::ptr::eq(base, fonts.primary_font(&stack).unwrap()));
}

#[test]
fn font_face_name_decodes_css_escapes_and_joins_identifiers() {
    for (descriptor, expected) in [
        ("Book   Family", "Book Family"),
        ("Book\tFamily", "Book Family"),
        (r"Book\ Family", "Book Family"),
        (r"Book\20 Family", "Book Family"),
        (r#""Book\000020Family""#, "Book Family"),
        (r"'Book\20 Family'", "Book Family"),
        (r"Book\, Wide", "Book, Wide"),
        (r#""Book, Wide""#, "Book, Wide"),
        (r#""Book \"Wide\"""#, "Book \"Wide\""),
        (r#""Book  Family""#, "Book  Family"),
    ] {
        let fonts = registry(&format!(
            r#"@font-face {{font-family:{descriptor};src:url("ahem.woff")}}"#
        ));
        assert_eq!(
            fonts.get(expected).map(|f| f.family.as_str()),
            Some(expected),
            "{descriptor}"
        );
        if expected == "Book  Family" {
            assert!(fonts.get("Book Family").is_none());
        }
    }
}

#[test]
fn font_face_name_matches_the_same_spelling_in_a_fallback_list() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/assets");
    for (spelling, expected) in [
        ("Book   Family", "Book Family"),
        (r"Book\ Family", "Book Family"),
        (r#""Book\20 Family""#, "Book Family"),
        (r"Book\, Wide", "Book, Wide"),
        (r#""Book  Family""#, "Book  Family"),
    ] {
        let dom = DomTree::parse(&format!(
            r#"<style>@font-face {{font-family:{spelling};src:url("ahem.woff")}}
            p {{font-family:"", Missing, {spelling}, Fallback}}</style><p id=sample>A</p>"#
        ));
        let mut fonts = FontRegistry::new();
        let engine = load_document_styles(&dom, &root, None, &mut fonts).unwrap();
        let styles = engine.compute_tree_with_viewport(&dom, 420., 420.);
        let (_, style) = styles
            .iter()
            .find(|(id, _)| dom.attr(**id, "id") == Some("sample"))
            .unwrap();
        assert_eq!(
            style.font_family,
            ["Missing", expected, "Fallback"],
            "{spelling}"
        );
        assert_eq!(
            fonts
                .resolve_for_char(&style.font_family, 'A')
                .unwrap()
                .family,
            expected
        );
    }
}

#[test]
fn font_face_name_rejects_lists_and_invalid_overrides() {
    for invalid in [
        "One, Two",
        "Other !important",
        "''",
        "Book 123",
        r#""Book" Family"#,
        "var(--family)",
        "inherit",
        "default",
        r"De\66 ault",
        "serif",
    ] {
        let fonts = registry(&format!(
            r#"@font-face {{font-family:Keep;font-family:{invalid};src:url("ahem.woff")}}"#
        ));
        assert!(fonts.get("Keep").is_some(), "{invalid}");
    }
    let fonts = registry(r#"@font-face {font-family:"serif";src:url("ahem.woff")}"#);
    assert!(fonts.get("serif").is_some());
}

#[test]
fn named_face_does_not_capture_the_same_generic_keyword() {
    use fl_engine::fonts::font_match::bind_styles;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/assets");
    let dom = DomTree::parse(
        r#"<style>
        @font-face {font-family:"serif";src:url(ahem.woff)}
        @font-face {font-family:Book;src:url(ahem.woff2)}
        #named {font-family:"", "serif", Book}
        #generic {font-family:serif, Book}
        #escaped {font-family:s\65 rif, Book}
    </style><p id=named>A</p><p id=generic>B</p><p id=escaped>C</p>"#,
    );
    let mut fonts = FontRegistry::new();
    let engine = load_document_styles(&dom, &root, None, &mut fonts).unwrap();
    let mut styles = engine.compute_tree_with_viewport(&dom, 420., 420.);
    bind_styles(&mut styles, &mut fonts);
    for (id, expected) in [("named", "serif"), ("generic", "Book"), ("escaped", "Book")] {
        let (_, style) = styles
            .iter()
            .find(|(node, _)| dom.attr(**node, "id") == Some(id))
            .unwrap();
        assert_eq!(
            fonts
                .resolve_for_char(&style.font_family, 'A')
                .unwrap()
                .family,
            expected,
            "{id}"
        );
    }
    // 宿主直接登记的通用族没有 CSS 引号语义，替换作者字体后原键仍可匹配。
    fonts.load_file("SERIF", &root.join("ahem.woff")).unwrap();
    let mut styles = engine.compute_tree_with_viewport(&dom, 420., 420.);
    bind_styles(&mut styles, &mut fonts);
    let (_, style) = styles
        .iter()
        .find(|(node, _)| dom.attr(**node, "id") == Some("generic"))
        .unwrap();
    assert_eq!(
        fonts
            .resolve_for_char(&style.font_family, 'B')
            .unwrap()
            .family,
        "SERIF"
    );
}

#[test]
fn invalid_range_list_does_not_override_previous_valid_descriptor() {
    for invalid in [
        "U+40-20",
        "U+110000",
        "U+12?3",
        "U+2?????",
        "U+10,",
        "U+0041,U+xyz",
        "U+1-FFFFFF",
        "U+十",
    ] {
        let fonts = registry(&format!(
            r#"@font-face {{font-family:test;src:url("ahem.woff");unicode-range:U+41;unicode-range:{invalid};}}"#
        ));
        let stack = ["test".into()];
        assert!(fonts.resolve_for_char(&stack, 'B').is_none(), "{invalid}");
        assert!(fonts.resolve_for_char(&stack, 'A').is_some(), "{invalid}");
    }
}

#[test]
#[ignore = "需要 node conformance/fonts/fetch_fonts.mjs 下载锁定字体"]
fn emoji_variation_selector_prefers_explicit_cmap14_mapping() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/fonts");
    // 两个表情族的 @font-face 登记在 fonts.css，宿主另加载 supplemental.css。
    let dom = DomTree::parse(
        r#"<link rel="stylesheet" href="fonts.css"><link rel="stylesheet" href="supplemental.css">"#,
    );
    let mut fonts = FontRegistry::new();
    load_document_styles(&dom, &root, None, &mut fonts).unwrap();
    let stack = ["FL Noto Emoji".into(), "FL Noto Color Emoji".into()];
    let family = |text: &str| {
        fl_engine::text::pick_font_for_cluster(&fonts, &stack, text)
            .unwrap()
            .family
            .as_str()
    };
    assert_eq!(family("❤"), "FL Noto Emoji");
    assert_eq!(family("❤️"), "FL Noto Color Emoji");
    assert_eq!(family("👩🏽‍💻"), "FL Noto Emoji");
}

#[test]
#[ignore = "需要 node conformance/fonts/fetch_fonts.mjs 下载锁定字体"]
fn host_supplemental_stack_routes_symbols_like_blink_fallback_priority() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/fonts");
    let dom = DomTree::parse(
        r#"<link rel="stylesheet" href="fonts.css"><link rel="stylesheet" href="supplemental.css">"#,
    );
    let mut fonts = FontRegistry::new();
    load_document_styles(&dom, &root, None, &mut fonts).unwrap();
    // 宿主栈：正文字体之后接 --fl-font-supplemental（次序见 supplemental.css）。
    let stack: Vec<String> = [
        "FL Noto Serif",
        "FL Noto Sans Math",
        "FL Noto Sans Symbols 2",
        "FL Noto Sans Symbols",
        "FL Noto Emoji",
        "FL Noto Color Emoji",
        "FL Plangothic P1",
    ]
    .map(String::from)
    .into();
    let family = |text: &str| {
        fl_engine::text::pick_font_for_cluster(&fonts, &stack, text)
            .unwrap()
            .family
            .clone()
    };
    // 数学运算符与箭头：数学字体。↔ 是默认文本呈现的 emoji，也走文字字体（Blink kText）。
    for text in ["∑", "⟶", "↔", "⧉"] {
        assert_eq!(family(text), "FL Noto Sans Math", "{text}");
    }
    // 杂项符号：默认文本呈现，越过 emoji 字体。
    assert_eq!(family("✔"), "FL Noto Sans Symbols 2");
    for text in ["☺", "♃", "☊", "🜀"] {
        assert_eq!(family(text), "FL Noto Sans Symbols", "{text}");
    }
    // 默认 emoji 呈现（Emoji_Presentation=Yes）：符号字体的 unicode-range 已去掉，落到单色 emoji。
    for text in ["⌚", "⭐", "♈", "😀"] {
        assert_eq!(family(text), "FL Noto Emoji", "{text}");
    }
    // VS15：第一个没有彩色表、有基字的字体；VS16：第一个 cmap 14 收录或带彩色表的字体。
    assert_eq!(family("✔\u{FE0E}"), "FL Noto Sans Symbols 2");
    assert_eq!(family("⌚\u{FE0E}"), "FL Noto Emoji");
    for text in ["✔\u{FE0F}", "↔\u{FE0F}", "⌚\u{FE0F}", "#\u{FE0F}\u{20E3}"] {
        assert_eq!(family(text), "FL Noto Color Emoji", "{text}");
    }
    // 非 emoji 字符后的 VS16 不约束字体选择（Blink `IsEmojiVariationSequence`）。
    assert_eq!(family("∑\u{FE0F}"), "FL Noto Sans Math");
}

mod matching {
    use super::registry;
    use fl_engine::fonts::font_match::{FontQuery, FontSelectionRequest, FontSelectionValue};
    use std::sync::Arc;

    fn query(weight: f64, slope: f64) -> FontQuery {
        FontQuery {
            request: FontSelectionRequest {
                weight: FontSelectionValue::new(weight),
                width: FontSelectionValue::new(100.),
                slope: FontSelectionValue::new(slope),
            },
            italic_keyword: slope == 14.,
            synthesize_weight: true,
            synthesize_style: true,
            optical_sizing: true,
            font_size: 16.,
            variations: Vec::new(),
            legacy_weight: weight as u16,
        }
    }

    #[test]
    fn file_reload_rebinds_only_the_replaced_family_and_keeps_issued_keys() {
        let mut fonts = registry(
            r#"
            @font-face {font-family:Book;src:url("ahem.woff");unicode-range:U+41}
            @font-face {font-family:Booklet;src:url("ahem.woff")}
        "#,
        );
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let file = root.join("tests/corpus/assets/ahem.woff");
        let bold = query(700., 0.);
        let old = fonts.bind_family("Book", &bold).unwrap();
        let alias = fonts.bind_family("Booklet", &bold).unwrap();
        let covers_b = |fonts: &fl_engine::fonts::FontRegistry, key: &String| {
            fonts
                .resolve_for_char(std::slice::from_ref(key), 'B')
                .is_some()
        };
        assert!(!covers_b(&fonts, &old));

        // 读文件失败和解码失败都应保留已有绑定。
        for invalid in [root.join("missing-font.woff"), root.join("Cargo.toml")] {
            assert!(fonts.load_file("BOOK", &invalid).is_err());
            assert_eq!(fonts.bind_family("book", &bold).as_ref(), Some(&old));
            assert!(!covers_b(&fonts, &old));
        }

        // 同一文件移除了 unicode-range，合成粗体签名不变，旧实例不能被重新命中。
        fonts.load_file("BOOK", &file).unwrap();
        let current = fonts.bind_family("book", &bold).unwrap();
        assert_ne!(current, old);
        assert!(covers_b(&fonts, &current));
        assert!(!covers_b(&fonts, &old));
        assert_eq!(fonts.bind_family("Booklet", &bold), Some(alias));
        // 重复加载同一份无范围、无描述符的文件应继续复用实例。
        fonts.load_file("BOOK", &file).unwrap();
        assert_eq!(fonts.bind_family("Book", &bold), Some(current));
    }

    #[test]
    fn file_reload_drops_cached_no_binding_and_previous_weight_groups() {
        let file =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/assets/ahem.woff");
        let bold = query(700., 0.);
        let normal = query(400., 0.);
        let mut fonts =
            registry(r#"@font-face {font-family:Book;src:url("ahem.woff");font-weight:700}"#);
        // 原本已有粗体，缓存的是无需实例的 None。替换后需要合成。
        assert_eq!(fonts.bind_family("Book", &bold), None);
        fonts.load_file("Book", &file).unwrap();
        let key = fonts.bind_family("Book", &bold).unwrap();
        assert!(fonts.get(&key).unwrap().synthetic_bold());

        let mut pair = registry(
            r#"
            @font-face {font-family:Pair;src:url("ahem.woff");font-weight:300}
            @font-face {font-family:Pair;src:url("ahem.woff2");font-weight:700}
        "#,
        );
        let old_light = pair.bind_family("Pair", &normal).unwrap();
        let old_bold = pair.bind_family("Pair", &bold).unwrap();
        pair.load_file("pair", &file).unwrap();
        assert_eq!(pair.bind_family("Pair", &normal), None);
        let new_bold = pair.bind_family("Pair", &bold).unwrap();
        assert!(pair.get(&new_bold).unwrap().synthetic_bold());
        assert!(!pair.get(&old_bold).unwrap().synthetic_bold());
        assert!(pair.get(&old_light).is_some());
    }

    #[test]
    fn file_reload_rebinds_after_font_bytes_change_without_a_descriptor_change() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/assets");
        let mut fonts = fl_engine::fonts::FontRegistry::new();
        let bold = query(700., 0.);
        fonts.load_file("Edition", &dir.join("ahem.woff")).unwrap();
        let old = fonts.bind_family("Edition", &bold).unwrap();
        let first = fonts.get(&old).unwrap().data.clone();
        fonts
            .load_file("edition", &dir.join("emoji-variants.woff"))
            .unwrap();
        let current = fonts.bind_family("EDITION", &bold).unwrap();
        assert_ne!(old, current);
        assert!(Arc::ptr_eq(&first, &fonts.get(&old).unwrap().data));
        assert!(Arc::ptr_eq(
            &fonts.get("Edition").unwrap().data,
            &fonts.get(&current).unwrap().data
        ));
        assert_ne!(first, fonts.get(&current).unwrap().data);
    }

    #[test]
    fn invalid_descriptors_preserve_the_matching_capabilities_and_ranges() {
        let mut fonts = registry(
            r#"
            @font-face {
                font-family:Probe;
                src:url(ahem.woff);
                font-weight:700;
                font-weight:1 2 3;
                font-weight:400!important;
                font-style:italic;
                font-style:oblique 120deg;
                unicode-range:U+41;
                unicode-range:U+42!important;
                font:16px Other;
            }
        "#,
        );
        assert_eq!(fonts.bind_family("Probe", &query(700., 14.)), None);
        let stack = ["Probe".to_owned()];
        assert!(fonts.resolve_for_char(&stack, 'A').is_some());
        assert!(fonts.resolve_for_char(&stack, 'B').is_none());
        assert!(fonts.get("Other").is_none());
    }

    #[test]
    fn weight_descriptors_select_one_face_group_per_request() {
        let mut fonts = registry(
            r#"
            @font-face {font-family: pair;src:url("ahem.woff");font-weight:300}
            @font-face {font-family: pair;src:url("ahem.woff2");font-weight:700}
            "#,
        );
        let light = fonts.bind_family("pair", &query(400., 0.)).unwrap();
        let heavy = fonts.bind_family("pair", &query(600., 0.)).unwrap();
        // 同一请求复用同一实例族；缓存挂在注册表上，跨调用（settle 的每一轮）键不变，
        // 不重复登记实例。
        assert_eq!(
            fonts.bind_family("pair", &query(600., 0.)),
            Some(heavy.clone())
        );
        assert_eq!(
            fonts.bind_family("PAIR", &query(400., 0.)),
            Some(light.clone())
        );
        let same = |key: &str, shard: &str| {
            Arc::ptr_eq(
                &fonts.get(key).unwrap().data,
                &fonts.get(shard).unwrap().data,
            )
        };
        // 400 在 400–500 之间找不到更重的面，退而选更轻的 300；600 先向上选 700。
        assert!(same(&light, "pair\u{0}0"));
        assert!(same(&heavy, "pair\u{0}1"));
        assert!(!fonts.get(&heavy).unwrap().synthetic_bold());
        // 绑定后的族只含所选组，不再回退到另一字重的面。
        let stack = [light];
        let picked = &fonts.resolve_for_char(&stack, 'A').unwrap().family;
        assert!(same(picked, "pair\u{0}0"));
    }

    #[test]
    fn regular_only_family_synthesizes_bold_and_italic() {
        let mut fonts = registry(r#"@font-face {font-family: solo;src:url("ahem.woff")}"#);
        // 普通请求与旧行为等价，沿用原族名。
        assert_eq!(fonts.bind_family("solo", &query(400., 0.)), None);
        let bold = fonts.bind_family("solo", &query(700., 0.)).unwrap();
        assert!(fonts.get(&bold).unwrap().synthetic_bold());
        assert!(!fonts.get(&bold).unwrap().synthetic_italic());
        let italic = fonts.bind_family("solo", &query(400., 14.)).unwrap();
        assert!(fonts.get(&italic).unwrap().synthetic_italic());
        // 低于 600 的字重与低于 14 度的倾斜不合成。
        assert_eq!(fonts.bind_family("solo", &query(599., 13.)), None);
    }

    #[test]
    fn declared_bold_face_is_not_emboldened_again() {
        let mut fonts = registry(
            r#"
            @font-face {font-family: duo;src:url("ahem.woff")}
            @font-face {font-family: duo;src:url("ahem.woff2");font-weight:bold;font-style:italic}
            "#,
        );
        let key = fonts.bind_family("duo", &query(700., 14.)).unwrap();
        let font = fonts.get(&key).unwrap();
        assert!(!font.synthetic_bold() && !font.synthetic_italic());
    }
}

/// CSS Fonts 4 §2.1：空字符串是有效的 `<family-name>`，赢得层叠后匹配不到字体。
#[test]
fn an_empty_family_name_overrides_lower_priority_and_inherited_families() {
    use fl_engine::fonts::font_match::bind_styles;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/assets");
    for (rule, size) in [
        (r#"font-family:"""#, 16.),
        (r#"font-family:"", ''"#, 16.),
        (r#"font:20px """#, 20.),
    ] {
        for lower in ["p{font-family:A}", "p{font-family:monospace}", ""] {
            let dom = DomTree::parse(&format!(
                r#"<style>@font-face{{font-family:A;src:url(ahem.woff)}}
                @font-face{{font-family:B;src:url(ahem.woff2)}}
                body{{font-family:B}} {lower} #x{{{rule}}}</style><p id=x>A</p>"#
            ));
            let mut fonts = FontRegistry::new();
            let engine = load_document_styles(&dom, &root, None, &mut fonts).unwrap();
            let mut styles = engine.compute_tree_with_viewport(&dom, 420., 420.);
            bind_styles(&mut styles, &mut fonts);
            let (_, style) = styles
                .iter()
                .find(|(id, _)| dom.attr(**id, "id") == Some("x"))
                .unwrap();
            assert!(style.font_family.is_empty(), "{lower} {rule}");
            // 被覆盖的 monospace 也不能留下 13px 的默认字号。
            assert_eq!(style.font_size, size, "{lower} {rule}");
            assert!(fonts.resolve_for_char(&style.font_family, 'A').is_none());
        }
    }
}

/// CSS Fonts 4 §2.1.1：裸关键字不匹配作者的同名字族，但宿主为通用族登记的字体仍然有效。
#[test]
fn host_generic_fonts_survive_an_author_face_with_the_same_name() {
    use fl_engine::fonts::font_match::bind_styles;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/assets");
    let host = root.join("ahem.woff");
    let dom = DomTree::parse(
        r#"<style>@font-face{font-family:"serif";src:url(emoji-variants.woff)}
        #generic{font-family:SERIF} #named{font-family:"serif"}</style>
        <p id=generic>A</p><p id=named>B</p>"#,
    );
    for late in [false, true] {
        let mut fonts = FontRegistry::new();
        if !late {
            fonts.load_file("serif", &host).unwrap();
        }
        let engine = load_document_styles(&dom, &root, None, &mut fonts).unwrap();
        if late {
            // 追加登记不替换作者的字面，先后次序不影响裸关键字的结果。
            fonts
                .load_bytes("serif", std::fs::read(&host).unwrap())
                .unwrap();
        }
        let mut styles = engine.compute_tree_with_viewport(&dom, 420., 420.);
        bind_styles(&mut styles, &mut fonts);
        let mut reference = FontRegistry::new();
        reference.load_file("host", &host).unwrap();
        let expected = &reference.get("host").unwrap().data;
        let uses_host = |id: &str| {
            let (_, style) = styles
                .iter()
                .find(|(node, _)| dom.attr(**node, "id") == Some(id))
                .unwrap();
            let stack = &style.font_family;
            let space = fonts.primary_font(stack).unwrap();
            assert!(std::ptr::eq(space, fonts.get(&space.family).unwrap()));
            fonts.resolve_for_char(stack, 'A').unwrap().data == *expected
        };
        assert!(uses_host("generic"), "{late}");
        // 带引号的名称同时匹配两种来源，两个字体都有 A，后登记的优先。
        assert_eq!(uses_host("named"), late);
    }
}
