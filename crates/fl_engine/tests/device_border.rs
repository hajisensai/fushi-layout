//! 分数设备像素比下的边宽、盒边与阴影，以及圆角分色边框的斜接。
//! 期望值按 CSS Values 4「snap as a border width」与 CSS Backgrounds 3 §4.4 手算。
use fl_engine::{
    dom::DomTree,
    frame::{Command, Frame},
    glyph_metrics::{with_backend, GlyphMetricsBackend},
    pipeline::{render_frame, Axes},
    style::MatrixInjection,
    RenderOptions,
};
use std::path::Path;

const DPRS: [f64; 5] = [1.25, 1.5, 1.75, 2.25, 2.75];
const WHITE: [u8; 3] = [255; 3];
const BLACK: [u8; 3] = [0; 3];

struct Page {
    layout: fl_tree::BoxNode,
    frame: Frame,
    image: tiny_skia::Pixmap,
    dpr: f64,
}

impl Page {
    fn new(css: &str, body: &str, dpr: f64) -> Self {
        Self::with(css, body, dpr, GlyphMetricsBackend::Exact)
    }

    fn with(css: &str, body: &str, dpr: f64, backend: GlyphMetricsBackend) -> Self {
        let html = format!(
            "<!doctype html><style>
            @font-face{{font-family:test;src:url(../../conformance/fonts/files/NotoSerif.ttf)}}
            body{{margin:0;font:10px/10px test}}div,table{{position:absolute}}{css}</style>{body}"
        );
        let opts = RenderOptions {
            case_id: "device-border".into(),
            viewport_width: 96.,
            viewport_height: 96.,
            device_pixel_ratio: dpr,
            font_size_px: 16.,
            line_height: "normal".into(),
            matrix_injection: MatrixInjection::Layer,
            hyphen_data_dir: None,
            resource_root: Some(std::path::PathBuf::from(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../.."
            ))),
        };
        with_backend(backend, || {
            let (output, fonts, frame) = render_frame(
                DomTree::parse(&html),
                Path::new(env!("CARGO_MANIFEST_DIR")),
                &opts,
                &Axes::default(),
            )
            .unwrap();
            let image = fl_engine::rasterize(&frame, &fonts).unwrap();
            Self {
                layout: output.layout_dump.root,
                frame,
                image,
                dpr,
            }
        })
    }

    fn device(&self, x: u32, y: u32) -> [u8; 3] {
        let p = self.image.pixel(x, y).unwrap();
        [p.red(), p.green(), p.blue()]
    }

    /// 某个 CSS 坐标所在的像素。
    fn at(&self, x: f64, y: f64) -> [u8; 3] {
        self.device((x * self.dpr) as u32, (y * self.dpr) as u32)
    }

    fn row(&self, y: f64) -> Vec<[u8; 3]> {
        let y = (y * self.dpr) as u32;
        (0..self.image.width()).map(|x| self.device(x, y)).collect()
    }

    fn column(&self, x: f64) -> Vec<[u8; 3]> {
        let x = (x * self.dpr) as u32;
        (0..self.image.height())
            .map(|y| self.device(x, y))
            .collect()
    }
}

/// 连续同色像素的 (颜色, 长度)。
fn runs(line: &[[u8; 3]]) -> Vec<([u8; 3], usize)> {
    let mut out: Vec<([u8; 3], usize)> = Vec::new();
    for &c in line {
        match out.last_mut() {
            Some((color, n)) if *color == c => *n += 1,
            _ => out.push((c, 1)),
        }
    }
    out
}

/// CSS Values 4：不足 1 个设备像素取 1 个，否则向下取整。
fn device_width(css: f64, dpr: f64) -> usize {
    ((css * dpr).floor() as usize).max(1)
}

#[test]
fn border_width_depends_only_on_its_own_length() {
    for dpr in DPRS {
        for width in [0.25, 1., 1.5, 2., 3.] {
            let expected = device_width(width, dpr);
            for at in [3., 4., 5., 6., 7., 8., 9.25, 10.6] {
                for extra in [
                    "",
                    "border-radius:6px",
                    "border-color:#000 #000001 #000 #000001",
                ] {
                    let page = Page::new(
                        &format!("div{{left:{at}px;top:{at}px;width:31px;height:30px;border:{width}px solid #000;{extra}}}"),
                        "<div></div>",
                        dpr,
                    );
                    let rect = page.layout.children[1].children[0].rect;
                    let used = expected as f64 / dpr;
                    assert!((rect.width - 31. - 2. * used).abs() < 1. / 32.);
                    for line in [page.row(at + 16.), page.column(at + 16.)] {
                        let line: Vec<_> = line
                            .into_iter()
                            .map(|[r, g, b]| [r, g, b & 0xfe | b >> 7])
                            .collect();
                        let found = runs(&line);
                        assert_eq!(
                            found.len(),
                            5,
                            "{width}px @{at} DPR {dpr} {extra} {found:?}"
                        );
                        assert_eq!(
                            (found[1].0, found[1].1),
                            (BLACK, expected),
                            "{width}px @{at} DPR {dpr} {extra}"
                        );
                        assert_eq!(
                            (found[3].0, found[3].1),
                            (BLACK, expected),
                            "{width}px @{at} DPR {dpr} {extra}"
                        );
                    }
                }
            }
        }
    }
}

/// 边框、内边距盒、子盒与裁剪同色时合成一整块，任何一处露缝或叠色都会多出一种颜色。
#[test]
fn borders_children_and_clips_share_every_device_edge() {
    let cases = [
        // 子盒铺满内边距盒。
        ("border:1px solid #00f", "<b style='background:#00f'></b>"),
        // 裁剪不能切进或留出边框内沿。
        (
            "border:3px solid #00f;overflow:hidden",
            "<b style='inset:-9px;background:#00f'></b>",
        ),
        (
            "border:3px solid #00f;border-radius:.01px;overflow:hidden",
            "<b style='inset:-9px;background:#00f'></b>",
        ),
        (
            "border:1px solid #00f;overflow:clip",
            "<b style='inset:-9px;background:#00f'></b>",
        ),
        (
            "border:1px solid #00f",
            "<b style='background:linear-gradient(#00f,#00f)'></b>",
        ),
        // 半透明边框与同色半透明内边距底色相接，不重叠也不留缝。
        (
            "border:1px solid rgba(0,0,0,.5);background:rgba(0,0,0,.5) padding-box",
            "",
        ),
        (
            "border:3px solid rgba(0,0,0,.5)",
            "<b style='background:rgba(0,0,0,.5)'></b>",
        ),
        ("border:1px solid #00f;box-shadow:inset 0 0 0 40px #00f", ""),
    ];
    for dpr in DPRS {
        for at in [4., 5., 7., 8.375] {
            for (css, child) in cases {
                let page = Page::new(
                    &format!(
                        "div{{left:{at}px;top:{at}px;width:31px;height:29px;{css}}}
                        b{{position:absolute;inset:0}}"
                    ),
                    &format!("<div>{child}</div>"),
                    dpr,
                );
                for line in [page.row(at + 15.), page.column(at + 15.)] {
                    let found = runs(&line);
                    assert_eq!(found.len(), 3, "{css} {child} @{at} DPR {dpr} {found:?}");
                }
            }
        }
    }
}

#[test]
fn box_shadow_meets_the_border_box_on_the_same_device_edge() {
    for dpr in DPRS {
        for at in [11., 12., 13., 14.375] {
            for css in [
                "background:#000;box-shadow:0 0 0 1px #000",
                "background:#000;box-shadow:0 0 0 5px #000",
                "background:#000;border-radius:.01px;box-shadow:0 0 0 5px #000",
                "border:3px solid #000;background:#000;box-shadow:0 0 0 5px #000",
            ] {
                let page = Page::new(
                    &format!("div{{left:{at}px;top:{at}px;width:30px;height:31px;{css}}}"),
                    "<div></div>",
                    dpr,
                );
                for line in [page.row(at + 15.), page.column(at + 15.)] {
                    // 只有最外沿允许一个部分覆盖的像素。
                    let first = line.iter().position(|c| *c != WHITE).unwrap();
                    let last = line.iter().rposition(|c| *c != WHITE).unwrap();
                    assert!(
                        line[first + 1..last].iter().all(|c| *c == BLACK),
                        "{css} @{at} DPR {dpr} {:?}",
                        runs(&line)
                    );
                }
            }
        }
    }
}

#[test]
fn collapsed_lines_keep_one_width_and_do_not_blend_twice() {
    let table = "<table><tr><td></td><td></td><td></td></tr><tr><td></td><td></td><td></td></tr><tr><td></td><td></td><td></td></tr></table>";
    let cell = [0xff, 0xcc, 0];
    for dpr in DPRS {
        for width in [1., 2., 3.] {
            let expected = device_width(width, dpr);
            for at in [2., 3., 4.] {
                let css = format!(
                    "table{{left:{at}px;top:{at}px;border-collapse:collapse}}
                    td{{padding:0;width:17px;height:15px;border:{width}px solid #000;background:#fc0}}"
                );
                let page = Page::new(&css, table, dpr);
                for line in [page.row(at + 10.), page.column(at + 10.)] {
                    let found = runs(&line);
                    let colors: Vec<_> = found.iter().map(|r| r.0).collect();
                    assert_eq!(
                        colors,
                        [WHITE, BLACK, cell, BLACK, cell, BLACK, cell, BLACK, WHITE],
                        "{width}px @{at} DPR {dpr}"
                    );
                    assert!(
                        found.iter().all(|(c, n)| *c != BLACK || *n == expected),
                        "{width}px @{at} DPR {dpr} {found:?}"
                    );
                }
                // 半透明边线在交点只画一次：整张表只有底色与一种线色。
                let page = Page::new(
                    &css.replace("#000", "rgba(0,0,0,.5)")
                        .replace("#fc0", "transparent"),
                    table,
                    dpr,
                );
                let mut colors: Vec<_> = page
                    .image
                    .pixels()
                    .iter()
                    .map(|p| [p.red(), p.green(), p.blue()])
                    .collect();
                colors.sort_unstable();
                colors.dedup();
                assert_eq!(colors.len(), 2, "{width}px @{at} DPR {dpr} {colors:?}");
            }
        }
    }
}

/// 环心在 (48, 48)，外半径 28、内半径 `28 - width` 的圆环。
fn ring(css: &str, width: f64, dpr: f64) -> Page {
    let content = 56. - 2. * width;
    Page::new(
        &format!(
            "div{{left:20px;top:20px;width:{content}px;height:{content}px;
            border:{width}px solid;border-radius:50%;{css}}}"
        ),
        "<div></div>",
        dpr,
    )
}

/// 以正上方为 0°、顺时针计角，读取半径 `radius` 处的颜色。
fn polar(page: &Page, radius: f64, degrees: f64) -> [u8; 3] {
    let (s, c) = libm::sincos(degrees.to_radians());
    page.at(48. + radius * s, 48. - radius * c)
}

/// 四边等宽时斜接线在 45°，每边占 90°。
fn assert_quarters(page: &Page, radius: f64, sides: [[u8; 3]; 4], note: &str) {
    for step in 0..24 {
        let degrees = f64::from(step) * 15.;
        if step % 6 == 3 {
            continue;
        }
        let side = ((step + 3) / 6 % 4) as usize;
        assert_eq!(
            polar(page, radius, degrees),
            sides[side],
            "{note} 半径 {radius} 角度 {degrees} DPR {}",
            page.dpr
        );
    }
}

const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const GREEN: [u8; 3] = [0, 128, 0];

#[test]
fn a_transparent_side_still_takes_part_in_the_miters() {
    for dpr in [1., 1.25, 1.5, 2., 3.] {
        for (css, sides) in [
            (
                "border-color:blue transparent transparent",
                [BLUE, WHITE, WHITE, WHITE],
            ),
            (
                "border-color:red transparent green #000",
                [RED, WHITE, GREEN, BLACK],
            ),
        ] {
            let page = ring(css, 8., dpr);
            // 8px 边在圆环的内沿、中线与外沿附近都是四分之一圆环，中央没有颜色。
            for radius in [21.5, 24., 26.5] {
                assert_quarters(&page, radius, sides, css);
            }
            assert_quarters(&page, 17., [WHITE; 4], css);
        }
    }
}

#[test]
fn an_empty_content_area_keeps_all_four_sectors() {
    for dpr in [1., 1.25, 1.5, 2., 3.] {
        let page = ring("border-color:red blue green #000", 28., dpr);
        for radius in [8., 14., 25.] {
            assert_quarters(&page, radius, [RED, BLUE, GREEN, BLACK], "零内容");
        }
    }
}

#[test]
fn colors_outside_srgb_do_not_change_the_shape_of_the_ring() {
    for dpr in [1., 1.5, 2.] {
        let page = ring(
            "border-color:color(display-p3 1 0 0) blue green #000",
            8.,
            dpr,
        );
        for radius in [21.5, 24., 26.5] {
            assert_quarters(&page, radius, [RED, BLUE, GREEN, BLACK], "display-p3");
        }
        assert_quarters(&page, 17., [WHITE; 4], "display-p3");
    }
}

/// 同一不透明度的相邻边在斜接线上拼满，不透出底色。两边颜色只差 1，任何透底都看得出来。
#[test]
fn miters_between_opaque_sides_do_not_reveal_the_backdrop() {
    for dpr in [1., 1.25, 1.5, 2., 2.75] {
        for (css, expected) in [
            ("border-color:#000 #010000 #000 #010000", 0),
            ("border-color:rgba(0,0,0,.5) rgba(1,0,0,.5)", 127),
        ] {
            let page = ring(css, 8., dpr);
            let mut seen = 0;
            for y in 0..page.image.height() {
                for x in 0..page.image.width() {
                    let d = |v: u32| (f64::from(v) + 0.5) / dpr - 48.;
                    let radius = (d(x) * d(x) + d(y) * d(y)).sqrt();
                    if !(21.5..26.5).contains(&radius) {
                        continue;
                    }
                    seen += 1;
                    let [_, green, blue] = page.device(x, y);
                    assert_eq!(green, blue);
                    assert!(
                        green.abs_diff(expected) <= 1,
                        "{css} ({x},{y}) DPR {dpr}：{green}"
                    );
                }
            }
            assert!(seen > 500);
        }
    }
}

#[test]
fn archived_metrics_keep_their_css_pixel_borders() {
    for backend in [
        GlyphMetricsBackend::DirectWrite,
        GlyphMetricsBackend::FreeType,
    ] {
        let page = Page::with(
            "div{left:5px;top:5px;width:20px;height:20px;border:1px solid #000}",
            "<div></div>",
            1.5,
            backend,
        );
        let rect = page.layout.children[1].children[0].rect;
        assert_eq!((rect.width, rect.height), (22., 22.));
        assert!(page.frame.commands.iter().any(|c| matches!(c,
            Command::Box { rect, widths: Some(w), transformed: false, .. }
            if *w == [1.; 4] && (rect.x, rect.width) == (5., 22.))));
    }
}

/// 分数边框把行框移到非整数 CSS 坐标后，列表标记与正文仍在同一条基线上。
#[test]
fn list_markers_share_the_baseline_of_their_line() {
    for dpr in DPRS {
        let page = Page::new(
            "div{left:3px;top:3px;border:1px solid}ol{margin:0;padding-left:20px}",
            "<div><ol><li>x<li>x</ol></div>",
            dpr,
        );
        let mut lines: Vec<f64> = page
            .frame
            .commands
            .iter()
            .filter_map(|c| match c {
                Command::GlyphRun { glyphs, .. } => Some(glyphs[0].y),
                _ => None,
            })
            .collect();
        assert_eq!(lines.len(), 4, "两行，每行一个标记与一段正文");
        lines.sort_by(f64::total_cmp);
        for line in lines.chunks_exact(2) {
            assert!((line[0] - line[1]).abs() < 1e-3, "{lines:?} DPR {dpr}");
        }
    }
}
