//! CSS Containment 2 §2：html 或 body 上有任何包含时，body 的书写模式、方向不再向视口传播。
use fl_engine::paged::PageOptions;
use fl_engine::style::{MatrixInjection, WritingMode};
use fl_engine::{render_html, render_html_paged, RenderOptions};
use std::path::Path;

fn options() -> RenderOptions {
    RenderOptions {
        case_id: "unit/viewport-containment.html".into(),
        viewport_width: 120.,
        viewport_height: 100.,
        device_pixel_ratio: 1.,
        font_size_px: 16.,
        line_height: "normal".into(),
        matrix_injection: MatrixInjection::None,
        hyphen_data_dir: None,
        resource_root: Some(env!("CARGO_MANIFEST_DIR").into()),
    }
}

/// `html` / `body` 各自建立包含的写法。`content-visibility: auto` 隐含布局与绘制包含。
const CONTAINED: [&str; 7] = [
    "html{contain:layout}",
    "html{contain:style}",
    "html{contain:paint}",
    "body{contain:layout}",
    "body{contain:style}",
    "body{contain:paint}",
    "body{content-visibility:auto}",
];

fn page(css: &str, body: &str) -> String {
    format!("<!doctype html><style>body{{margin:0}} p{{margin:0}} {css}</style><body>{body}</body>")
}

#[test]
fn body_writing_mode_reaches_the_viewport_only_without_containment() {
    for (mode, expected) in [
        ("vertical-rl", WritingMode::VerticalRl),
        ("vertical-lr", WritingMode::VerticalLr),
    ] {
        let run = |css: &str| {
            let html = page(
                &format!("body{{writing-mode:{mode}}} {css}"),
                r#"<p style="block-size:30px"></p>"#,
            );
            let out = render_html(&html, Path::new("."), &options()).unwrap();
            let p = out.layout_dump.root.children[1].children[0].rect;
            (
                out.script_geometry.principal_writing_mode,
                (p.x, p.y, p.width, p.height),
            )
        };
        // 传播时根盒与视口同为竖排，rl 的首个块贴视口右缘：120 − 30 = 90。
        let x = if mode == "vertical-rl" { 90. } else { 0. };
        assert_eq!(run(""), (expected, (x, 0., 30., 100.)), "{mode}");
        for css in CONTAINED {
            // 被阻断时视口是横排，body 是横排根里的正交块：块尺寸只有内容的 30px，从左缘起排。
            let (principal, p) = run(css);
            assert_eq!(principal, WritingMode::HorizontalTb, "{mode} {css}");
            assert_eq!((p.0, p.2), (0., 30.), "{mode} {css}");
        }
    }
}

#[test]
fn root_writing_mode_is_kept_when_body_propagation_is_blocked() {
    for (mode, expected) in [
        ("vertical-rl", WritingMode::VerticalRl),
        ("vertical-lr", WritingMode::VerticalLr),
    ] {
        for css in ["html{contain:layout}", "body{contain:layout}"] {
            let html = page(
                &format!("html{{writing-mode:{mode}}} body{{writing-mode:horizontal-tb}} {css}"),
                "<p></p>",
            );
            let out = render_html(&html, Path::new("."), &options()).unwrap();
            assert_eq!(out.script_geometry.principal_writing_mode, expected);
        }
    }
}

#[test]
fn page_progression_follows_the_propagated_direction_only_without_containment() {
    let second_page = |css: &str| {
        let html = page(
            &format!("body{{direction:rtl}} {css}"),
            r#"<p style="height:80px"></p><p style="height:80px"></p>"#,
        );
        let out =
            render_html_paged(&html, Path::new("."), &options(), &PageOptions::default()).unwrap();
        assert_eq!(out.pages.len(), 2, "{css}");
        out.pages[1].page_box.x
    };
    // 从右向左的文档，下一页在左侧；页宽 120。
    assert_eq!(second_page(""), -120.);
    for css in ["html{contain:style}", "body{contain:style}"] {
        assert_eq!(second_page(css), 120., "{css}");
    }
}
