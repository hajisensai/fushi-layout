//! CSS Containment 2 §2：html 或 body 上有任何包含时，body 的书写模式、方向、溢出与画布背景不再向视口传播。
use fl_engine::dom::DomTree;
use fl_engine::frame::Command;
use fl_engine::paged::{PageOptions, PageSide};
use fl_engine::pipeline::{render_frame, Axes};
use fl_engine::style::{MatrixInjection, WritingMode};
use fl_engine::{rasterize, render_html, render_html_paged, RenderOptions};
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

#[test]
fn first_page_side_ignores_body_flow_under_containment() {
    let page_css = "@page:left{margin:0 0 0 30px} @page:right{margin:0 10px 0 0}";
    let run = |css: &str| {
        let html = page(
            &format!("{page_css} {css}"),
            r#"<p style="block-size:20px"></p>"#,
        );
        let out =
            render_html_paged(&html, Path::new("."), &options(), &PageOptions::default()).unwrap();
        let first = &out.pages[0];
        let p = out.output.layout_dump.root.children[1].children[0].rect;
        (
            first.side,
            first.page_area.x,
            first.page_area.width,
            p.x,
            p.width,
        )
    };

    // 无包含时，body 的 direction:rtl 传播到视口，首页为 :left（左边距 30，可用宽 90）。
    assert_eq!(
        run("body{direction:rtl}"),
        (PageSide::Left, 30., 90., 30., 90.)
    );
    // 无包含时，body 的 vertical-rl 传播到视口，首页同样为 :left（内容从右缘 30+90=120 往左排）。
    assert_eq!(
        run("body{writing-mode:vertical-rl}"),
        (PageSide::Left, 30., 90., 100., 20.)
    );

    // 有任意包含时，body 的方向和书写模式不再传播，首页按根的横排 ltr 取 :right（右边距 10，可用宽 110）。
    for css in CONTAINED.iter().copied().chain([
        "html{contain:size}",
        "body{contain:inline-size}",
        "body{container-type:inline-size}",
    ]) {
        assert_eq!(
            run(&format!("body{{direction:rtl}} {css}")),
            (PageSide::Right, 0., 110., 0., 110.),
            "direction:rtl with {css}"
        );
        assert_eq!(
            run(&format!("body{{writing-mode:vertical-rl}} {css}")),
            (PageSide::Right, 0., 110., 0., 20.),
            "vertical-rl with {css}"
        );
    }

    // 反之，根自身为 rtl 或 vertical-rl 时，包含只阻断 body 覆盖根，首页仍保持 :left。
    for root_css in ["html{direction:rtl}", "html{writing-mode:vertical-rl}"] {
        for css in ["html{contain:style}", "body{contain:style}"] {
            let (side, area_x, area_w, _, _) = run(&format!(
                "{root_css} body{{direction:ltr;writing-mode:horizontal-tb}} {css}"
            ));
            assert_eq!(
                (side, area_x, area_w),
                (PageSide::Left, 30., 90.),
                "{root_css} {css}"
            );
        }
    }
}

fn pixel(pm: &tiny_skia::Pixmap, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * pm.width() + x) * 4) as usize;
    [
        pm.data()[i],
        pm.data()[i + 1],
        pm.data()[i + 2],
        pm.data()[i + 3],
    ]
}

#[test]
fn body_background_color_does_not_propagate_to_canvas_under_containment() {
    let red = [220, 40, 20, 255];
    let green = [10, 180, 30, 255];
    let white = [255, 255, 255, 255];
    let render = |css: &str| {
        let html = format!(
            "<!doctype html><style>body{{margin:10px;height:20px;background:rgb(220,40,20)}} {css}</style><body></body>"
        );
        let (_, fonts, frame) = render_frame(
            DomTree::parse(&html),
            Path::new("."),
            &options(),
            &Axes::default(),
        )
        .unwrap();
        let pm = rasterize(&frame, &fonts).unwrap();
        (frame, pm)
    };

    // 无包含时，body 背景色传播到整张画布，body 自身不再重复绘制。
    let (frame, pm) = render("");
    assert_eq!(pixel(&pm, 2, 2), red);
    assert_eq!(pixel(&pm, 20, 20), red);
    let red_boxes: Vec<_> = frame
        .commands
        .iter()
        .filter_map(|c| match c {
            Command::Box {
                rect,
                widths: None,
                color,
                ..
            } if *color == red => Some(*rect),
            _ => None,
        })
        .collect();
    assert_eq!(red_boxes.len(), 1, "{red_boxes:?}");
    assert_eq!(
        (
            red_boxes[0].x,
            red_boxes[0].y,
            red_boxes[0].width,
            red_boxes[0].height
        ),
        (0., 0., 120., 100.)
    );

    // 根或 body 有任意包含时，画布不取 body 背景，body 仅在自身边框盒内绘制背景。
    for css in CONTAINED.iter().copied().chain([
        "html{contain:size}",
        "body{contain:size}",
        "body{contain:inline-size}",
        "body{content-visibility:hidden}",
        "body{container-type:inline-size}",
    ]) {
        let (frame, pm) = render(css);
        assert_eq!(pixel(&pm, 2, 2), white, "canvas outside body for {css}");
        assert_eq!(pixel(&pm, 20, 20), red, "inside body for {css}");
        let red_boxes: Vec<_> = frame
            .commands
            .iter()
            .filter_map(|c| match c {
                Command::Box {
                    rect,
                    widths: None,
                    color,
                    ..
                } if *color == red => Some(*rect),
                _ => None,
            })
            .collect();
        assert_eq!(red_boxes.len(), 1, "{css}: {red_boxes:?}");
        assert_eq!(
            (
                red_boxes[0].x,
                red_boxes[0].y,
                red_boxes[0].width,
                red_boxes[0].height
            ),
            (10., 10., 100., 20.),
            "{css}"
        );
    }

    // 根元素自身的背景不受包含影响，仍作为画布背景绘制。
    let (_, pm) = render("html{contain:paint;background:rgb(10,180,30)}");
    assert_eq!(pixel(&pm, 2, 2), green);
    assert_eq!(pixel(&pm, 20, 20), red);

    // 根透明且为深色配色时，被包含阻断的 body 背景不能覆盖画布深色底色。
    let (_, pm) = render("html{color-scheme:dark;contain:style}");
    assert_eq!(pixel(&pm, 2, 2), [18, 18, 18, 255]);
    assert_eq!(pixel(&pm, 20, 20), red);
}

#[test]
fn body_background_image_does_not_propagate_to_canvas_under_containment() {
    let blue = [0, 0, 255, 255];
    let white = [255, 255, 255, 255];
    let render = |css: &str| {
        let html = format!(
            "<!doctype html><style>body{{margin:10px;height:20px;background:linear-gradient(rgb(0,0,255),rgb(0,0,255))}} {css}</style><body></body>"
        );
        let (_, fonts, frame) = render_frame(
            DomTree::parse(&html),
            Path::new("."),
            &options(),
            &Axes::default(),
        )
        .unwrap();
        rasterize(&frame, &fonts).unwrap()
    };

    // 无包含时，body 背景渐变铺满整张画布。
    let pm = render("");
    assert_eq!(pixel(&pm, 2, 2), blue);
    assert_eq!(pixel(&pm, 20, 20), blue);

    // 根或 body 有包含时，渐变只绘制在 body 自身区域，不铺满画布。
    for css in CONTAINED {
        let pm = render(css);
        assert_eq!(pixel(&pm, 2, 2), white, "canvas outside body for {css}");
        assert_eq!(pixel(&pm, 20, 20), blue, "inside body for {css}");
    }
}
