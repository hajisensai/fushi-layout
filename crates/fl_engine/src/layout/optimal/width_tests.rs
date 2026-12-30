//! 对照最终绘制的整形路径，既检查数值相等，也限制逐行重算的比例。
use std::cell::Cell;

thread_local! {
    static CHECK_WIDTHS: Cell<Option<(usize, usize)>> = const { Cell::new(None) };
    /// 测量过的候选行数与送去整形的字数。
    static LOAD: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
}

pub(in crate::layout) fn count(edges: usize, chars: usize) {
    let load = LOAD.get();
    LOAD.set((load.0 + edges, load.1 + chars));
}

/// Ahem 每字恰为 1em，返回候选数、整形字数与段落高度。
fn load(css: &str, text: &str) -> (usize, usize, f64) {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let options = crate::RenderOptions {
        case_id: "spec/load.html".to_owned(),
        viewport_width: 800.,
        viewport_height: 600.,
        device_pixel_ratio: 1.,
        font_size_px: 16.,
        line_height: "normal".to_owned(),
        matrix_injection: crate::style::MatrixInjection::Layer,
        hyphen_data_dir: None,
        resource_root: Some(root.join("../..")),
    };
    let html = format!(
        r#"<!doctype html><style>@font-face{{font-family:T;src:url("tests/corpus/assets/ahem.woff")}}
        body,p{{margin:0}}p{{font:16px/20px T;{css}}}img{{width:16px;height:16px}}</style>
        <body><p>{text}</p></body>"#
    );
    LOAD.set((0, 0));
    let out = crate::render_html(&html, root, &options).unwrap();
    let (edges, chars) = LOAD.get();
    let p = out.layout_dump.root.children[1].children[0].rect;
    (edges, chars, p.height)
}

/// 每个起点只能考察一行以内的断点，候选数随段长成比例增长。
/// 行宽 20em，词长 3em，一行至多容纳 5 词，超宽后再测一两个候选。
#[test]
fn overfull_candidates_stop_the_scan_whatever_the_line_contains() {
    let words = |n: usize| vec!["aaa"; n].join(" ");
    let image = r#"<img src="data:image/gif;base64,R0lGODlhAQABAAAAACw=">"#;
    let shy = |n: usize| vec!["aaa&shy;bbb&shy;ccc"; n / 3].join(" ");
    for (name, css, make) in [
        (
            "行内图片",
            "width:320px",
            Box::new(|n: usize| format!("{} {image} {}", words(20), words(n)))
                as Box<dyn Fn(usize) -> String>,
        ),
        (
            "段末图片",
            "width:320px",
            Box::new(|n| format!("{} {image}", words(n))),
        ),
        (
            "负字距",
            "width:320px;letter-spacing:-.2px",
            Box::new(words),
        ),
        ("负词距", "width:320px;word-spacing:-1px", Box::new(words)),
        (
            "负边距",
            "width:320px",
            Box::new(|n| {
                format!(
                    "{} <b style='margin-left:-8px'>aaa</b> {}",
                    words(20),
                    words(n)
                )
            }),
        ),
        ("软连字符", "width:320px", Box::new(shy)),
        (
            "竖排图片",
            "height:320px;writing-mode:vertical-rl",
            Box::new(|n| format!("{} {image} {}", words(20), words(n))),
        ),
    ] {
        for wrap in ["auto", "balance"] {
            let css = format!("{css};text-wrap-style:{wrap}");
            let (small, _, _) = load(&css, &make(150));
            let (large, _, _) = load(&css, &make(600));
            assert!(small >= 150, "{name} {wrap} 未进入全段断行：{small}");
            assert!(large <= 5 * small, "{name} {wrap} {small} -> {large}");
            assert!(large <= 600 * 16, "{name} {wrap} {large}");
        }
    }
}

/// 逐行截断时每行只整形一行附近的字，不重测整个剩余词。
#[test]
fn an_unbreakable_run_is_shaped_a_line_at_a_time() {
    for wrap in ["auto", "stable"] {
        for (sep, n) in [("", 4000), ("&nbsp;", 1000)] {
            let css = format!("width:160px;overflow-wrap:anywhere;text-wrap-style:{wrap}");
            let text = |n: usize| {
                if sep.is_empty() {
                    "a".repeat(n)
                } else {
                    vec!["aaa"; n].join(sep)
                }
            };
            let (_, small, short) = load(&css, &text(n / 4));
            let (_, large, tall) = load(&css, &text(n));
            let total = if sep.is_empty() { n } else { 4 * n - 1 };
            // 每行 10em，行高 20px。
            assert_eq!(tall, (total as f64 / 10.).ceil() * 20., "{wrap} {sep}");
            assert!(short < tall);
            assert!(small >= total / 4, "{wrap} {sep} {small}");
            assert!(large <= 5 * small, "{wrap} {sep} {small} -> {large}");
        }
    }
}

pub(super) fn observe(quick: Option<f64>, direct: impl FnOnce() -> f64, start: usize, fit: usize) {
    if let Some((count, hits)) = CHECK_WIDTHS.get() {
        CHECK_WIDTHS.set(Some((count + 1, hits + usize::from(quick.is_some()))));
        if let Some(width) = quick {
            assert_eq!(width, direct(), "候选区间 {start}..{fit}");
        }
    }
}

/// 返回候选数与命中数。命中的区间已在 [`observe`] 中与直接整形逐一比较。
/// 缺少锁定字体时返回 `None`。
fn measure(lang: &str, style: &str, text: &str, fonts: &[&str]) -> Option<(usize, usize)> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dir = root.join("conformance/fonts");
    if !dir.join("files").exists() {
        return None;
    }
    let options = crate::RenderOptions {
        case_id: "spec/paragraph-widths.html".to_owned(),
        viewport_width: 420.,
        viewport_height: 520.,
        device_pixel_ratio: 2.,
        font_size_px: 16.,
        line_height: "1.6".to_owned(),
        matrix_injection: crate::style::MatrixInjection::Layer,
        hyphen_data_dir: None,
        resource_root: Some(root),
    };
    let faces: String = fonts
        .iter()
        .map(|f| format!("@font-face{{font-family:{f};src:url(files/{f}.ttf)}}"))
        .collect();
    let stack = fonts.join(",");
    let html = format!(
        r#"<!doctype html><html lang="{lang}"><style>{faces}
              p{{font:16px/1.5 {stack};width:360px;text-align:justify;text-wrap-style:pretty;{style}}}
              </style><body><p>{text}</p></body>"#
    );
    CHECK_WIDTHS.set(Some((0, 0)));
    crate::render_html(&html, &dir, &options).unwrap();
    CHECK_WIDTHS.take()
}

/// 使用真实字体和实际候选。不能把含西文标点的长段全部退回逐行整形。
#[test]
fn line_widths_reuse_interior_punctuation_without_rounding_drift() {
    for (lang, style, passage, font, min_percent) in [
        (
            "en",
            "",
            "“I’ll take it,” said the office clerk. He can’t see the co‑author’s note — it’s still in the box. ",
            "NotoSerif",
            80,
        ),
        (
            "el",
            "word-break:break-all;letter-spacing:-.2px",
            "Latin <span>’Αoz</span> τη <span>’äο</span> τέλος. ",
            "NotoSerif",
            50,
        ),
        (
            "zh",
            "writing-mode:vertical-lr;height:235px;text-spacing-trim:trim-all",
            "抬头看，白云在天上随风而动。·小鸟向南飞。",
            "NotoSansSC",
            35,
        ),
        (
            "fr",
            "letter-spacing:0.075px",
            "« Voici l’été », dit l’élève. Il s’arrête à côté du café — un après-midi à l’ombre. ",
            "NotoSerif",
            80,
        ),
        (
            "de",
            "font-size:17.25px",
            "„Schöne Grüße“, ruft die Ärztin. Für diese Straße gibt’s heute keine Pläne mehr. ",
            "NotoSerif",
            80,
        ),
        (
            "fr",
            "word-spacing:0.2px",
            "Les fêtes d’été, la fête d’hiver et leurs chansons. ",
            "NotoSerif",
            80,
        ),
        (
            "el",
            "",
            "Τα παιδιά παίζουν μαζί και διαβάζουν ένα βιβλίο. ",
            "NotoSerif",
            80,
        ),
        (
            "ru",
            "",
            "Подходит поезд. «Пора!» — напомнил проводник. ",
            "NotoSerif",
            80,
        ),
        (
            "ja",
            "text-spacing-trim:trim-start",
            "「朝の空は青い。」『今日は晴れ』と書いた。",
            "NotoSansJP",
            45,
        ),
        (
            "zh",
            "text-spacing-trim:space-all",
            "“春天”，有人说。『花开了』，他又说。甲A和B乙。",
            "NotoSansSC",
            45,
        ),
        (
            "ko",
            "font-variant:small-caps;word-break:break-all;letter-spacing:1.25px",
            "ßｰ 책ｰ! 헤어지다. äｰ Ω습, 오래된 책을 읽고. ",
            "NotoSansKR",
            60,
        ),
        (
            "ko",
            "word-break:break-all",
            "한글과 English 단어를 섞어 쓴다. ‘구절’을 다시 읽는다. ",
            "NotoSansKR",
            45,
        ),
        (
            "ja",
            "writing-mode:vertical-rl;height:330px;text-spacing-trim:trim-start",
            "「あかい。」『青い』。山々の向こうに、青い岩があります。",
            "NotoSansJP",
            35,
        ),
        (
            "zh",
            "writing-mode:vertical-lr;height:264px;",
            "“春天”，有人说。『花开了』，他又说。甲A和B乙。",
            "NotoSansSC",
            20,
        ),
        (
            "fr",
            "",
            "«\u{202f}Il faut\u{202f}», dit-elle, «\u{202f}tout faire\u{202f}!\u{202f}» La forêt est pleine de sons. ",
            "NotoSerif",
            80,
        ),
        (
            "en",
            "overflow-wrap:anywhere;word-break:break-all",
            "o<span>ffi</span>ce, e&#x301;tude, an o<b>ffi</b>cial’s rôle. ",
            "NotoSerif",
            32,
        ),
        (
            "ja",
            "text-spacing-trim:trim-all",
            "全角１２３は、漢字（横組）と「句読点」を含む…［１］。",
            "NotoSansJP",
            45,
        ),
        (
            "zh",
            "text-spacing-trim:trim-start",
            "吴·林说：“你看，这是谁？”她道：‘老李。’新年！",
            "NotoSansSC",
            45,
        ),
        (
            "ja",
            "writing-mode:vertical-rl;height:311px;font-size:18.3px;letter-spacing:0.17px",
            "この本は、昨日読んだ本と違うものです。東京駅で買いました。",
            "NotoSansJP",
            60,
        ),
        (
            "ja",
            "line-break:strict",
            "前文<ruby>東京<rt>とうきょう</rt></ruby>の駅に着いた。『朝』に読む本。",
            "NotoSansJP",
            30,
        ),
        (
            "zh",
            "text-autospace:normal",
            "甲<span>AB</span><i>乙</i>丙丁<span>CD</span><b>戊</b>字间。 人们说，气候温和，风景清新。",
            "NotoSansSC",
            15,
        ),
        (
            "en",
            "font-variant:small-caps;font-size:17.9px",
            "A Short Experimental Phrase — it's the New York office. ",
            "NotoSerif",
            60,
        ),
        (
            "en",
            "writing-mode:vertical-rl;height:300px;font-size:17px",
            "Reading in Paris — A story in the late summer. ",
            "NotoSerif",
            55,
        ),
    ] {
        let Some((count, hits)) = measure(lang, style, &passage.repeat(4), &[font]) else {
            return;
        };
        assert!(count > 40 && hits * 100 >= count * min_percent, "{lang} {hits}/{count}");
    }
}

/// 符号和表情自成字素簇，整形边界与汉字同样明确。把同一段里的符号换成汉字，
/// 作为复用比例的对照，不用墙钟时间。
#[test]
fn symbols_and_emoji_reuse_prefix_widths_like_ideographs() {
    let hit_rate = |css: &str, symbol: &str| {
        let passage = format!("漢字仮名交じり文{symbol}漢字仮名交、").repeat(6);
        measure("ja", css, &passage, &["NotoSansJP", "NotoColorEmoji"])
            .map(|(count, hits)| (count, hits, hits as f64 / count as f64))
    };
    for css in ["", "writing-mode:vertical-rl;height:300px"] {
        let Some((count, _, reference)) = hit_rate(css, "漢") else {
            return;
        };
        assert!(count > 40, "{css} {count}");
        for symbol in [
            "★",
            "→",
            "−",
            "±",
            "℃",
            "①",
            "㊗",
            "€",
            "😀",
            "❤\u{fe0f}",
            "👍🏽",
            "👩\u{200d}🚒",
            "🇯🇵",
            "1\u{fe0f}\u{20e3}",
            "🏴\u{e0067}\u{e0062}\u{e0065}\u{e006e}\u{e0067}\u{e007f}",
        ] {
            let (count, hits, rate) = hit_rate(css, symbol).unwrap();
            assert!(
                count > 40 && rate >= reference - 0.1,
                "{css} {symbol} {hits}/{count} 汉字 {reference}"
            );
        }
    }
}

/// 整个子段没有强字符也没有字母时，任意截取都推断出同一文字系统，全部候选均可复用。
#[test]
fn runs_without_any_script_evidence_reuse_every_candidate() {
    for (symbol, font) in [
        ("❤", "NotoEmoji"),
        ("😀", "NotoColorEmoji"),
        ("👩\u{200d}🚒", "NotoColorEmoji"),
        ("★ ", "NotoSansJP"),
        ("− → ", "NotoSansJP"),
    ] {
        let Some((count, hits)) = measure("ja", "", &symbol.repeat(120), &[font]) else {
            return;
        };
        assert!(count > 40, "{symbol} {count}");
        assert_eq!(hits, count, "{symbol}");
    }
}

/// 后面出现强字符时，段首的符号从它取得文字系统。这类区间的宽度仍须与直接整形相等。
#[test]
fn leading_symbols_that_borrow_a_later_script_stay_exact() {
    for (lang, text) in [
        ("ja", format!("{}abc", "★ → ".repeat(40))),
        (
            "ko",
            format!("{}ー{}漢", "★ ".repeat(30), "① → ".repeat(20)),
        ),
        (
            "en",
            format!("漢<span>{}</span>あ{}", "★ − ".repeat(20), "😀".repeat(30)),
        ),
    ] {
        for css in [
            "",
            "font-variant:small-caps",
            "writing-mode:vertical-rl;height:300px",
        ] {
            let Some((count, _)) = measure(lang, css, &text, &["NotoSansJP", "NotoColorEmoji"])
            else {
                return;
            };
            assert!(count > 40, "{lang} {css} {count}");
        }
    }
}
