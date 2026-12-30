//! 多色圆角实线边框。共用同一对内外轮廓，在两条边的交点斜接。
//! 参考 Blink BoxBorderPainter::PaintOneBorderSide / ClipBorderSidePolygon。
//! https://chromium.googlesource.com/chromium/src/+/158.0.8127.88/third_party/blink/renderer/core/paint/box_border_painter.cc
use super::{ink, shape, skia_controls, Bounds, Canvas, Radii, Rect};
use crate::border_sides::{self, RoundedRect, SideCanvas, P};
use crate::frame::border_bands::Group;
use skia_safe::{ClipOp, PathBuilder};
#[path = "skia_arcs.rs"]
mod skia_arcs;
pub(super) use skia_arcs::{clip_contour, fill};

type Color = [u8; 4];
struct Ring {
    rect: Bounds,
    widths: [f64; 4],
    radii: Radii,
    colors: [Color; 4],
}

/// 等色缺边的圆角框仍有斜接，不能把没有画笔的一侧当作等宽描边。
pub(super) fn partial(
    canvas: &Canvas,
    dpr: f64,
    rect: Bounds,
    radii: Radii,
    widths: [f64; 4],
    color: Color,
) -> Result<(), String> {
    Ring {
        rect,
        radii,
        widths,
        colors: [color; 4],
    }
    .draw(canvas, dpr, false)
}

impl Ring {
    fn draw(&self, canvas: &Canvas, dpr: f64, outer_clipped: bool) -> Result<(), String> {
        if self.radii == [[0.; 2]; 4] {
            return self.draw_straight(canvas, dpr);
        }
        let Bounds {
            x,
            y,
            width: w,
            height: h,
        } = self.rect;
        let device = Rect::new(
            (x * dpr) as f32,
            (y * dpr) as f32,
            ((x + w) * dpr) as f32,
            ((y + h) * dpr) as f32,
        );
        let (bounds, [dx, dy]) = border_sides::local_origin([x, y, w, h]);
        skia_controls::paint(canvas, device, |canvas| {
            let save = canvas.save();
            canvas.scale((dpr as f32, dpr as f32));
            canvas.translate((dx, dy));
            border_sides::paint_colored(
                &mut Native(canvas),
                bounds,
                self.radii,
                self.widths,
                self.colors,
                outer_clipped,
            );
            canvas.restore_to_count(save);
        })
    }

    /// 直角多色边框（Blink BoxBorderPainter 对直角边逐边画多边形）。
    /// - 不透明的上、下边整条画满（含四个角），左、右边按外角到内角的斜接画成梯形，用 Skia
    ///   的抗锯齿路径填充叠在上面：斜接像素只混合一次（不透出背景），覆盖率与 Chromium 用
    ///   Skia 栅格化边多边形一致。
    /// - 与相邻边同色的角不斜接（Blink 的 kHardMiter）：侧边在该端直角延伸到外沿，不留抗锯齿边。
    /// - 半透明的侧边不能叠在上、下边上：该角两条边都按斜接收进，各自抗锯齿。
    /// - 宽度为零的边不画，相邻边在该角也就没有斜接。
    fn draw_straight(&self, canvas: &Canvas, dpr: f64) -> Result<(), String> {
        let [t, r, b, l] = self.widths;
        let Bounds {
            x,
            y,
            width: w,
            height: h,
        } = self.rect;
        let save = canvas.save();
        canvas.scale((dpr as f32, dpr as f32));
        let fill = |canvas: &Canvas, points: [(f64, f64); 4], color: Color, aa: bool| {
            let mut path = PathBuilder::new();
            path.move_to((points[0].0 as f32, points[0].1 as f32));
            for p in &points[1..] {
                path.line_to((p.0 as f32, p.1 as f32));
            }
            path.close();
            let mut brush = ink(color);
            brush.set_anti_alias(aa);
            canvas.draw_path(&path.detach(), &brush);
        };
        let [top, right, bottom, left] = self.colors;
        let opaque = |c: Color| c[3] == 255;
        // 上、下边先画，默认整条画满（含角），由后画的不透明侧边在角上斜接覆盖；
        // 侧边半透明时不能叠在上 / 下边上，两条边在该角都按斜接收进、各自抗锯齿。
        let shrink_left = l > 0. && !opaque(left);
        let shrink_right = r > 0. && !opaque(right);
        if t > 0. {
            let (l0, r0) = (
                if shrink_left { l } else { 0. },
                if shrink_right { r } else { 0. },
            );
            fill(
                canvas,
                [(x, y), (x + w, y), (x + w - r0, y + t), (x + l0, y + t)],
                top,
                shrink_left || shrink_right,
            );
        }
        if b > 0. {
            let (l0, r0) = (
                if shrink_left { l } else { 0. },
                if shrink_right { r } else { 0. },
            );
            fill(
                canvas,
                [
                    (x + l0, y + h - b),
                    (x + w - r0, y + h - b),
                    (x + w, y + h),
                    (x, y + h),
                ],
                bottom,
                shrink_left || shrink_right,
            );
        }
        // 侧边在与上 / 下边同色且该边不透明的一端直角延伸（硬斜接）；上 / 下边宽为零时也直角到外沿。
        let inner_top = |c: Color| {
            if t <= 0. || (c == top && opaque(top)) {
                y
            } else {
                y + t
            }
        };
        let inner_bottom = |c: Color| {
            if b <= 0. || (c == bottom && opaque(bottom)) {
                y + h
            } else {
                y + h - b
            }
        };
        if r > 0. {
            fill(
                canvas,
                [
                    (x + w, y),
                    (x + w, y + h),
                    (x + w - r, inner_bottom(right)),
                    (x + w - r, inner_top(right)),
                ],
                right,
                true,
            );
        }
        if l > 0. {
            fill(
                canvas,
                [
                    (x, y),
                    (x + l, inner_top(left)),
                    (x + l, inner_bottom(left)),
                    (x, y + h),
                ],
                left,
                true,
            );
        }
        canvas.restore_to_count(save);
        Ok(())
    }
}

struct Native<'a>(&'a Canvas);

fn polygon(points: &[P]) -> skia_safe::Path {
    let mut path = PathBuilder::new();
    path.move_to((points[0].x, points[0].y));
    for p in &points[1..] {
        path.line_to((p.x, p.y));
    }
    path.detach()
}

impl SideCanvas for Native<'_> {
    type Saved = usize;
    fn save(&mut self) -> usize {
        self.0.save()
    }
    fn restore(&mut self, state: usize) {
        self.0.restore_to_count(state);
    }
    fn layer(&mut self, opacity: f32, paint: impl FnOnce(&mut Self)) {
        let saved = self.0.save_layer_alpha_f(None, opacity);
        paint(self);
        self.0.restore_to_count(saved);
    }
    fn clip_contoured(&mut self, r: &RoundedRect, op: fl_aaa::draw::ClipOp) {
        let ([x, y, width, height], radii) = r.geometry();
        // 斜接计算保留退化角的另一维。轮廓在这里才遵守 SkRRect 的规则，
        // 否则起笔落在上边中段，旋转后会多出一条需单独量化的共线边。
        let radii = radii.map(|[a, b]| if a > 0. && b > 0. { [a, b] } else { [0.; 2] });
        let op = match op {
            fl_aaa::draw::ClipOp::Intersect => ClipOp::Intersect,
            fl_aaa::draw::ClipOp::Difference => ClipOp::Difference,
        };
        skia_arcs::clip(
            self.0,
            Bounds {
                x,
                y,
                width,
                height,
            },
            radii,
            op,
        );
    }
    fn clip_polygon(&mut self, points: &[P], aa: bool) {
        self.0.clip_path(&polygon(points), None, aa);
    }
    fn fill_rect(&mut self, rect: [f32; 4], color: Color) {
        let [l, t, r, b] = rect;
        let mut brush = ink(color);
        brush.set_anti_alias(true);
        self.0.draw_rect(Rect::new(l, t, r, b), &brush);
    }
    fn fill_quad(&mut self, points: [P; 4], color: Color) {
        let mut brush = ink(color);
        brush.set_anti_alias(true);
        self.0.draw_path(&polygon(&points), &brush);
    }
}

pub(super) fn draw(
    canvas: &Canvas,
    dpr: f64,
    group: &Group,
    outer: Option<(Bounds, Radii)>,
) -> Result<(), String> {
    Ring {
        rect: group.rect,
        widths: group.widths,
        radii: group.radii,
        colors: group.colors,
    }
    .draw(canvas, dpr, outer == Some((group.rect, group.radii)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fonts::FontRegistry;
    use crate::frame::{BorderEdge, Command, Frame, RasterMode, Scene};
    use crate::glyph_metrics::{with_backend, GlyphMetricsBackend};

    const COLORS: [Color; 4] = [
        [255, 0, 0, 255],
        [0, 0, 255, 255],
        [0, 128, 0, 255],
        [0, 0, 0, 255],
    ];

    fn border(dpr: f64, radius: f64, widths: [f64; 4], colors: [Color; 4]) -> Frame {
        let mut scene = Scene::new(dpr, RasterMode::Windows);
        scene.border_item(
            Bounds {
                x: 8.,
                y: 8.,
                width: 80.,
                height: 40.,
            },
            [[radius; 2]; 4],
            widths,
            colors.map(BorderEdge::solid),
            false,
        );
        scene.frame([96., 56.], dpr, &FontRegistry::new()).unwrap()
    }

    #[test]
    fn fractional_device_grid_keeps_all_four_miters() {
        with_backend(GlyphMetricsBackend::Exact, || {
            for dpr in [1., 1.25, 1.5, 1.75, 2., 2.5, 3.] {
                let frame = border(dpr, 0., [1.; 4], COLORS);
                let image = crate::skia_painter::draw(&frame, &FontRegistry::new()).unwrap();
                let corner = (8. * dpr) as u32;
                let pixel = image.pixel(corner, corner).unwrap();
                // 红色上边与黑色左边在左上角斜接。普通裁剪带会把整角涂成纯红。
                assert_eq!(pixel.red(), 127, "DPR {dpr}: {pixel:?}");
                assert_eq!((pixel.green(), pixel.blue(), pixel.alpha()), (0, 0, 255));
                let ring = Group::read(&frame.commands).unwrap();
                assert_eq!(ring.colors, COLORS);
                let inner = |x: f64| (x * dpr + 0.5).floor();
                assert_eq!(
                    ring.widths,
                    [
                        (inner(9.) - inner(8.)) / dpr,
                        (inner(88.) - inner(87.)) / dpr,
                        (inner(48.) - inner(47.)) / dpr,
                        (inner(9.) - inner(8.)) / dpr,
                    ]
                );
            }
        });
    }

    #[test]
    fn rounded_miters_preserve_css_geometry_and_side_opacity() {
        with_backend(GlyphMetricsBackend::Exact, || {
            for dpr in [1.25, 1.5, 1.75, 2.5] {
                let widths = [2., 3., 4., 5.];
                let frame = border(dpr, 12., widths, COLORS);
                let ring = Group::read(&frame.commands).unwrap();
                assert_eq!(ring.radii, [[12.; 2]; 4]);
                assert_eq!(ring.widths, widths);
                for alpha in [0, 128] {
                    let mut colors = COLORS;
                    colors[3][3] = alpha;
                    let frame = border(dpr, 12., widths, colors);
                    let rounded = Group::read(&frame.commands);
                    if alpha == 0 {
                        assert!(rounded.is_none());
                    } else {
                        assert_eq!(rounded.unwrap().colors, colors);
                    }
                    let square = border(dpr, 0., widths, colors);
                    assert_eq!(Group::read(&square.commands).unwrap().colors, colors);
                }
                let open = border(dpr, 0., [2., 3., 4., 0.], COLORS);
                assert_eq!(Group::read(&open.commands).unwrap().widths[3], 0.);
            }
        });
    }

    #[test]
    fn transform_groups_and_previously_mapped_bands_keep_their_local_geometry() {
        with_backend(GlyphMetricsBackend::Exact, || {
            let base = border(1., 0., [1.; 4], COLORS);
            for general in [true, false] {
                let mut scene = Scene::new(1.5, RasterMode::Windows);
                if general {
                    scene.commands.push(Command::PushTransform {
                        matrix: [0., -1., 60., 1., 0., 0., 0., 0., 1.],
                        layer: false,
                    });
                }
                scene.commands.extend_from_slice(&base.commands);
                if general {
                    scene.commands.push(Command::Pop);
                } else {
                    scene.mark_transformed(0);
                }
                let expected = scene.commands.clone();
                let frame = scene.frame([96., 56.], 1.5, &FontRegistry::new()).unwrap();
                assert_eq!(frame.commands, expected);
                let ring = Group::read(&frame.commands[usize::from(general)..]).unwrap();
                assert_eq!(ring.widths, [1.; 4]);
            }
        });
    }

    #[test]
    fn independent_clips_cannot_be_reinterpreted_as_a_border() {
        let frame = border(1., 0., [1.; 4], COLORS);
        assert!(Group::read(&frame.commands[..11]).is_none());
        for change in 0..9 {
            let mut commands = frame.commands.clone();
            let [Command::Push {
                opacity,
                clip: Some(clip),
                transformed,
                fold,
            }, Command::Box {
                source,
                radii,
                bleed,
                ..
            }, ..] = commands.as_mut_slice()
            else {
                unreachable!()
            };
            match change {
                0 => clip.rect.height = f64::from_bits(clip.rect.height.to_bits() + 1),
                1 => *opacity = 0.5,
                2 => clip.transform = Some([1., 0., 0., 1., 1., 0.]),
                3 => *source = Some([1.1, 0., 0., 1.]),
                4 => *radii = [[2.; 2]; 4],
                5 => *transformed = true,
                6 => *fold = true,
                7 => *bleed = Some(crate::frame::BoxBleed::ClipLayer { commands: 1 }),
                _ => {
                    for c in &mut commands {
                        if let Command::Box { color, .. } = c {
                            *color = COLORS[0];
                        }
                    }
                }
            }
            assert!(Group::read(&commands).is_none(), "改动 {change}");
        }
    }
}
