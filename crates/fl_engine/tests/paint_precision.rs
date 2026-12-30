//! 绘制坐标与 DOM 几何的量化时机不同。
use fl_engine::{
    dom::DomTree,
    frame::Command,
    pipeline::{render_frame, Axes},
    style::MatrixInjection,
    RenderOptions,
};
use std::path::Path;

fn options() -> RenderOptions {
    RenderOptions {
        case_id: "precision".into(),
        viewport_width: 360.,
        viewport_height: 640.,
        device_pixel_ratio: 1.5,
        font_size_px: 15.,
        line_height: "normal".into(),
        matrix_injection: MatrixInjection::Layer,
        hyphen_data_dir: None,
        resource_root: Some(std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../.."
        ))),
    }
}

#[test]
fn image_paint_snaps_both_css_edges_without_moving_the_layout_box() {
    let html = r#"<!doctype html><style>body{margin:0}img{display:block;width:12.5px;height:10.5px;margin-left:2.75px;margin-top:3.125px}</style><body><img src="data:image/svg+xml,%3Csvg%20xmlns='http://www.w3.org/2000/svg'%20width='12'%20height='10'/%3E">"#;
    let draw = |dpr: f64| {
        let opts = RenderOptions {
            device_pixel_ratio: dpr,
            ..options()
        };
        let (out, _, frame) = render_frame(
            DomTree::parse(html),
            Path::new("."),
            &opts,
            &Axes::default(),
        )
        .unwrap();
        let layout = out.layout_dump.root.children[1].children[0].rect;
        assert_eq!((layout.x, layout.width), (2.75, 12.5));
        frame
            .commands
            .into_iter()
            .find_map(|c| match c {
                Command::Image { rect, .. } => Some(rect),
                _ => None,
            })
            .unwrap()
    };
    let rect = draw(2.);
    assert_eq!(
        (rect.x, rect.y, rect.width, rect.height),
        (3., 3., 12., 11.)
    );
    // DPR 1.5 与相邻边框取同一套设备格线：四边 2.75 / 3.125 / 15.25 / 13.625px 是
    // 4.125 / 4.6875 / 22.875 / 20.4375 设备像素，各自对齐到 4 / 5 / 23 / 20。
    let rect = draw(1.5);
    let device = [rect.x, rect.y, rect.x + rect.width, rect.y + rect.height].map(|v| v * 1.5);
    for (actual, expected) in device.into_iter().zip([4., 5., 23., 20.]) {
        assert!((actual - expected).abs() < 1e-9, "{actual} != {expected}");
    }
}

#[test]
#[ignore = "需要锁定的 Noto Serif"]
fn pair_adjustment_rounds_separately_from_the_nominal_advance() {
    let dom = DomTree::parse(
        r#"<!doctype html><style>@font-face{font-family:test;src:url(../../conformance/fonts/files/NotoSerif.ttf)}body{margin:0;font-family:test}</style><body>Fo</body>"#,
    );
    // 期望值按 DirectWrite 的标称前进（单精度缩放后截断到 16.16）推导；FreeType 模型见
    // tests/glyph_metrics.rs。
    let (_, _, frame) = fl_engine::glyph_metrics::with_backend(
        fl_engine::glyph_metrics::GlyphMetricsBackend::DirectWrite,
        || {
            render_frame(
                dom,
                Path::new(env!("CARGO_MANIFEST_DIR")),
                &options(),
                &Axes::default(),
            )
        },
    )
    .unwrap();
    let pos = frame
        .commands
        .iter()
        .find_map(|c| match c {
            Command::GlyphRun { glyphs, .. } => Some(glyphs[1].x),
            _ => None,
        })
        .unwrap();
    let nominal = (590.0f64 * 15. / 1000. * 65536.).trunc();
    let kern = (-40.0f64 * 15. / 1000. * 65536.).round();
    assert_eq!(pos, (nominal + kern) / 65536.);
    assert!(pos < 8.25);
}
