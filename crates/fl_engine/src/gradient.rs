//! 线性渐变在最终定位后按设备像素采样，沿用 fl-display/1 的内嵌图片资源。
//! 颜色停止点规则见 CSS Images 3 §3.4，透明通道按预乘 sRGB 插值。
use super::{
    parse_length_percentage, split_top_level, split_top_level_ws, CascadedColor, ComputedStyle,
    LengthContext, LengthPercentage,
};
use crate::{
    fragments::Rect,
    frame::{Radii, Scene},
    images::MAX_PIXELS,
};
use tiny_skia::Pixmap;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Gradient {
    direction: Direction,
    stops: Vec<(CascadedColor, Option<LengthPercentage>)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Direction {
    Angle(f64),
    Corner(f64, f64),
}

fn direction(s: &str) -> Option<Direction> {
    let s = s.trim().to_ascii_lowercase();
    if s == "0" {
        return Some(Direction::Angle(0.));
    }
    if let Some(tail) = s.strip_prefix("to ") {
        let (mut x, mut y) = (0., 0.);
        for side in tail.split_ascii_whitespace() {
            match side {
                "left" if x == 0. => x = -1.,
                "right" if x == 0. => x = 1.,
                "top" if y == 0. => y = -1.,
                "bottom" if y == 0. => y = 1.,
                _ => return None,
            }
        }
        return Some(Direction::Corner(x, y));
    }
    for (unit, scale) in [
        ("deg", 1.),
        ("grad", 0.9),
        ("turn", 360.),
        ("rad", 180. / std::f64::consts::PI),
    ] {
        if let Some(n) = s.strip_suffix(unit) {
            let v = n.parse::<f64>().ok()? * scale;
            return v
                .is_finite()
                .then_some(Direction::Angle(v.rem_euclid(360.)));
        }
    }
    None
}

impl Gradient {
    fn parse(raw: &str, ctx: LengthContext) -> Option<Self> {
        let (name, args) = raw.split_once('(')?;
        if !name.eq_ignore_ascii_case("linear-gradient") {
            return None;
        }
        let parts = split_top_level(args.strip_suffix(')')?, b',');
        let dir = direction(parts.first()?);
        let mut stops = Vec::new();
        let colors = &parts[usize::from(dir.is_some())..];
        if colors.len() < 2 {
            return None;
        }
        for part in colors {
            let fields = split_top_level_ws(part);
            let color = CascadedColor::parse(fields.first()?)?;
            match fields.len() {
                1 => stops.push((color, None)),
                2 | 3 => {
                    for field in &fields[1..] {
                        stops.push((color, Some(parse_length_percentage(field, ctx)?)));
                    }
                }
                _ => return None,
            }
        }
        Some(Self {
            direction: dir.unwrap_or(Direction::Angle(180.)),
            stops,
        })
    }

    fn ramp(&self, current: [u8; 4], size: f64) -> Vec<(f64, [f64; 4])> {
        let mut out = Vec::with_capacity(self.stops.len());
        let mut anchor = 0;
        for (i, (color, pos)) in self.stops.iter().enumerate() {
            let [r, g, b, a] = color.resolve(current).map(f64::from);
            let alpha = a / 255.;
            out.push((0., [r * alpha, g * alpha, b * alpha, a]));
            let offset = match pos {
                Some(p) => p.resolve(Some(size)),
                None if i == 0 => 0.,
                None if i + 1 == self.stops.len() => size,
                None => continue,
            };
            if i == 0 {
                out[0].0 = offset;
                continue;
            }
            let start = out[anchor].0;
            let step = (offset - start).max(0.) / (i - anchor) as f64;
            for (k, stop) in out[anchor + 1..=i].iter_mut().enumerate() {
                stop.0 = start + step * (k + 1) as f64;
            }
            anchor = i;
        }
        out
    }
}

pub(super) fn apply(
    style: &mut ComputedStyle,
    parent: &ComputedStyle,
    key: &str,
    val: &str,
    ctx: LengthContext,
) -> bool {
    if !matches!(key, "background-image" | "background") {
        return false;
    }
    let mut fill = None;
    let image = match val.to_ascii_lowercase().as_str() {
        "inherit" => parent.gradient.clone(),
        "initial" | "none" | "unset" => None,
        _ => {
            let mut gradient = None;
            for part in split_top_level_ws(val) {
                if let Some(g) = Gradient::parse(part, ctx) {
                    if gradient.is_some() {
                        return true;
                    }
                    gradient = Some(g);
                } else if key == "background" && fill.is_none() {
                    let Some(c) = CascadedColor::parse(part) else {
                        return false;
                    };
                    fill = Some(c);
                } else {
                    return false;
                }
            }
            gradient
        }
    };
    style.gradient = image;
    if key == "background" {
        style.background_paint = if val.eq_ignore_ascii_case("inherit") {
            parent.background_paint
        } else {
            fill.unwrap_or(CascadedColor::Absolute([0; 4]))
        };
    }
    true
}

// 设备坐标上的 8×8 Bayer 有序抖动。采用与 Skia 相同的格点次序。
// https://github.com/google/skia/blob/main/src/opts/SkRasterPipeline_opts.h
fn dither(x: u32, y: u32) -> f64 {
    const QUADRANT: [[u32; 2]; 2] = [[0, 3], [2, 1]];
    let mut rank = 0;
    for bit in 0..3 {
        rank = rank * 4 + QUADRANT[((y >> bit) & 1) as usize][((x >> bit) & 1) as usize];
    }
    (f64::from(rank) + 0.5) / 64. - 0.5
}

fn sample(ramp: &[(f64, [f64; 4])], t: f64) -> [f64; 4] {
    let end = ramp.partition_point(|s| s.0 <= t);
    if end == 0 {
        return ramp[0].1;
    }
    let (start, a) = ramp[end - 1];
    if end == ramp.len() {
        return a;
    }
    let (stop, b) = ramp[end];
    let k = (t - start) / (stop - start);
    std::array::from_fn(|i| a[i] + k * (b[i] - a[i]))
}

pub(crate) fn enqueue(
    scene: &mut Scene,
    style: &ComputedStyle,
    rect: Rect,
    radii: Radii,
    transformed: bool,
) {
    let Some(g) = style.gradient.clone() else {
        return;
    };
    let current = style.color;
    let [top, right, bottom, left] = style.border_width;
    scene.raster(move |dpr, viewport| {
        // 背景定位区默认为 padding-box，裁剪区为 border-box。裁掉视口外区域时保留原渐变相位。
        let snap = |p: f64| if transformed { p } else { (p + 0.5).floor() };
        let x0 = snap(rect.x + left);
        let y0 = snap(rect.y + top);
        let w = snap(rect.x + rect.width - right) - x0;
        let h = snap(rect.y + rect.height - bottom) - y0;
        if !(w > 0. && h > 0.) {
            return Ok(None);
        }
        let [x, y] = [snap(rect.x), snap(rect.y)].map(|v| (v * dpr).floor().max(0.) as u32);
        let right = (snap(rect.x + rect.width).min(viewport[0]) * dpr).ceil() as u32;
        let bottom = (snap(rect.y + rect.height).min(viewport[1]) * dpr).ceil() as u32;
        if x >= right || y >= bottom {
            return Ok(None);
        }
        let (iw, ih) = (right - x, bottom - y);
        if u64::from(iw) * u64::from(ih) > MAX_PIXELS {
            return Err("渐变超出像素预算".into());
        }
        let mut image = Pixmap::new(iw, ih).ok_or("渐变图片分配失败")?;
        let (dx, dy) = match g.direction {
            Direction::Angle(degrees) => {
                let (sin, cos) = degrees.to_radians().sin_cos();
                (sin, -cos)
            }
            Direction::Corner(a, b) => {
                let n = (a * h).hypot(b * w);
                (a * h / n, b * w / n)
            }
        };
        let length = dx.abs() * w + dy.abs() * h;
        let ramp = g.ramp(current, length);
        let [l, t, r, b] = [rect.x, rect.y, rect.x + rect.width, rect.y + rect.height].map(snap);
        let rounded = radii.iter().any(|&[u, v]| u > 0. && v > 0.);
        for (row, bytes) in image
            .data_mut()
            .chunks_exact_mut(iw as usize * 4)
            .enumerate()
        {
            let py = y + row as u32;
            let v = (f64::from(py) + 0.5) / dpr;
            let base = length * 0.5 + ((v - y0).rem_euclid(h) - h * 0.5) * dy;
            let flat = (dx.abs() < 1e-10).then(|| sample(&ramp, base));
            for (col, dst) in bytes.chunks_exact_mut(4).enumerate() {
                let px = x + col as u32;
                let u = (f64::from(px) + 0.5) / dpr;
                let mut coverage = 1.;
                if rounded {
                    let (cx, cy, corner) = match (u < (l + r) * 0.5, v < (t + b) * 0.5) {
                        (true, true) => (u - l, v - t, 0),
                        (false, true) => (r - u, v - t, 1),
                        (false, false) => (r - u, b - v, 2),
                        (true, false) => (u - l, b - v, 3),
                    };
                    let [rx, ry] = radii[corner];
                    if rx > 0. && ry > 0. && cx < rx && cy < ry {
                        let distance = ((1. - cx / rx).hypot(1. - cy / ry) - 1.) * rx.min(ry);
                        coverage = (0.5 - distance * dpr).clamp(0., 1.);
                    }
                }
                let c = flat.unwrap_or_else(|| {
                    sample(&ramp, base + ((u - x0).rem_euclid(w) - w * 0.5) * dx)
                });
                let noise = dither(px, py);
                dst[3] = (c[3] * coverage).round() as u8;
                for channel in 0..3 {
                    dst[channel] = (((c[channel] + noise) * coverage).round() as u8).min(dst[3]);
                }
            }
        }
        Ok(Some((
            Rect {
                x: f64::from(x) / dpr,
                y: f64::from(y) / dpr,
                width: f64::from(iw) / dpr,
                height: f64::from(ih) / dpr,
            },
            image,
        )))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    fn gradient(css: &str) -> Option<Gradient> {
        Gradient::parse(
            css,
            LengthContext {
                em: 16.,
                root_fs: 16.,
                viewport_w: 200.,
                viewport_h: 100.,
                percent_base: None,
            },
        )
    }
    #[test]
    fn stops_use_positioning_area_and_share_missing_offsets() {
        let g =
            gradient("linear-gradient(to right, red 10px, green, blue 70%, currentColor)").unwrap();
        let r = g.ramp([5, 10, 15, 255], 100.);
        assert_eq!(
            r.iter().map(|(t, _)| *t).collect::<Vec<_>>(),
            [10., 40., 70., 100.]
        );
        assert_eq!(sample(&r, 120.), [5., 10., 15., 255.]);
        let flat = gradient("linear-gradient(white 0% 50%, black 25% 100%)")
            .unwrap()
            .ramp([0; 4], 32.);
        assert_eq!(sample(&flat, 15.)[0], 255.);
        assert_eq!(sample(&flat, 16.)[0], 0.);
    }
    #[test]
    fn interpolation_is_premultiplied_and_dither_has_no_bias() {
        let g = gradient("linear-gradient(0.5turn, rgba(255,0,0,0), blue)").unwrap();
        assert_eq!(sample(&g.ramp([0; 4], 16.), 8.), [0., 0., 127.5, 127.5]);
        let bias: f64 = (0..8).flat_map(|y| (0..8).map(move |x| dither(x, y))).sum();
        assert_eq!(bias, 0.);
        for bad in [
            "linear-gradient(red)",
            "linear-gradient(to top bottom, red,blue)",
            "linear-gradient(2px,red,black)",
            "linear-gradient(blue foo,red)",
        ] {
            assert!(gradient(bad).is_none(), "{bad}");
        }
    }
}
