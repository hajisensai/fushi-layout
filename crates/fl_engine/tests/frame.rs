//! 直接从排版输出验证绘制协议。无需系统字体或浏览器。
use fl_engine::{
    dom::DomTree,
    frame::{Command, Frame, SCHEMA},
    local_resource::ResourceRoot,
    paged::PageOptions,
    pipeline::{render_frame, render_host_pages, Axes},
    style::{MatrixInjection, Pointers},
    RenderOptions,
};
use std::path::Path;

fn options() -> RenderOptions {
    RenderOptions {
        case_id: "probe.html".into(),
        viewport_width: 360.,
        viewport_height: 640.,
        device_pixel_ratio: 2.,
        font_size_px: 14.,
        line_height: "1.5".into(),
        matrix_injection: MatrixInjection::Layer,
        hyphen_data_dir: None,
        resource_root: Some(std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../.."
        ))),
    }
}

#[test]
fn native_page_and_continuous_paper_fill_the_rounded_pixel_grid() {
    // 视口与书写轴保持原值。检查整幅 RGBA，包括四角、画布与正文同色边界以及翻页往返。
    for (width, height, dpr, margin) in [
        (342., 476., 2.75, 28),
        (41.25, 49.5, 1.5, 4),
        (41., 49., 1.5, 4),
        (42., 47., 1.25, 4),
        (43., 46., 2.625, 4),
    ] {
        let opts = RenderOptions {
            viewport_width: width,
            viewport_height: height,
            device_pixel_ratio: dpr,
            ..options()
        };
        for (writing_mode, theme, paper, rgba) in [
            ("horizontal-tb", "dark", "#121212", [18, 18, 18, 255]),
            ("vertical-rl", "light", "#fffdf5", [255, 253, 245, 255]),
            ("vertical-lr", "sepia", "#f4ecd8", [244, 236, 216, 255]),
        ] {
            let html = format!(
                r#"<!doctype html><html data-fl-flow="neutral">
                <style>@page{{margin:{margin}px}}html,body{{background:{paper};color:#eaeaea}}
                body{{margin:0}}div{{block-size:2px}}div+div{{break-before:page}}</style>
                <body><div></div><div></div></body></html>"#
            );
            let axes = Axes {
                writing_mode,
                theme,
                scale: 1.,
            };
            let check = |frame: &Frame, fonts: &fl_engine::fonts::FontRegistry, kind: &str| {
                assert_eq!(frame.viewport, [width, height]);
                let pm = fl_engine::rasterize(frame, fonts).unwrap();
                let (w, h) = (pm.width(), pm.height());
                assert_eq!(
                    [w, h],
                    [(width * dpr).round() as u32, (height * dpr).round() as u32]
                );
                if let Some((at, pixel)) = pm
                    .data()
                    .chunks_exact(4)
                    .enumerate()
                    .find(|(_, p)| *p != rgba)
                {
                    panic!("{kind} {writing_mode} {paper} DPR={dpr} {w}×{h} ({}, {}) {pixel:?} != {rgba:?}",
                         at % w as usize, at / w as usize);
                }
            };
            let (_, fonts, frame) =
                render_frame(DomTree::parse(&html), Path::new("."), &opts, &axes).unwrap();
            check(&frame, &fonts, "连续流");
            let mut pages = render_host_pages(
                DomTree::parse_document(&html),
                Path::new("."),
                &opts,
                &axes,
                ResourceRoot::new(Path::new(".")),
                Pointers::NONE,
                &PageOptions::default(),
            )
            .unwrap();
            assert_eq!(pages.paint.pages().len(), 2);
            for page in [0, 1, 0] {
                let (frame, fonts) = pages.paint.page_frame(page).unwrap();
                check(frame, fonts, if page == 0 { "分页0" } else { "分页1" });
            }
        }
    }
}

/// 只有纯色画布前缀需要跟随实际位图尺寸。页盒变化不能挪动其后的变换或重排资源。
#[test]
fn canvas_layers_keep_their_color_and_order_on_different_sized_pages() {
    let opts = RenderOptions {
        viewport_width: 45.,
        viewport_height: 39.,
        device_pixel_ratio: 1.5,
        ..options()
    };
    for (scheme, background, layers) in [
        ("light", "transparent", 0),
        ("dark", "transparent", 1),
        ("light", "rgba(20,90,34,.5)", 1),
        ("dark", "rgba(20,90,34,.5)", 2),
    ] {
        let html = format!(
            r#"<!doctype html><html data-fl-theme="fixed">
            <style>@page{{margin:4px}} @page:first{{size:40px 38px}}
            html{{color-scheme:{scheme};background:{background}}}
            body{{margin:0}}div{{height:1px}}div+div{{break-before:page}}</style>
            <body><div></div><div></div></body></html>"#
        );
        let (_, fonts, continuous) = render_frame(
            DomTree::parse(&html),
            Path::new("."),
            &opts,
            &Axes::default(),
        )
        .unwrap();
        let reference = fl_engine::rasterize(&continuous, &fonts).unwrap();
        let expected = &reference.data()[0..4];
        assert!(reference.data().chunks_exact(4).all(|p| p == expected));
        if background == "transparent" {
            let c = if scheme == "dark" { 18 } else { 255 };
            assert_eq!(expected, [c, c, c, 255]);
        } else {
            assert!(expected[1] > expected[0] && expected[1] > expected[2]);
        }
        let mut pages = render_host_pages(
            DomTree::parse_document(&html),
            Path::new("."),
            &opts,
            &Axes::default(),
            ResourceRoot::new(Path::new(".")),
            Pointers::NONE,
            &PageOptions::new().with_page_gap(2.5),
        )
        .unwrap();
        assert_eq!(pages.paint.pages().len(), 2);
        for (page, size) in [(1, [45., 39.]), (0, [40., 38.]), (1, [45., 39.])] {
            let origin = pages.paint.pages()[page].page_box;
            let (frame, fonts) = pages.paint.page_frame(page).unwrap();
            assert_eq!(frame.viewport, size);
            assert!(
                matches!(frame.commands[layers], Command::PushTransform { matrix, layer:false }
                if matrix[2] == -origin.x && matrix[5] == -origin.y)
            );
            let pm = fl_engine::rasterize(frame, fonts).unwrap();
            assert!(
                pm.data().chunks_exact(4).all(|p| p == expected),
                "{page} {scheme} {background}"
            );
        }
    }
}

#[test]
fn paper_under_pictures_does_not_resize_or_reorder_the_image_layers() {
    let opts = RenderOptions {
        viewport_width: 43.,
        viewport_height: 41.,
        device_pixel_ratio: 1.5,
        ..options()
    };
    let html = format!(
        r#"<!doctype html><html data-fl-theme="fixed">
        <style>html{{background:url({PNG16X12}) 2px 2px no-repeat,
            linear-gradient(red,blue) 20px 2px / 16px 12px no-repeat #121212}}
        body{{margin:0;height:20px}}</style><body>"#
    );
    let (_, fonts, continuous) = render_frame(
        DomTree::parse(&html),
        Path::new("."),
        &opts,
        &Axes::default(),
    )
    .unwrap();
    let mut pages = render_host_pages(
        DomTree::parse_document(&html),
        Path::new("."),
        &opts,
        &Axes::default(),
        ResourceRoot::new(Path::new(".")),
        Pointers::NONE,
        &PageOptions::default(),
    )
    .unwrap();
    let (page, page_fonts) = pages.paint.page_frame(0).unwrap();
    assert_eq!(page.images, continuous.images);
    assert!(matches!(page.commands[1], Command::PushTransform { .. }));
    assert_eq!(
        &page.commands[2..page.commands.len() - 1],
        &continuous.commands[1..]
    );
    assert!(
        matches!(&continuous.commands[1..], [Command::Image{..}, Command::ImageRect {rect, ..}]
        if (rect.x, rect.y, rect.width, rect.height) == (2., 2., 16., 12.))
    );
    let actual = fl_engine::rasterize(page, page_fonts).unwrap();
    let reference = fl_engine::rasterize(&continuous, &fonts).unwrap();
    assert!(actual.data() == reference.data());
    let pixel = |x: u32, y: u32| actual.pixel(x, y).unwrap();
    assert_ne!(pixel(12, 10), pixel(64, 61));
    assert!(pixel(40, 5).red() > pixel(40, 5).blue());
    assert!(pixel(40, 18).red() < pixel(40, 18).blue());
    assert!((0..actual.height()).all(|y| pixel(64, y).red() == 18));
    assert!((0..actual.width()).all(|x| pixel(x, 61).red() == 18));
}

#[test]
fn opaque_css_boxes_do_not_leak_underpaint_at_fractional_dpr() {
    use fl_engine::glyph_metrics::{with_backend, GlyphMetricsBackend};

    // 相同的可见色块分别由单层、两层完全重合的背景、以及带实心边框的背景产生。
    // 上下左右四边都必须遮住底色，且不改变布局坐标。
    for dpr in [1.25, 1.5, 1.75, 2.] {
        let opts = RenderOptions {
            viewport_width: 48.,
            viewport_height: 48.,
            device_pixel_ratio: dpr,
            ..options()
        };
        let paint = |css: &str| {
            let html = format!(
                "<!doctype html><style>body{{margin:0}}div{{position:absolute;\
                 top:15px;left:13px;width:16px;height:12px;background:#2468ac}}\
                 {css}</style><div></div>"
            );
            with_backend(GlyphMetricsBackend::Exact, || {
                let (output, fonts, frame) = render_frame(
                    DomTree::parse(&html),
                    Path::new("."),
                    &opts,
                    &Axes::default(),
                )
                .unwrap();
                let rect = output.layout_dump.root.children[1].children[0].rect;
                (rect, fl_engine::rasterize(&frame, &fonts).unwrap())
            })
        };
        let (rect, plain) = paint("");
        assert_eq!(
            (rect.x, rect.y, rect.width, rect.height),
            (13., 15., 16., 12.)
        );
        for css in [
            "div::after{content:'';position:absolute;inset:0;background:#2468ac}div{background:#f00}",
            "div{top:3px;border-top:12px solid white}",
            "div{left:1px;border-left:12px solid white}",
        ] {
            let (_, actual) = paint(css);
            let differences = actual.pixels().iter().zip(plain.pixels()).filter(|(a,b)| a != b).count();
            assert_eq!(differences, 0, "dpr={dpr} {css}");
        }
        let colored = plain
            .pixels()
            .iter()
            .filter(|p| p.red() == 0x24 && p.green() == 0x68 && p.blue() == 0xac)
            .count();
        assert_eq!(colored, (16. * 12. * dpr * dpr) as usize);
    }
}

#[test]
fn shared_device_edges_match_one_solid_box_for_even_and_odd_lengths() {
    use fl_engine::glyph_metrics::{with_backend, GlyphMetricsBackend};

    for dpr in [1.25, 1.5, 1.75, 2.25] {
        let opts = RenderOptions {
            viewport_width: 32.,
            viewport_height: 32.,
            device_pixel_ratio: dpr,
            ..options()
        };
        let paint = |content: &str| {
            let html = format!(
                "<!doctype html><style>body{{margin:0}}div{{position:absolute;\
                left:0;top:0;width:15px;height:15px;background:black}}</style>{content}"
            );
            with_backend(GlyphMetricsBackend::Exact, || {
                let (_, fonts, frame) = render_frame(
                    DomTree::parse(&html),
                    Path::new("."),
                    &opts,
                    &Axes::default(),
                )
                .unwrap();
                fl_engine::rasterize(&frame, &fonts).unwrap()
            })
        };
        let expected = paint("<div></div>");
        for first in [7, 8] {
            let second = 15 - first;
            for (start, size) in [("left", "width"), ("top", "height")] {
                let actual = paint(&format!(
                    "<div style='{size}:{first}px'></div><div style='{start}:{first}px;{size}:{second}px'></div>"
                ));
                let different = expected
                    .pixels()
                    .iter()
                    .zip(actual.pixels())
                    .filter(|(a, b)| a != b)
                    .count();
                assert_eq!(different, 0, "dpr={dpr} {size}={first}+{second}");
            }
        }
        // 外框落在整 CSS 像素，内沿却在分数设备像素。裁剪与内外边须取同一条线。
        let simple = paint("<div style='width:16px;height:16px'></div>");
        let nested = paint("<div style='box-sizing:border-box;width:16px;height:16px;border:1px solid black;overflow:hidden;background:red'><div style='width:100%;height:100%'></div></div>");
        let different = simple
            .pixels()
            .iter()
            .zip(nested.pixels())
            .filter(|(a, b)| a != b)
            .count();
        assert_eq!(different, 0, "dpr={dpr} 边框和裁剪不同步");
    }
}

#[test]
fn fractional_svg_uses_the_image_viewport_even_without_a_transform_group() {
    use fl_engine::glyph_metrics::{with_backend, GlyphMetricsBackend};

    with_backend(GlyphMetricsBackend::Exact, || {
        for dpr in [1.25, 1.5, 2.75] {
            let opts = RenderOptions {
                viewport_width: 64.,
                viewport_height: 64.,
                device_pixel_ratio: dpr,
                ..options()
            };
            let paint = |transform: &str| {
                let html = format!(
                    "<!doctype html><style>body{{margin:0}}img{{position:absolute;left:37px;top:35px;width:12px;height:12px;transform:{transform}}}</style>\
                     <img src='data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22%20viewBox=%220%200%2012%2012%22%3E%3Cpath%20d=%22M2%201H9V11H2Z%22%20fill=%22%232769a4%22/%3E%3C/svg%3E'>"
                );
                let (_, fonts, frame) = render_frame(
                    DomTree::parse(&html),
                    Path::new("."),
                    &opts,
                    &Axes::default(),
                )
                .unwrap();
                let image = fl_engine::rasterize(&frame, &fonts).unwrap();
                (frame, image)
            };
            let (frame, plain) = paint("none");
            // 图像与相邻的背景、边框取同一套设备格线，四边都在整数设备像素上，边缘没有部分覆盖。
            let image = frame
                .commands
                .iter()
                .find_map(|cmd| match cmd {
                    Command::Image { rect, .. } => Some(*rect),
                    _ => None,
                })
                .unwrap();
            for (actual, css) in [
                (image.x, 37.),
                (image.y, 35.),
                (image.x + image.width, 49.),
                (image.y + image.height, 47.),
            ] {
                let expected = f64::floor(css * dpr + 0.5);
                assert!((actual * dpr - expected).abs() < 1e-9, "{actual} DPR {dpr}");
            }
            // 平移后边界落在设备像素之间，仍须有同框的内部裁剪。
            let (shifted, _) = paint("translate(.3px,.3px)");
            let (clip,image) = shifted.commands.windows(3).find_map(|cmd|match cmd {
                [Command::Push{clip:Some(c),..},Command::Image{rect,..},Command::Pop]=>Some((c.rect,*rect)),
                _=>None,
            }).expect("小数设备边界必须有同框的内部裁剪");
            assert_eq!(clip, image);
            assert!(plain
                .pixels()
                .iter()
                .any(|p| p.blue() == 0xa4 && p.red() == 0x27));
            let (_, group) = paint("matrix(1,0,0,1,0,0)");
            assert!(
                plain.data() == group.data(),
                "恒等变换改变了 SVG 像素，DPR {dpr}"
            );
        }
    });
}

#[test]
fn axes_are_applied_before_author_css() {
    let axes = Axes {
        writing_mode: "vertical-rl",
        theme: "sepia",
        scale: 1.25,
    };
    let html = r#"<html data-fl-flow="neutral"><style>body{margin:0}div{inline-size:2rem;block-size:1rem;background:var(--fl-accent)}</style><body><div></div>"#;
    let (out, _, frame) =
        render_frame(DomTree::parse(html), Path::new("."), &options(), &axes).unwrap();
    assert_eq!(
        out.layout_dump.meta.variant,
        "w360-h640-dpr2-f14-lh1.5-vrl-sepia-s1.25"
    );
    assert_eq!(frame.schema, SCHEMA);
    assert!(matches!(
        frame.commands.first(),
        Some(Command::Box {
            color: [244, 236, 216, 255],
            ..
        })
    ));
    // Chrome 158：布局保留半像素，背景两端分别在 CSS 像素上对齐。
    let geometry = &out.layout_dump.root.children[1].children[0].rect;
    assert_eq!(
        (geometry.x, geometry.width, geometry.height),
        (342.5, 17.5, 35.)
    );
    assert!(frame.commands.iter().any(|cmd| matches!(
        cmd,Command::Box{color:[122,75,30,255],rect,..}
        if (rect.x,rect.width,rect.height)==(343.,17.,35.)
    )));
    for bad in [
        Axes {
            scale: 0.,
            ..Axes::default()
        },
        Axes {
            theme: "unknown",
            ..Axes::default()
        },
        Axes {
            writing_mode: "invalid",
            ..Axes::default()
        },
    ] {
        assert!(render_frame(DomTree::parse(html), Path::new("."), &options(), &bad).is_err());
    }
}

#[test]
fn frame_font_identity_and_balanced_layers() {
    let html = r#"<style>
        @font-face{font-family:Probe;src:url(assets/ahem.woff)}
        body{font-family:Probe;margin:0}
        section{opacity:.5;border-radius:8px;overflow:hidden;width:96px;height:96px;background:red}
        div{transform:scale(1.5,2);transform-origin:0 0}
        </style><section><div>XXX</div></section>"#;
    let (out, fonts, frame) = render_frame(
        DomTree::parse(html),
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus"),
        &options(),
        &Axes::default(),
    )
    .unwrap();
    let encoded = serde_json::to_vec(&frame).unwrap();
    assert_eq!(serde_json::from_slice::<Frame>(&encoded).unwrap(), frame);
    assert_eq!(frame.fonts.len(), 1);
    let key = &frame.fonts[0];
    let font = fonts.get(&key.family).unwrap();
    assert!(key.verify(font));
    let mut bad = key.clone();
    bad.face_index += 1;
    assert!(!bad.verify(font));
    bad = key.clone();
    bad.sha256.clear();
    assert!(!bad.verify(font));
    let mut depth = 0;
    let mut glyphs = 0;
    for cmd in frame.commands {
        match cmd {
            Command::Push { .. } => depth += 1,
            Command::Pop => {
                assert!(depth > 0);
                depth -= 1;
            }
            Command::GlyphRun {
                font,
                glyphs: run,
                linear,
                ..
            } => {
                assert_eq!(depth, 2);
                assert_eq!(font, 0);
                assert_eq!(linear, [1.5, 0., 0., 2.]);
                glyphs += run.len();
            }
            _ => {}
        }
    }
    assert_eq!(depth, 0);
    assert_eq!(glyphs, 3);
    assert!(!out.display_list.items.is_empty());
}

#[test]
fn text_follows_anonymous_block_after_collapsing_margins() {
    let html = r#"<style>@font-face{font-family:Probe;src:url(assets/ahem.woff)}
        body{font-family:Probe;margin:0}p{margin:40px 0}</style><div>X<p>X</p>X</div>"#;
    let (_, _, frame) = render_frame(
        DomTree::parse(html),
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus"),
        &options(),
        &Axes::default(),
    )
    .unwrap();
    let y: Vec<_> = frame
        .commands
        .iter()
        .filter_map(|cmd| match cmd {
            Command::GlyphRun { glyphs, .. } => Some(glyphs[0].y),
            _ => None,
        })
        .collect();
    assert_eq!(y.len(), 3);
    assert_eq!(y[1] - y[0], 61.);
    assert_eq!(y[2] - y[1], 61.);
}

#[test]
fn rejects_invalid_matrix_before_injection() {
    let mut opts = options();
    for value in ["0", "-1", "1e6", "10px; color:red", "NaN", "1.2.3"] {
        opts.line_height = value.into();
        assert!(
            fl_engine::pipeline::render("<p>x", Path::new("."), &opts, &Axes::default()).is_err()
        );
    }
}

// 渐变随元素定位、按视口裁剪。覆盖背景简写清空图像及保留独立背景色声明。
#[test]
fn gradient_is_clipped_to_viewport_without_rescaling() {
    let html = r#"<!doctype html><style>body{margin:0}
        div{width:200px;height:20px;margin-left:-100px;background:linear-gradient(to right,black,white)}
        .plain{background:green}</style><div></div><div class="plain"></div>"#;
    let (_, _, frame) = render_frame(
        DomTree::parse(html),
        Path::new("."),
        &options(),
        &Axes::default(),
    )
    .unwrap();
    assert_eq!(frame.images.len(), 1);
    let image = fl_engine::images::Image::from_data_url(&frame.images[0])
        .unwrap()
        .rasterize(200, 40)
        .unwrap();
    let bytes = image.data();
    assert!((126..=130).contains(&bytes[0]));
    assert!(bytes[199 * 4] >= 254);
    assert!(frame.commands.iter().any(|cmd| matches!(
        cmd,
        Command::Box {
            color: [0, 128, 0, 255],
            ..
        }
    )));
}

#[test]
fn large_gradient_tiles_keep_continuous_device_coordinates() {
    let mut opts = options();
    opts.viewport_width = 700.;
    opts.viewport_height = 600.;
    let (_,_,frame)=render_frame(DomTree::parse("<!doctype html><style>body{margin:0}div{height:600px;background-image:linear-gradient(black, white)}</style><div></div>"),Path::new("."),&opts,&Axes::default()).unwrap();
    let mut bottom = 0.;
    let mut last = 0;
    let mut tiles = 0;
    for cmd in frame.commands {
        let Command::Image { rect, resource } = cmd else {
            continue;
        };
        assert_eq!(rect.y, bottom);
        assert_eq!(rect.width, 700.);
        bottom += rect.height;
        let im = fl_engine::images::Image::from_data_url(&frame.images[resource])
            .unwrap()
            .rasterize(1400, (rect.height * 2.) as u32)
            .unwrap();
        let data = im.data();
        assert!(data[0].abs_diff(last) <= 1);
        last = data[data.len() - 4];
        tiles += 1;
    }
    assert!(tiles > 1);
    assert_eq!(bottom, 600.);
    assert!(last >= 254);
}

#[cfg(all(windows, feature = "windows-skia"))]
#[test]
fn isolated_scrolling_is_specific_to_the_native_frame() {
    use fl_engine::pipeline::render_parsed_frame_windows;
    let frame = |overflow: &str, dpr: f64, h: u32| {
        let html=format!("<!doctype html><style>body{{margin:0}} section{{overflow:{overflow};height:20px}} div{{height:{h}px}}</style><section><div></div></section>");
        let mut opts = options();
        opts.device_pixel_ratio = dpr;
        let dom = DomTree::parse_document(&html);
        let (out, _, native) =
            render_parsed_frame_windows(dom, Path::new("."), &opts, &Axes::default()).unwrap();
        let (expected, _, portable) = render_frame(
            DomTree::parse(&html),
            Path::new("."),
            &opts,
            &Axes::default(),
        )
        .unwrap();
        assert_eq!(out.layout_dump, expected.layout_dump);
        let isolated = |f: &Frame| {
            f.commands
                .iter()
                .any(|op| matches!(op,Command::Push{opacity,clip:None, .. } if *opacity==1.))
        };
        assert!(!isolated(&portable));
        isolated(&native)
    };
    assert!(frame("auto", 2., 40));
    assert!(!frame("hidden", 2., 40));
    assert!(!frame("auto", 2., 20));
    assert!(!frame("auto", 1., 40));
}

#[test]
fn positioned_box_paints_after_flow_siblings_even_when_it_comes_first() {
    let html = r#"<!doctype html><style>body{margin:0}div{width:50px;height:50px;background:blue}span{position:absolute;left:0;top:0;width:30px;height:30px;background:red}</style><span></span><div></div>"#;
    let (_, _, frame) = render_frame(
        DomTree::parse(html),
        Path::new("."),
        &options(),
        &Axes::default(),
    )
    .unwrap();
    let fills = frame
        .commands
        .iter()
        .filter_map(|item| match item {
            Command::Box {
                color,
                widths: None,
                ..
            } => Some(*color),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(fills.ends_with(&[[0, 0, 255, 255], [255, 0, 0, 255]]));
}

#[test]
fn z_index_orders_nested_positioned_items_and_keeps_normal_content() {
    let html = r#"<!doctype html><style>
        body{margin:0} section{position:relative;z-index:0;background:#010101}
        div{width:25px;height:25px}
        .abs{position:absolute;top:0;left:0}
        </style><section>
        <div class=abs style="z-index:2;background:#050505"></div>
        <article><div class=abs style="z-index:-1;background:#020202"></div></article>
        <div style="z-index:4;background:#030303"></div>
        <div class=abs style="background:#040404"></div>
        </section>"#;
    let (_, _, frame) = render_frame(
        DomTree::parse(html),
        Path::new("."),
        &options(),
        &Axes::default(),
    )
    .unwrap();
    let fills: Vec<_> = frame
        .commands
        .iter()
        .filter_map(|op| match op {
            Command::Box {
                color,
                widths: None,
                ..
            } if color[0] < 10 => Some(color[0]),
            _ => None,
        })
        .collect();
    assert_eq!(fills, [1, 2, 3, 4, 5]);
}

/// frame 端按 Blink `ComputeBleedAvoidance` 给背景盒写 `bleed`，按 cc 单次绘制折叠给 `push` 写 `fold`。
#[test]
fn bleed_avoidance_and_alpha_fold_are_decided_by_the_frame() {
    use fl_engine::frame::BoxBleed;
    let bleed_of = |css: &str| -> Option<BoxBleed> {
        let html = format!(
            "<style>body{{margin:0}}div{{width:20px;height:14px;border-radius:9px;background:red;{css}}}</style><div></div>"
        );
        let (_, _, frame) = render_frame(
            DomTree::parse(&html),
            Path::new("."),
            &options(),
            &Axes::default(),
        )
        .unwrap();
        frame.commands.iter().find_map(|c| match c {
            Command::Box {
                widths: None,
                color: [255, 0, 0, 255],
                bleed,
                ..
            } => Some(*bleed),
            _ => None,
        })?
    };
    assert_eq!(
        bleed_of("border:3px solid #000"),
        Some(BoxBleed::ShrinkBackground {
            widths: [3.; 4],
            fraction: 0.5,
        })
    );
    // 设备宽度不小于 3 的双线：内缩 1/6。
    assert_eq!(
        bleed_of("border:3px double #000"),
        Some(BoxBleed::ShrinkBackground {
            widths: [3.; 4],
            fraction: f64::from(1.0_f32 / 6.),
        })
    );
    // 半透明、hidden、点线的边不遮住背景边缘：图层裁剪，包住其后的边框命令。
    for css in [
        "border:3px solid rgba(0,0,255,.5)",
        "border:3px solid #000;border-right-style:hidden",
        "border:3px dotted #000",
    ] {
        assert!(
            matches!(bleed_of(css), Some(BoxBleed::ClipLayer { commands }) if commands > 0),
            "{css}"
        );
    }
    // 没有边框或没有圆角时不做渗色规避。
    assert_eq!(bleed_of(""), None);
    assert_eq!(bleed_of("border:3px solid #000;border-radius:0"), None);

    let html = "<style>body{margin:0}div{width:20px;height:14px;background:blue;opacity:.3}</style><div></div>";
    let (_, _, frame) = render_frame(
        DomTree::parse(html),
        Path::new("."),
        &options(),
        &Axes::default(),
    )
    .unwrap();
    assert!(frame.commands.iter().any(|c| matches!(
        c,
        Command::Push {
            opacity,
            fold: true,
            ..
        } if (*opacity - 0.3).abs() < 1e-6
    )));
    // 加法字段取缺省值时不写出。
    let json = serde_json::to_string(&frame).unwrap();
    assert!(!json.contains("\"bleed\"") && !json.contains("\"transformed\""));
}

/// 16×12 的 PNG（与回归语料 images-background-tiling 同一张）。
const PNG16X12: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAABAAAAAMCAYAAABr5z2BAAABiUlEQVR4nF3SPUgWUBQG4Ee4qTkUoSBoFEFE5JBDRA5Ki3wOETYV1NIQQTUJtQlCNBjRVEGDm0ENGUSDQVC0KBFiZPYNDv0JUYnk4M/nYBw7g3jhDuee956f933rnn7q2jhkSptOO12wps9P7easm7Hko5qqet/tsmSHYl6LcQeM6jCtaJ3BJVzDXrzHQ0ziB9bQkLkTOIWL6MU9RdNlXMcKhvAIf3EQx7E74yoeZP58NhxUrEeBGm5msgO3UMEebKAOi3iJ+5ud/8dDij/tGMEYjuA2uvAGz/AN+3AG57A/Jw58p+JLjPcWqzide47jBn7lhwm8zuKVxA1v/iuqy1hIoqJTnA9J4FncxQCe5HslcYFfUMw2oTnZjnHjHE3WY4UpfM043iUu8M2Kz8FyD17hObrRh8YtHMRawcHJXCdwke8JDubRj+lUIXa/mqPGh60qPE4VZlPKfsXvME2wOpiyRZHQOHxweJsP5jKOfNx6RS0KhALxEEYKp71IJ77b5sQrmT+WJN/xD/mlcPLJU1D3AAAAAElFTkSuQmCC";

fn image_commands(frame: &Frame) -> Vec<&Command> {
    frame
        .commands
        .iter()
        .filter(|c| matches!(c, Command::ImageRect { .. } | Command::ImagePattern { .. }))
        .collect()
}

// url 层与渐变层同一份列表值与几何：底层渐变先栅格化，上层 url 按 background-position 输出。
#[test]
fn url_and_gradient_layers_share_one_background_list() {
    let html = format!(
        r#"<!doctype html><style>body{{margin:0}}div{{width:40px;height:30px;
        background:url({PNG16X12}) no-repeat 5px 6px, linear-gradient(red, blue)}}</style><div></div>"#
    );
    let (_, _, frame) = render_frame(
        DomTree::parse(&html),
        Path::new("."),
        &options(),
        &Axes::default(),
    )
    .unwrap();
    let raster = frame
        .commands
        .iter()
        .position(|c| matches!(c, Command::Image { .. }))
        .expect("渐变层应栅格化为图片");
    let url = frame
        .commands
        .iter()
        .position(|c| matches!(c, Command::ImageRect { .. }))
        .expect("url 层应输出 image_rect");
    assert!(raster < url, "列表首项在最上层，渐变（末项）先画");
    assert!(matches!(
        &frame.commands[url],
        Command::ImageRect { rect, source: None, .. }
            if (rect.x, rect.y, rect.width, rect.height) == (5., 6., 16., 12.)
    ));
}

// CSS Backgrounds 3 §2.11.2：根透明时 body 的图片层传播到画布，铺满画布、按根元素的盒定位，
// body 自己的盒不再绘制。
#[test]
fn body_background_image_propagates_to_the_canvas() {
    let html = format!(
        r#"<!doctype html><style>body{{margin:10px;height:20px;background:url({PNG16X12}) 3px 0}}</style><body>"#
    );
    let (_, _, frame) = render_frame(
        DomTree::parse(&html),
        Path::new("."),
        &options(),
        &Axes::default(),
    )
    .unwrap();
    let images = image_commands(&frame);
    assert_eq!(images.len(), 1, "{images:?}");
    assert!(matches!(
        images[0],
        Command::ImagePattern { area, tile, .. }
            if (area.x, area.y, area.width, area.height) == (0., 0., 360., 640.)
                && (tile.x, tile.y, tile.width, tile.height) == (3., 0., 16., 12.)
    ));
    // 根有背景图片时根自己是画布背景，body 的图片层照常画在 body 上。
    let html = format!(
        r#"<!doctype html><style>html{{background:linear-gradient(red,blue)}}body{{margin:10px;height:20px;background:url({PNG16X12}) no-repeat}}</style><body>"#
    );
    let (_, _, frame) = render_frame(
        DomTree::parse(&html),
        Path::new("."),
        &options(),
        &Axes::default(),
    )
    .unwrap();
    let images = image_commands(&frame);
    assert!(matches!(
        images.as_slice(),
        [Command::ImageRect { rect, .. }] if (rect.x, rect.y) == (10., 10.)
    ));
}

// 行内盒的 url 背景与渐变同一机制：各行片段接回一条连续的装饰带（slice），按片段裁剪，
// 图块相位跨行连续。
#[test]
fn inline_url_background_continues_across_line_fragments() {
    let html = format!(
        r#"<style>@font-face{{font-family:Probe;src:url(assets/ahem.woff)}}
        body{{margin:0;font:10px/20px Probe}}div{{width:50px}}
        span{{background:url({PNG16X12})}}</style><div><span>XXX XXX</span></div>"#
    );
    let (_, _, frame) = render_frame(
        DomTree::parse(&html),
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus"),
        &options(),
        &Axes::default(),
    )
    .unwrap();
    let mut patterns = Vec::new();
    let mut clip = None;
    for cmd in &frame.commands {
        match cmd {
            Command::Push { clip: Some(c), .. } => clip = Some(c.rect),
            Command::ImagePattern { area, tile, .. } => patterns.push((clip, *area, *tile)),
            _ => {}
        }
    }
    assert_eq!(patterns.len(), 2, "{patterns:?}");
    let (first, second) = (patterns[0], patterns[1]);
    // 第二行的装饰带从第一行片段宽度之后接续：图块原点左移 30px。
    assert_eq!(first.2.x, 0.);
    assert_eq!(second.2.x, -30.);
    // 行内盒的背景铺在内容区：第二行行顶 20 加半行距 (20 − 10) / 2。
    assert_eq!(second.1.y, 25.);
    assert_eq!(first.0.map(|r| r.width), Some(30.));
}

// Blink 接受的 -webkit- 旧渐变与 -webkit-cross-fade 暂不绘制，但声明合法，底色照常生效；
// Blink 不接受的写法使整条声明失效，保留前一条声明的底色。
#[test]
fn legacy_webkit_images_do_not_discard_the_background_color() {
    let fill = |image: &str| -> [u8; 4] {
        let html = format!(
            "<!doctype html><style>body{{margin:0}}div{{height:20px;background:lime;\
             background:#222 {image}}}</style><div></div>"
        );
        let (_, _, frame) = render_frame(
            DomTree::parse(&html),
            Path::new("."),
            &options(),
            &Axes::default(),
        )
        .unwrap();
        let colors: Vec<_> = frame
            .commands
            .iter()
            .filter_map(|c| match c {
                Command::Box { rect, color, .. } if rect.height == 20. => Some(*color),
                _ => None,
            })
            .collect();
        assert_eq!(colors.len(), 1, "{image}: {:?}", frame.commands);
        colors[0]
    };
    for image in [
        "-webkit-radial-gradient(#333,#111)",
        "-webkit-repeating-radial-gradient(#333,#111 20px)",
        "-webkit-gradient(linear, left top, left bottom, from(#333), to(#111))",
        "-webkit-cross-fade(url(a.png), url(b.png), 50%)",
    ] {
        assert_eq!(fill(image), [34, 34, 34, 255], "{image}");
    }
    for image in [
        "-webkit-conic-gradient(#333,#111)",
        "-moz-radial-gradient(#333,#111)",
        "-webkit-radial-gradient(bogus)",
    ] {
        assert_eq!(fill(image), [0, 255, 0, 255], "{image}");
    }
    // 嵌套超过上限按非法处理，不能耗尽调用栈。
    let nested = |n: usize| "-webkit-cross-fade(".repeat(n) + "none" + &",none,1)".repeat(n);
    assert_eq!(fill(&nested(32)), [34, 34, 34, 255]);
    assert_eq!(fill(&nested(10_000)), [0, 255, 0, 255]);
}

// 每个接受 <image> 的属性遇到深层嵌套的图片函数都要正常返回，并保留前一条声明的结果。
#[test]
fn deeply_nested_images_are_rejected_everywhere() {
    let render = |style: &str| {
        let html = format!(
            "<!doctype html><style>body{{margin:0}}div{{float:left;width:50px;height:20px;\
             background:lime}}div,div::before{{{style}}}</style><div></div>"
        );
        render_frame(
            DomTree::parse(&html),
            Path::new("."),
            &options(),
            &Axes::default(),
        )
        .unwrap()
        .2
        .commands
    };
    for name in ["-webkit-cross-fade", "image-set", "-webkit-image-set"] {
        let tail = if name.ends_with("fade") {
            ",none,1)"
        } else {
            " 1x)"
        };
        let image = format!("{name}(").repeat(10_000) + "url(a.png)" + &tail.repeat(10_000);
        for property in [
            "background-image",
            "border-image-source",
            "border-image",
            "content",
            "list-style-image",
            "list-style",
            "shape-outside",
        ] {
            let commands = render(&format!("{property}:{image}"));
            assert_eq!(commands, render(""), "{name} {property}");
            assert!(
                commands
                    .iter()
                    .any(|c| matches!(c, Command::Box { color, .. } if *color == [0, 255, 0, 255])),
                "{name} {property}: {commands:?}"
            );
        }
    }
}
