//! 多色实线边框由连续的 push / box / pop 表达。产生、设备网格对齐和原生斜接
//! 识别必须按同一顺序从外框与边宽计算裁剪带，不能从近似相等的浮点值猜测。
use super::{align_device_edges, Command, Radii, Rect};

/// 上、右、下、左。角归上下两条裁剪带，斜接由识别出完整组的绘制端处理。
pub(super) fn rects(rect: Rect, [t, r, b, l]: [f64; 4]) -> [Rect; 4] {
    let Rect {
        x,
        y,
        width: w,
        height: h,
    } = rect;
    [
        [x, y, w, t],
        [x + w - r, y + t, r, h - t - b],
        [x, y + h - b, w, b],
        [x, y + t, l, h - t - b],
    ]
    .map(|[x, y, width, height]| Rect {
        x,
        y,
        width,
        height,
    })
}

pub(crate) struct Group {
    pub rect: Rect,
    pub widths: [f64; 4],
    pub radii: Radii,
    pub colors: [[u8; 4]; 4],
    transformed: bool,
    pub command_count: usize,
}

impl Group {
    /// 按边宽推导必须存在的裁剪带。缺带、图层有额外效果或只有一种边色时，
    /// 必须按普通裁剪命令逐条执行。
    pub(crate) fn read(commands: &[Command]) -> Option<Self> {
        let Command::Box {
            rect,
            radii,
            widths: Some(widths),
            transformed,
            ..
        } = commands.get(1)?
        else {
            return None;
        };
        let [t, r, b, l] = *widths;
        let rounded = *radii != [[0.; 2]; 4];
        if ![rect.x, rect.y, rect.x + rect.width, rect.y + rect.height]
            .into_iter()
            .all(f64::is_finite)
            || rect.width <= l + r
            || rect.height <= t + b
            || widths.iter().any(|v| !v.is_finite() || *v < 0.)
            || radii.iter().flatten().any(|v| !v.is_finite() || *v < 0.)
        {
            return None;
        }
        let mut group = Self {
            rect: *rect,
            widths: *widths,
            radii: *radii,
            colors: [[0; 4]; 4],
            transformed: *transformed,
            command_count: 0,
        };
        let bands = rects(*rect, *widths);
        for (i, band) in bands.into_iter().enumerate() {
            // Scene 对直角框保留占位带，对圆角框省略零宽边。透明但有宽度的边
            // 不能当成缺边，读到的组数和几何只要不符就退回通用图层绘制。
            if rounded && widths[i] == 0. {
                continue;
            }
            let commands = commands.get(group.command_count..group.command_count + 3)?;
            let [Command::Push {
                opacity: 1.,
                clip: Some(clip),
                fold: false,
                transformed: clip_mapped,
            }, Command::Box {
                rect: bounds,
                radii: corners,
                widths: Some(sides),
                color,
                source: None,
                bleed: None,
                transformed: mapped,
            }, Command::Pop] = commands
            else {
                return None;
            };
            if clip.transform.is_some()
                || clip.radii != [[0.; 2]; 4]
                || clip.rect != band
                || clip_mapped != transformed
                || mapped != transformed
                || bounds != rect
                || corners != radii
                || sides != widths
                || (rounded && color[3] == 0)
            {
                return None;
            }
            group.colors[i] = *color;
            group.command_count += 3;
        }
        // 与 Scene::border_item 的同色快速路径互斥。缺边不能为同色环提供第二种颜色。
        let first = widths.iter().position(|w| *w > 0.)?;
        (0..4)
            .any(|i| widths[i] > 0. && group.colors[i] != group.colors[first])
            .then_some(group)
    }

    /// 外框和内框只对齐一次。圆角或已变换的盒保留原坐标，其四条带也不能独立移动。
    pub(super) fn align(mut self, commands: &mut [Command], dpr: f64) {
        if self.transformed
            || self.radii != [[0.; 2]; 4]
            || !align_device_edges(&mut self.rect, Some(&mut self.widths), dpr)
        {
            return;
        }
        let bands = rects(self.rect, self.widths);
        for (commands, band) in commands.chunks_exact_mut(3).zip(bands) {
            let [Command::Push {
                clip: Some(clip),
                transformed: clip_mapped,
                ..
            }, Command::Box {
                rect,
                widths,
                transformed,
                ..
            }, _] = commands
            else {
                unreachable!("已核对完整的四条裁剪带")
            };
            clip.rect = band;
            *rect = self.rect;
            *widths = Some(self.widths);
            *clip_mapped = true;
            *transformed = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fonts::FontRegistry;
    use crate::frame::{BorderEdge, Frame, RasterMode, Scene};
    use crate::glyph_metrics::{with_backend, GlyphMetricsBackend};

    const COLORS: [[u8; 4]; 4] = [
        [192, 0, 0, 255],
        [0, 0, 192, 255],
        [0, 128, 0, 255],
        [16, 16, 16, 255],
    ];
    const MARK: [u8; 4] = [72, 96, 144, 255];

    fn sample(dpr: f64, widths: [f64; 4], colors: [[u8; 4]; 4]) -> Frame {
        let mut scene = Scene::new(dpr, RasterMode::Portable);
        scene.border_item(
            Rect {
                x: 8.,
                y: 8.,
                width: 80.,
                height: 40.,
            },
            [[10., 4.], [8., 12.], [0., 0.], [8., 18.]],
            widths,
            colors.map(BorderEdge::solid),
            false,
        );
        // 紧随边框的色块必须独立执行，尤其在省略了一条或两条零宽边时。
        scene.box_item(
            Rect {
                x: 32.,
                y: 20.,
                width: 8.,
                height: 8.,
            },
            [[0.; 2]; 4],
            None,
            MARK,
        );
        scene.frame([96., 56.], dpr, &FontRegistry::new()).unwrap()
    }

    #[test]
    fn two_three_and_four_sides_do_not_consume_the_following_item() {
        with_backend(GlyphMetricsBackend::Exact, || {
            for dpr in [1., 1.25, 1.5, 1.75, 2., 2.75, 3.] {
                for widths in [
                    [6., 2., 3., 2.],
                    [6., 0., 3., 2.],
                    [0., 2., 3., 0.],
                    [6., 0., 3., 0.],
                ] {
                    let frame = sample(dpr, widths, COLORS);
                    let count = widths.iter().filter(|w| **w > 0.).count() * 3;
                    let g = Group::read(&frame.commands).unwrap();
                    assert_eq!(g.widths, widths);
                    assert_eq!(g.command_count, count);
                    assert!(Group::read(&frame.commands[..count - 1]).is_none());
                    let verify = |img: tiny_skia::Pixmap| {
                        for (side, (x, y)) in [(48., 9.), (87., 28.), (48., 47.), (9., 28.)]
                            .into_iter()
                            .enumerate()
                        {
                            let pixel = img.pixel((x * dpr) as u32, (y * dpr) as u32).unwrap();
                            // 两端的独立整帧入口都从不透明白色画布开始。
                            let expected = if widths[side] > 0. {
                                COLORS[side]
                            } else {
                                [255; 4]
                            };
                            assert_eq!(
                                [pixel.red(), pixel.green(), pixel.blue(), pixel.alpha()],
                                expected,
                                "边 {side} {widths:?} DPR {dpr}"
                            );
                        }
                        let marker = img.pixel((36. * dpr) as u32, (24. * dpr) as u32).unwrap();
                        assert_eq!(
                            [marker.red(), marker.green(), marker.blue(), marker.alpha()],
                            MARK
                        );
                    };
                    let fonts = FontRegistry::new();
                    verify(crate::painter::draw(&frame, &fonts).unwrap());
                    #[cfg(all(windows, feature = "windows-skia"))]
                    verify(crate::skia_painter::draw(&frame, &fonts).unwrap());
                }
            }
        });
    }

    #[test]
    fn a_transparent_nonzero_side_cannot_be_omitted_from_a_rounded_ring() {
        for alpha in [0, 128] {
            for index in 0..4 {
                let mut colors = COLORS;
                colors[index][3] = alpha;
                let frame = sample(1.5, [6., 2., 3., 2.], colors);
                let mut commands = frame.commands;
                // 半透明边仍是有效成员，移除它以后不能让下一条绘制命令填补空位。
                if alpha != 0 {
                    assert_eq!(Group::read(&commands).unwrap().colors, colors);
                    commands.drain(index * 3..index * 3 + 3);
                }
                assert!(Group::read(&commands).is_none());
            }
        }
    }
}
