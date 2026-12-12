//! 直接从排版输出验证绘制协议。无需系统字体或浏览器。
use fl_engine::{
    dom::DomTree,
    frame::{Command, Frame, SCHEMA},
    pipeline::{render_frame, Axes},
    style::MatrixInjection,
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
    }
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
    assert!(frame.commands.iter().any(|cmd|matches!(cmd,Command::Box{color:[122,75,30,255],rect,..} if rect.height==35. && rect.width==17.5)));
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
