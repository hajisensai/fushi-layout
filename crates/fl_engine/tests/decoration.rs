//! 文字装饰的级联与绘制测试。使用随仓库提供的 Ahem，避免依赖系统字形。
use fl_engine::{display_list::DisplayItem, render_html, style::MatrixInjection, RenderOptions};
use std::path::Path;

#[derive(Debug)]
struct Mark {
    x: f64,
    y: f64,
    width: f64,
    thickness: f64,
    color: [u8; 4],
}

fn marks(css: &str, text: &str) -> Vec<Mark> {
    let html = format!(
        r#"<!doctype html><style>
        @font-face {{font-family:test;src:url("tests/corpus/assets/ahem.woff")}}
        body {{margin:0;font-family:test;font-size:20px;line-height:1;color:#123456;text-decoration-skip-ink:none}}
        {css}</style><body>{text}</body>"#
    );
    let opts = RenderOptions {
        case_id: "inline-decoration".into(),
        viewport_width: 640.,
        viewport_height: 360.,
        device_pixel_ratio: 2.,
        font_size_px: 16.,
        line_height: "normal".into(),
        matrix_injection: MatrixInjection::Layer,
        hyphen_data_dir: None,
    };
    let output = render_html(&html, Path::new(env!("CARGO_MANIFEST_DIR")), &opts).unwrap();
    let mut baseline = None;
    let mut marks = Vec::new();
    for item in output.display_list.items {
        match item {
            DisplayItem::TextDecoration {
                x,
                y,
                width,
                thickness,
                color,
            } => marks.push(Mark {
                x,
                y,
                width,
                thickness,
                color,
            }),
            DisplayItem::GlyphRun { baseline_y, .. } => {
                baseline.get_or_insert(baseline_y);
            }
            _ => {}
        }
    }
    for mark in &mut marks {
        mark.y -= baseline.unwrap();
    }
    marks
}

#[test]
fn shorthand_is_atomic_and_longhands_keep_orthogonal_values() {
    let css = r#"body { text-decoration: 3px underline rgb(10, 20, 30);
        text-decoration: overline dotted dotted; text-decoration: overline red blue;
        text-decoration-thickness: -1px; text-underline-offset: 15%; }"#;
    let lines = marks(css, "XXXX");
    assert_eq!(lines.len(), 1);
    let m = &lines[0];
    assert_eq!(m.color, [10, 20, 30, 255]);
    assert_eq!((m.x, m.width, m.y, m.thickness), (0., 80., 3., 3.));
    let lines = marks(
        "body{text-decoration:overline dashed 7px red;text-decoration:underline; color:#abcdef}",
        "XX",
    );
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].color, [171, 205, 239, 255]);
    assert_eq!(lines[0].thickness, 2.);
}

#[test]
fn propagated_decoration_keeps_its_own_color_and_position() {
    let lines = marks(
        "body{text-decoration:underline;text-underline-offset:3px}
        span{color:red;text-decoration:none;text-underline-offset:0}",
        "<span>XX</span>",
    );
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].color, [18, 52, 86, 255]);
    assert_eq!(lines[0].y, 3.);
    let lines = marks(
        "body{text-decoration:underline red} span{color:blue;text-decoration:line-through}",
        "<span>XX</span>",
    );
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].color, [255, 0, 0, 255]);
    assert_eq!(lines[1].color, [0, 0, 255, 255]);
    assert!(lines[0].y > 0. && lines[1].y < 0.);
}

#[test]
fn underline_position_and_explicit_lengths() {
    let under = marks(
        "body{text-decoration:underline;text-underline-position:under}",
        "XX",
    );
    let normal = marks("body{text-decoration:underline}", "XX");
    assert!(under[0].y > normal[0].y);
    let offset=marks("body{text-decoration-line:underline;text-underline-offset:calc(0.25em - 2px);text-decoration-color:#aabbcc;text-decoration-thickness:15%}","XX");
    assert_eq!(offset[0].y, 3.);
    assert_eq!(offset[0].thickness, 3.);
    assert_eq!(offset[0].color, [170, 187, 204, 255]);
    let none = marks("body{text-decoration:underline 0px}", "XX");
    assert!(none.is_empty());
}

#[test]
fn patterned_strokes_stay_in_their_text_fragment() {
    let line = |style: &str| {
        marks(
            &format!("body{{text-decoration:underline 2px;text-decoration-style:{style}}}"),
            "XXXXX",
        )
    };
    let double = line("double");
    assert_eq!(double.len(), 2);
    assert!(double[0].y + double[0].thickness < double[1].y);
    let dotted = line("dotted");
    let dashed = line("dashed");
    let wavy = line("wavy");
    assert!(dotted.len() > dashed.len() && dashed.len() > 1);
    assert!(dotted[0].width < dashed[0].width);
    assert!(wavy.iter().any(|m| m.y > wavy[0].y + 1.));
    for pattern in [dotted, dashed, wavy] {
        assert!(pattern
            .iter()
            .all(|m| m.x >= 0. && m.x + m.width <= 100. && m.thickness > 0.));
    }
}
