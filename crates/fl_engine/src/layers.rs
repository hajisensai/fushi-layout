//! CPU 端的圆角边框、溢出裁剪与图层合成。输入坐标、圆角和边框宽度均为 CSS px。
use fl_engine::style::inset_radii;
use tiny_skia::{FillRule, Mask, Paint, PathBuilder, Pixmap, PixmapPaint, Transform};

type Bounds = [f64; 4];
type Radii = [[f64; 2]; 4];

/// 设备像素对齐只做一次。用同一条曲线构造背景、边框环和裁剪蒙版。
fn contour(path: &mut PathBuilder, dpr: f64, [x, y, w, h]: Bounds, radii: Radii) -> bool {
    let px = |v: f64| (v * dpr).round() as f32;
    let (l, t, r, b) = (px(x), px(y), px(x + w), px(y + h));
    if ![l, t, r, b].iter().all(|n| n.is_finite()) || l >= r || t >= b {
        return false;
    }
    // 三次贝塞尔曲线近似四分之一椭圆。控制点在端点切线上，距离为 4/3*tan(π/8) 倍半径。
    const K: f32 = 0.552_284_8;
    let [[lx, ly], [rx, ry], [bx, by], [ax, ay]] = radii.map(|[u, v]| {
        if u > 0. && v > 0. {
            [((u * dpr) as f32).min(r - l), ((v * dpr) as f32).min(b - t)]
        } else {
            [0., 0.]
        }
    });
    path.move_to(l + lx, t);
    path.line_to(r - rx, t);
    if rx > 0. {
        path.cubic_to(r - rx + K * rx, t, r, t + ry - K * ry, r, t + ry);
    }
    path.line_to(r, b - by);
    if bx > 0. {
        path.cubic_to(r, b - by + K * by, r - bx + K * bx, b, r - bx, b);
    }
    path.line_to(l + ax, b);
    if ax > 0. {
        path.cubic_to(l + ax - K * ax, b, l, b - ay + K * ay, l, b - ay);
    }
    path.line_to(l, t + ly);
    if lx > 0. {
        path.cubic_to(l, t + ly - K * ly, l + lx - K * lx, t, l + lx, t);
    }
    path.close();
    true
}

/// 宽度顺序为上、右、下、左。用奇偶填充一次性画环，半透明角上不会叠色。
pub(crate) fn round_rect(
    surface: &mut Pixmap,
    dpr: f64,
    bounds: Bounds,
    radii: Radii,
    widths: Option<[f64; 4]>,
    color: [u8; 4],
) {
    let mut builder = PathBuilder::new();
    if color[3] == 0 || !contour(&mut builder, dpr, bounds, radii) {
        return;
    }
    if let Some([t, r, b, l]) = widths {
        let [x, y, w, h] = bounds;
        contour(
            &mut builder,
            dpr,
            [x + l, y + t, w - l - r, h - t - b],
            inset_radii(radii, [t, r, b, l]),
        );
    }
    if let Some(path) = builder.finish() {
        let mut paint = Paint::default();
        paint.set_color_rgba8(color[0], color[1], color[2], color[3]);
        surface.fill_path(
            &path,
            &paint,
            FillRule::EvenOdd,
            Transform::identity(),
            None,
        );
    }
}

/// 对整幅同尺寸图层做预乘 RGBA 的 source-over。与 Chromium CPU 上的不透明跨度
/// 一致，将 8 位透明度换成 0..=256 的定点权重，只在混合之后舍弃小数位。
fn blend_layer(surface: &mut Pixmap, child: &Pixmap, alpha: u32, mask: Option<&Mask>) {
    for (i, (dst, src)) in surface
        .data_mut()
        .chunks_exact_mut(4)
        .zip(child.data().chunks_exact(4))
        .enumerate()
    {
        if src[3] == 0 {
            continue;
        }
        let coverage = mask.map_or(255, |m| u32::from(m.data()[i]));
        let a = (alpha * coverage + 127) / 255;
        if a == 0 {
            continue;
        }
        if src[3] == 255 && dst[3] == 255 {
            let w = a + 1;
            for c in 0..3 {
                dst[c] = ((u32::from(src[c]) * w + u32::from(dst[c]) * (256 - w)) >> 8) as u8;
            }
        } else {
            // 透明层的预乘颜色和 A 通道做同一计算，避免多次嵌套丢失覆盖率。
            let inverse = 255 * 255 - u32::from(src[3]) * a;
            for c in 0..4 {
                let sum = u32::from(src[c]) * a * 255 + u32::from(dst[c]) * inverse;
                dst[c] = ((sum + 32512) / 65025) as u8;
            }
        }
    }
}

/// 先合并同一图层内的所有子项，最后只对整个图层应用一次透明度。
pub(crate) fn composite(
    surface: &mut Pixmap,
    child: &Pixmap,
    dpr: f64,
    opacity: f64,
    clip: Option<(Bounds, Radii)>,
) {
    if !opacity.is_finite() || opacity <= 0. {
        return;
    }
    let mask = if let Some((bounds, radii)) = clip {
        let mut builder = PathBuilder::new();
        if !contour(&mut builder, dpr, bounds, radii) {
            return;
        }
        let Some(path) = builder.finish() else { return };
        let Some(mut mask) = Mask::new(surface.width(), surface.height()) else {
            return;
        };
        mask.fill_path(&path, FillRule::Winding, true, Transform::identity());
        Some(mask)
    } else {
        None
    };
    let alpha = (opacity.min(1.) * 255.).round() as u32;
    if alpha == 0 {
        return;
    }
    if alpha < 255 && surface.width() == child.width() && surface.height() == child.height() {
        blend_layer(surface, child, alpha, mask.as_ref());
        return;
    }
    let paint = PixmapPaint {
        opacity: opacity.min(1.) as f32,
        ..Default::default()
    };
    surface.draw_pixmap(
        0,
        0,
        child.as_ref(),
        &paint,
        Transform::identity(),
        mask.as_ref(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elliptical_ring_respects_asymmetric_widths() {
        let mut surface = Pixmap::new(40, 40).unwrap();
        round_rect(
            &mut surface,
            2.,
            [2., 2., 16., 16.],
            [[6., 4.]; 4],
            Some([1., 2., 3., 4.]),
            [255, 0, 0, 128],
        );
        let alpha = |x, y| surface.pixel(x, y).unwrap().alpha();
        assert_eq!(alpha(4, 4), 0);
        assert_eq!(alpha(20, 5), 128);
        assert_eq!(alpha(20, 6), 0);
        assert_eq!(alpha(31, 20), 0);
        assert_eq!(alpha(32, 20), 128);
        assert_eq!(alpha(20, 29), 0);
        assert_eq!(alpha(20, 30), 128);
        assert_eq!(alpha(11, 20), 128);
        assert_eq!(alpha(12, 20), 0);
    }

    #[test]
    fn clipped_group_applies_opacity_once() {
        let mut surface = Pixmap::new(32, 32).unwrap();
        let mut child = surface.clone();
        child.fill(tiny_skia::Color::WHITE);
        round_rect(
            &mut child,
            1.,
            [10., 0., 20., 32.],
            [[0.; 2]; 4],
            None,
            [255, 0, 0, 255],
        );
        composite(
            &mut surface,
            &child,
            1.,
            0.5,
            Some(([2., 2., 28., 28.], [[10., 10.]; 4])),
        );
        let pixel = |x, y| surface.pixel(x, y).unwrap();
        assert_eq!(pixel(1, 16).alpha(), 0);
        assert_eq!(pixel(2, 2).alpha(), 0);
        assert_eq!(pixel(16, 16).green(), 0);
        assert_eq!(pixel(6, 16).green(), pixel(16, 16).alpha());
        assert!((127..=128).contains(&pixel(16, 16).alpha()));
        assert!(surface
            .pixels()
            .iter()
            .any(|p| (1..127).contains(&p.alpha())));
    }

    #[test]
    fn group_opacity_matches_premultiplied_source_over() {
        let mut surface = Pixmap::new(2, 1).unwrap();
        let mut child = surface.clone();
        surface
            .data_mut()
            .copy_from_slice(&[86, 58, 126, 255, 0, 0, 0, 0]);
        child
            .data_mut()
            .copy_from_slice(&[187, 61, 30, 255, 0, 0, 128, 128]);
        composite(&mut surface, &child, 1., 0.5, None);
        assert_eq!(surface.data(), &[136, 59, 77, 255, 0, 0, 64, 64]);
    }

    #[test]
    fn empty_clip_is_not_an_unclipped_draw() {
        let mut surface = Pixmap::new(4, 4).unwrap();
        let mut child = surface.clone();
        child.fill(tiny_skia::Color::WHITE);
        composite(
            &mut surface,
            &child,
            1.,
            1.,
            Some(([0., 0., 0., 4.], [[0.; 2]; 4])),
        );
        composite(&mut surface, &child, 1., 0., None);
        assert!(surface.pixels().iter().all(|p| p.alpha() == 0));
        composite(&mut surface, &child, 1., 1., None);
        assert_eq!(surface.data(), child.data());
    }
}
