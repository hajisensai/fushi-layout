//! 变换只影响视觉几何；绘制状态由祖先变换累积，不能从已经缩放的最终盒子再次猜测。
use fl_engine::{
    dom::DomTree,
    frame::{Command, Frame},
    pipeline::{render_frame, Axes},
    style::MatrixInjection,
    RenderOptions,
};
use std::path::Path;

fn frame_for(contents: &str) -> Frame {
    frame_for_view(contents, [360., 640.], 1.5)
}

fn frame_for_view(contents: &str, [width, height]: [f64; 2], dpr: f64) -> Frame {
    let opts = RenderOptions {
        case_id: "transform.html".into(),
        viewport_width: width,
        viewport_height: height,
        device_pixel_ratio: dpr,
        font_size_px: 16.,
        line_height: "normal".to_owned(),
        matrix_injection: MatrixInjection::Layer,
        hyphen_data_dir: None,
        resource_root: Some(std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../.."
        ))),
    };
    let html = format!("<!doctype html><body style='margin:0'>{contents}</body>");
    let (_, _, frame) = render_frame(
        DomTree::parse(&html),
        Path::new(env!("CARGO_MANIFEST_DIR")),
        &opts,
        &Axes::default(),
    )
    .unwrap();
    frame
}

/// 同一个几何图形可写作绝对定位后绕自身旋转，也可从本地原点旋转后再平移。
/// 最终图像应一致，包含抗锯齿的斜边、重合的转角和整组透明度。
#[test]
fn affine_boxes_do_not_depend_on_the_choice_of_layout_origin() {
    use fl_engine::{fonts::FontRegistry, select_painter, RasterCache};
    let fonts = FontRegistry::new();
    let cache = RasterCache::default();
    for painter in [
        "tiny-skia",
        #[cfg(all(windows, feature = "windows-skia"))]
        "windows-skia",
    ] {
        let (_, draw) = select_painter(painter).unwrap();
        for (transform, decoration) in [
            (
                "rotate(45deg)",
                "border-right:2px solid;border-bottom:2px solid",
            ),
            (
                "rotate(45deg)",
                "border-right:2px solid;border-bottom:2px solid;opacity:.8",
            ),
            ("rotate(-45deg)", "border-right:2px solid"),
            ("rotateZ(50grad)", "border-bottom:2px solid"),
            ("rotate(31deg)", "background:currentColor"),
            ("skew(13deg,-21deg)", "border:1px solid"),
            (
                "rotate(45deg)",
                "background:#f3edf7;border-right:2px solid;border-bottom:2px solid",
            ),
            ("rotate(-31deg)", "background:#87b088;border:1px solid"),
            ("rotate(-45deg)", "background:currentColor;opacity:.6"),
            (
                "rotate(.125turn) scale(.95,1.25)",
                "border-top:1px solid;opacity:.7",
            ),
        ] {
            let make = |x: i32, y: i32, dpr: f64| -> Frame {
                let (dx, dy) = (28 - x, 25 - y);
                let html = format!(
                    "<div style='box-sizing:border-box;position:absolute;left:{x}px;top:{y}px;
                    width:8px;height:8px;color:#2a4968;{decoration};
                    transform:translate({dx}px,{dy}px) {transform}'></div>"
                );
                frame_for_view(&html, [72., 64.], dpr)
            };
            for dpr in [1., 1.5, 2., 2.75] {
                let local = make(0, 0, dpr);
                let expected = draw(&local, &fonts).unwrap();
                assert!(
                    expected.pixels().iter().any(|p| p.red() < 200),
                    "画面中应有前景"
                );
                for (x, y) in [(28, 25), (141, 98), (-295, 153), (65_564, -65_511)] {
                    let placed = make(x, y, dpr);
                    let actual = draw(&placed, &fonts).unwrap();
                    let diff = expected
                        .pixels()
                        .iter()
                        .zip(actual.pixels())
                        .filter(|(a, b)| a != b)
                        .count();
                    assert_eq!(
                        diff, 0,
                        "{painter} {transform} {decoration} {x},{y} DPR {dpr}"
                    );
                    if painter == "tiny-skia" {
                        let cached = cache.rasterize(&placed, &fonts).unwrap();
                        assert!(actual.data() == cached.data());
                    }
                }
            }
        }
    }
}

#[test]
fn affine_box_origin_obeys_nested_group_clip_and_restore() {
    use fl_engine::{fonts::FontRegistry, fragments::Rect, frame::Clip, select_painter};
    let fonts = FontRegistry::new();
    let translate = |x: f64, y: f64| -> Command {
        Command::PushTransform {
            matrix: [1., 0., x, 0., 1., y, 0., 0., 1.],
            layer: false,
        }
    };
    let square = |x: f64, y: f64, color: [u8; 4]| -> Command {
        Command::Box {
            rect: Rect {
                x,
                y,
                width: 10.,
                height: 12.,
            },
            radii: [[0.; 2]; 4],
            widths: None,
            color,
            source: None,
            bleed: None,
            transformed: false,
        }
    };
    let sample = |x: f64, y: f64, dpr: f64| -> Frame {
        let c = std::f64::consts::FRAC_1_SQRT_2;
        let mut frame = frame_for_view("", [84., 72.], dpr);
        frame.commands.extend([
            translate(8., 6.),
            Command::Push {
                opacity: 0.75,
                fold: false,
                transformed: false,
                clip: Some(Clip {
                    rect: Rect {
                        x: 12.,
                        y: 8.,
                        width: 20.,
                        height: 28.,
                    },
                    radii: [[0.; 2]; 4],
                    transform: None,
                }),
            },
            Command::PushTransform {
                matrix: [c, -c, 25., c, c, 14., 0., 0., 1.],
                layer: false,
            },
            translate(-x, -y),
            square(x + 0.25, y + 0.5, [20, 100, 50, 255]),
            Command::Pop,
            square(8., 6., [198, 28, 18, 255]),
            Command::Pop,
            Command::Pop,
            Command::Pop,
            square(60., 10., [2, 88, 225, 255]),
        ]);
        frame
    };
    for painter in [
        "tiny-skia",
        #[cfg(all(windows, feature = "windows-skia"))]
        "windows-skia",
    ] {
        let (_, draw) = select_painter(painter).unwrap();
        for dpr in [1., 1.5, 2., 2.75] {
            let local = sample(0., 0., dpr);
            let expected = draw(&local, &fonts).unwrap();
            for (x, y) in [
                (1_048_576., -1_048_576.),
                (28.125, 25.625),
                (-34.875, 19.75),
            ] {
                let distant = sample(x, y, dpr);
                let actual = draw(&distant, &fonts).unwrap();
                assert!(
                    actual.data() == expected.data(),
                    "{painter} DPR {dpr} ({x},{y})"
                );
                assert!(actual
                    .pixels()
                    .iter()
                    .any(|p| p.green() > p.red() && p.green() > p.blue()));
                assert!(actual.pixels().iter().any(|p| p.red() > p.green()));
                assert_eq!(
                    actual
                        .pixel((64. * dpr) as u32, (16. * dpr) as u32)
                        .unwrap()
                        .blue(),
                    225
                );
                // 右侧裁剪线在 x=40，所有被裁掉的像素都应留白。
                assert_eq!(
                    actual
                        .pixel((41. * dpr) as u32, (27. * dpr) as u32)
                        .unwrap()
                        .blue(),
                    255
                );
            }
        }
    }
}

#[test]
fn nested_scale_maps_border_thickness_and_corner_axes_once() {
    let html="<div style='transform:scale(2,1.5);transform-origin:0 0'><div style='width:80px;height:40px;transform:scale(-1.5,2);transform-origin:0 0;border:solid red;border-width:1px 2px 3px 4px;border-radius:4px 5px 6px 7px'></div></div>";
    let border = |dpr: f64| {
        frame_for_view(html, [360., 640.], dpr)
            .commands
            .into_iter()
            .find_map(|cmd| match cmd {
                Command::Box {
                    rect,
                    radii,
                    widths: Some(w),
                    ..
                } => Some((rect, radii, w)),
                _ => None,
            })
            .unwrap()
    };
    let (rect, radii, widths) = border(2.);
    assert_eq!((rect.x, rect.width, rect.height), (-258., 258., 132.));
    assert_eq!(widths, [3., 12., 9., 6.]);
    assert_eq!(radii, [[15., 15.], [12., 12.], [21., 21.], [18., 18.]]);
    // DPR 1.5 下 1 / 2 / 3 / 4px 取 1 / 3 / 4 / 6 个设备像素（CSS Values 4），即
    // 2/3 / 2 / 8/3 / 4px，再各乘 3 倍缩放。边框盒高 40 + 10/3，缩放后为 130。
    let (rect, radii, widths) = border(1.5);
    let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-9, "{a} != {b}");
    near(rect.x, -258.);
    near(rect.width, 258.);
    near(rect.height, 130.);
    for (a, b) in widths.into_iter().zip([2., 12., 8., 6.]) {
        near(a, b);
    }
    assert_eq!(radii, [[15., 15.], [12., 12.], [21., 21.], [18., 18.]]);
}

#[test]
fn fractional_box_edges_are_not_resnapped_after_scale() {
    let html="<div style='width:33px;height:7px;transform:scale(1.5,2);transform-origin:0 0;border:1px solid;background:red'></div>";
    let frame = frame_for_view(html, [360., 640.], 2.);
    assert!(frame.commands.iter().any(|cmd| matches!(cmd,
        Command::Box{rect,widths:Some(widths),..}
        if (rect.width,rect.height)==(52.5,18.) && *widths==[2.,1.5,2.,1.5])));
    assert!(frame.commands.iter().any(|cmd| matches!(cmd,
        Command::Box{rect,widths:None,color:[255,0,0,255],..}
        if (rect.width,rect.height)==(52.5,18.))));
    // DPR 1.5 下 1px 是 1 个设备像素。边框盒 (33 + 4/3) × (7 + 4/3)px 即 51.5 × 12.5 设备像素，
    // 对齐到 52 × 13，换回 CSS px 再乘缩放。
    let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
    let size = |r: &fl_engine::fragments::Rect| near(r.width, 52.) && near(r.height, 52. / 3.);
    let frame = frame_for(html);
    assert!(frame.commands.iter().any(|cmd| matches!(cmd,
        Command::Box{rect,widths:Some(w),..}
        if size(rect) && w.iter().zip([4. / 3., 1., 4. / 3., 1.]).all(|(a, b)| near(*a, b)))));
    assert!(frame.commands.iter().any(|cmd| matches!(cmd,
        Command::Box{rect,widths:None,color:[255,0,0,255],..} if size(rect))));
}

#[test]
fn transformed_descendants_stack_after_flow_and_respect_clip_scope() {
    let frame=frame_for("<div><div style='background:red;height:4px;transform:translateY(4px)'></div></div><div style='background:blue;height:4px'></div><div style='background:green;height:5px;transform:scale(0)'></div>");
    let colors: Vec<_> = frame
        .commands
        .iter()
        .filter_map(|cmd| match cmd {
            Command::Box { color, .. } => Some(*color),
            _ => None,
        })
        .collect();
    assert_eq!(
        colors,
        [[255, 255, 255, 255], [0, 0, 255, 255], [255, 0, 0, 255]]
    );
    let clipped=frame_for("<div style='overflow:hidden'><div style='height:20px;background:red;transform:translateY(2px)'></div></div>");
    assert!(matches!(
        clipped.commands.as_slice(),
        [
            _,
            Command::Push { clip: Some(_), .. },
            Command::Box {
                color: [255, 0, 0, 255],
                ..
            },
            Command::Pop
        ]
    ));
}

#[test]
fn fractional_layout_origin_is_snapped_before_transform() {
    let frame=frame_for("<div style='margin:0.375px 0 0 21.25px;box-sizing:border-box;width:40px;height:20px;transform-origin:0 0;transform:translate(0.5px,0.5px) scale(1.5);background:red'></div>");
    assert!(frame.commands.iter().any(|cmd| matches!(cmd,
        Command::Box{rect,color:[255,0,0,255],..}
        if (rect.x,rect.y,rect.width,rect.height)==(21.5,0.5,60.,30.))));
}

#[test]
fn pure_vertical_translation_preserves_subpixel_glyph_origin() {
    let frame = frame_for(
        r#"<style>
      @font-face {font-family:test;src:url("tests/corpus/assets/ahem.woff")}
      span {display:inline-block; font:10px test; font-family:test; font-size:10px;
            margin-left:5.375px; transform:translateY(-1px)}
    </style><span>X</span>"#,
    );
    let x = frame
        .commands
        .iter()
        .find_map(|c| match c {
            Command::GlyphRun { glyphs, .. } => Some(glyphs[0].x),
            _ => None,
        })
        .unwrap();
    assert_eq!(x, 5.375);
}

#[test]
fn counter_and_separator_use_distinct_rounded_origins() {
    let frame = frame_for(
        r#"<style>
        @font-face {font-family:test;src:url("tests/corpus/assets/ahem.woff")}
        div {font:10px test;font-family:test;font-size:10px;letter-spacing:.1px;counter-reset:number 2}
        div::before {content:counter(number) ". "}
    </style><div>X</div>"#,
    );
    let mut origins = Vec::new();
    for command in frame.commands {
        if let Command::GlyphRun { glyphs, .. } = command {
            origins.extend(glyphs.iter().map(|g| g.x));
        }
    }
    // 每个片段末端上取整到 1/64 像素。10.1 和 20.2 两段的和与一次取整的 30.3 不同。
    assert_eq!(origins.len(), 4);
    assert_eq!(origins[1], 10.109375);
    assert_eq!(origins[3], 30.3125);
}
