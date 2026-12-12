//! CSS Backgrounds 3 盒阴影。外阴影挖去边框盒，内阴影只在内边距盒中可见。
//! 仅在请求绘制帧时栅格化，借用既有图片资源表，不在 L1 路径生成蒙版或编码图片。
use super::{
    eval_length_px, split_top_level, split_top_level_ws, CascadedColor, ComputedStyle,
    LengthContext,
};
use crate::{
    fragments::Rect,
    frame::{Radii, Scene},
    images::MAX_PIXELS,
};
use tiny_skia::Pixmap;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Shadow {
    inset: bool,
    lengths: [f64; 4],
    color: CascadedColor,
}

fn parse_one(input: &str, ctx: LengthContext) -> Option<Shadow> {
    let mut inset = false;
    let mut color = None;
    let mut lengths = [0.; 4];
    let mut count = 0;
    let mut closed = false;
    for token in split_top_level_ws(input) {
        if token.eq_ignore_ascii_case("inset") {
            if inset {
                return None;
            }
            inset = true;
        } else if let Some(c) = CascadedColor::parse(token) {
            if color.replace(c).is_some() {
                return None;
            }
        } else {
            if closed || count >= 4 {
                return None;
            }
            let px = eval_length_px(token, ctx)?;
            if !px.is_finite() || (count == 2 && px < 0. && !token.contains('(')) {
                return None;
            }
            lengths[count] = if count == 2 { px.max(0.) } else { px };
            count += 1;
            continue;
        }
        // 颜色与 inset 可以在长度序列之前或之后，但不能把长度序列拆开。
        closed = count > 0;
    }
    (count >= 2).then_some(Shadow {
        inset,
        lengths,
        color: color.unwrap_or(CascadedColor::Current),
    })
}

pub(super) fn apply(
    style: &mut ComputedStyle,
    parent: &ComputedStyle,
    key: &str,
    val: &str,
    ctx: LengthContext,
) -> bool {
    if key != "box-shadow" {
        return false;
    }
    match val.to_ascii_lowercase().as_str() {
        "none" | "initial" | "unset" => style.shadows.clear(),
        "inherit" => style.shadows.clone_from(&parent.shadows),
        _ => {
            let entries = split_top_level(val, b',');
            if entries.len() <= 64 {
                if let Some(list) = entries
                    .into_iter()
                    .map(|v| parse_one(v, ctx))
                    .collect::<Option<Vec<_>>>()
                {
                    style.shadows = list;
                }
            }
        }
    }
    true
}

/// 画布坐标中的边界。先和视口相交，避免离屏的大偏移导致分配巨幅图片。
#[derive(Clone, Copy)]
struct Shape {
    bounds: [f64; 4],
    radii: Radii,
}
impl Shape {
    fn source(self, offset: [f64; 2], spread: f64) -> Self {
        let [l, t, r, b] = self.bounds;
        let [x, y] = offset;
        let radii = self.radii.map(|pair| {
            pair.map(|v| {
                // CSS Backgrounds §4.2：当圆角比扩张量小时，按三次曲线过渡至直角。
                let delta = if v < spread {
                    spread * (1. - (1. - v / spread).powi(3))
                } else {
                    spread
                };
                (v + delta).max(0.)
            })
        });
        Self {
            bounds: [
                l + x - spread,
                t + y - spread,
                r + x + spread,
                b + y + spread,
            ],
            radii,
        }
    }

    /// 求给定扫描线与圆角矩形的交区间。
    fn span(self, y: f64) -> (f64, f64) {
        let [l, t, r, b] = self.bounds;
        let inset = |[rx, ry]: [f64; 2], d: f64| {
            if d >= ry || ry == 0. {
                0.
            } else {
                rx * (1. - (1. - (1. - d / ry).powi(2)).max(0.).sqrt())
            }
        };
        let [tl, tr, br, bl] = self.radii;
        (
            l + inset(tl, y - t).max(inset(bl, b - y)),
            r - inset(tr, y - t).max(inset(br, b - y)),
        )
    }

    fn mask(self, [x, y]: [f64; 2], w: usize, h: usize) -> Vec<u8> {
        let [l, t, r, b] = self.bounds;
        let mut mask = vec![0; w * h];
        if l >= r || t >= b {
            return mask;
        }
        let mut row = vec![0f32; w];
        for (i, dst) in mask.chunks_exact_mut(w).enumerate() {
            let yy = y + i as f64;
            if yy >= b || yy + 1. <= t {
                continue;
            }
            // 亚像素行横向按面积积分，不把 CSS 半像素边缘截断。
            row.fill(0.);
            let top = t.max(yy);
            let step = (b.min(yy + 1.) - top) / 4.;
            for n in 0..4 {
                let (start, end) = self.span(top + (f64::from(n) + 0.5) * step);
                let left = (start - x).max(0.);
                let right = (end - x).min(w as f64);
                if left >= right {
                    continue;
                }
                for (j, amount) in row
                    .iter_mut()
                    .enumerate()
                    .take(right.ceil() as usize)
                    .skip(left as usize)
                {
                    let area = (right.min(j as f64 + 1.) - left.max(j as f64)) * step;
                    *amount += (area * 255.) as f32;
                }
            }
            for (target, alpha) in dst.iter_mut().zip(&row) {
                *target = alpha.round() as u8;
            }
        }
        mask
    }
}

/// 三次盒式卷积近似高斯模糊，标准差为 CSS blur 的一半。偶数窗口左右交错，
/// 第三次补为奇数以免阴影中心漂移。滑窗加减使耗时与像素数量成正比。
fn blur(mask: &mut [u8], w: usize, h: usize, diameter: usize) {
    if diameter <= 1 {
        return;
    }
    let k = diameter / 2;
    let windows = if diameter % 2 == 0 {
        [(k, k - 1), (k - 1, k), (k, k)]
    } else {
        [(k, k); 3]
    };
    let mut temp = vec![0; mask.len()];
    for (left, right) in windows {
        for (src, dst) in mask.chunks_exact(w).zip(temp.chunks_exact_mut(w)) {
            filter_line(src, dst, 1, w, left, right);
        }
        for x in 0..w {
            filter_line(&temp[x..], &mut mask[x..], w, h, left, right);
        }
    }
}
fn filter_line(src: &[u8], dst: &mut [u8], step: usize, n: usize, left: usize, right: usize) {
    let count = (left + right + 1) as u32;
    let mut sum: u32 = (0..n.min(right + 1))
        .map(|i| u32::from(src[i * step]))
        .sum();
    for i in 0..n {
        dst[i * step] = ((sum + count / 2) / count) as u8;
        if i >= left {
            sum -= u32::from(src[(i - left) * step]);
        }
        if i + right + 1 < n {
            sum += u32::from(src[(i + right + 1) * step]);
        }
    }
}

/// 从外阴影中移除肯定完全透明的大块中心。四个带互不重叠，在滤波前各自补足采样区。
#[derive(Clone, Copy)]
enum Band {
    Top,
    Bottom,
    Left,
    Right,
    Whole,
}

struct Tile {
    hole: Shape,
    cast: Shape,
    bounds: [f64; 4],
    diameter: usize,
    inset: bool,
    color: [u8; 4],
}

impl Tile {
    fn render(&self, dpr: f64) -> Result<Option<(Rect, Pixmap)>, String> {
        let [x, y, r, b] = self.bounds;
        if x >= r || y >= b {
            return Ok(None);
        }
        let (width, height) = ((r - x) as u32, (b - y) as u32);
        let halo = 3 * (self.diameter / 2);
        let w = width as usize + 2 * halo;
        let h = height as usize + 2 * halo;
        if w.checked_mul(h)
            .is_none_or(|area| area > MAX_PIXELS as usize)
        {
            return Err("阴影采样区超出图片像素上限".into());
        }
        let mut mask = self.cast.mask([x - halo as f64, y - halo as f64], w, h);
        blur(&mut mask, w, h, self.diameter);
        let clip = self.hole.mask([x, y], width as usize, height as usize);
        let mut image = Pixmap::new(width, height).ok_or("无法分配阴影图片")?;
        // 先将阴影色预乘，再用相同的覆盖率缩放四个通道。先量化 alpha 后
        // 重新乘颜色会使深色背景上的极淡阴影反而出现亮边。
        let mut premul = self.color;
        for c in &mut premul[..3] {
            *c = ((u32::from(*c) * u32::from(self.color[3]) + 127) / 255) as u8;
        }
        let mut visible = false;
        for (i, p) in image.data_mut().chunks_exact_mut(4).enumerate() {
            let row = i / width as usize;
            let col = i % width as usize;
            let a = u32::from(mask[(row + halo) * w + halo + col]);
            let c = u32::from(clip[i]);
            let coverage = if self.inset {
                (255 - a) * c
            } else {
                a * (255 - c)
            };
            let weight = (coverage + 127) / 255 + 1;
            for (dst, channel) in p.iter_mut().zip(premul) {
                *dst = ((weight * u32::from(channel)) >> 8) as u8;
            }
            visible |= p[3] != 0;
        }
        let rect = Rect {
            x: x / dpr,
            y: y / dpr,
            width: (r - x) / dpr,
            height: (b - y) / dpr,
        };
        Ok(visible.then_some((rect, image)))
    }
}

impl Shadow {
    fn tile(
        self,
        hole: Shape,
        band: Band,
        color: [u8; 4],
        dpr: f64,
        viewport: [f64; 2],
    ) -> Result<Option<(Rect, Pixmap)>, String> {
        let [ox, oy, blur, spread] = self.lengths.map(|v| v * dpr);
        // 三次均值卷积的等效窗口约为 3·sqrt(2π)·σ / 4。
        let diameter = (blur * 0.5 * (3. * std::f64::consts::TAU.sqrt() / 4.)).round();
        if ![ox, oy, spread, diameter].iter().all(|v| v.is_finite()) || diameter > 1024. {
            return Err("阴影参数或模糊半径超出支持范围".into());
        }
        let hole = Shape {
            bounds: hole.bounds.map(|v| v * dpr),
            radii: hole.radii.map(|rr| rr.map(|v| v * dpr)),
        };
        let cast = hole.source([ox, oy], if self.inset { -spread } else { spread });
        let halo = 3. * (diameter / 2.).floor();
        let [l, t, r, b] = hole.bounds;
        let [sl, st, sr, sb] = cast.bounds;
        if !self.inset && (sl >= sr || st >= sb) {
            return Ok(None);
        }
        let [mut x, mut y, mut end_x, mut end_y] = if self.inset {
            hole.bounds
        } else {
            [sl - halo, st - halo, sr + halo, sb + halo]
        };
        let [tl, tr, br, bl] = hole.radii;
        let top = (t + tl[1].max(tr[1])).ceil();
        let bottom = (b - bl[1].max(br[1])).floor().max(top);
        match band {
            Band::Whole => {}
            Band::Top => end_y = end_y.min(top),
            Band::Bottom => y = y.max(bottom),
            Band::Left | Band::Right => {
                y = y.max(top);
                end_y = end_y.min(bottom);
                if matches!(band, Band::Left) {
                    end_x = end_x.min(l.ceil());
                } else {
                    x = x.max(r.floor().max(l.ceil()));
                }
            }
        }
        let [vw, vh] = viewport.map(|v| (v * dpr).round());
        let bounds = [
            x.floor().max(0.),
            y.floor().max(0.),
            end_x.ceil().min(vw),
            end_y.ceil().min(vh),
        ];
        Tile {
            hole,
            cast,
            bounds,
            diameter: diameter as usize,
            inset: self.inset,
            color,
        }
        .render(dpr)
    }
}

pub(crate) fn enqueue(scene: &mut Scene, style: &ComputedStyle, rect: Rect, inset: bool) {
    if style.shadows.is_empty() || rect.width <= 0. || rect.height <= 0. {
        return;
    }
    let [t, r, b, l] = if inset { style.border_width } else { [0.; 4] };
    let radii = if inset {
        style.resolved_padding_radii(rect.width, rect.height)
    } else {
        style.resolved_border_radii(rect.width, rect.height)
    };
    let bounds = [
        rect.x + l,
        rect.y + t,
        rect.x + rect.width - r,
        rect.y + rect.height - b,
    ]
    .map(|v| (v + 0.5).floor());
    let hole = Shape { bounds, radii };
    let bands: &[Band] = if inset {
        &[Band::Whole]
    } else {
        &[Band::Top, Band::Bottom, Band::Left, Band::Right]
    };
    for &shadow in style.shadows.iter().rev().filter(|s| s.inset == inset) {
        let color = shadow.color.resolve(style.color);
        if color[3] == 0 {
            continue;
        }
        for &band in bands {
            scene.raster(move |dpr, viewport| shadow.tile(hole, band, color, dpr, viewport));
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        dom::DomTree,
        frame::{Command, Frame},
        images::Image,
        pipeline::{render_parsed_frame, Axes},
        render_html,
        style::MatrixInjection,
        RenderOptions,
    };
    use std::path::Path;

    fn opts(dpr: f64) -> RenderOptions {
        RenderOptions {
            case_id: "shadow".into(),
            viewport_width: 100.,
            viewport_height: 90.,
            device_pixel_ratio: dpr,
            font_size_px: 16.,
            line_height: "normal".into(),
            matrix_injection: MatrixInjection::Layer,
            hyphen_data_dir: None,
        }
    }

    fn render(css: &str, dpr: f64) -> Result<Frame, String> {
        let html=format!("<!doctype html><style>body{{margin:20px}} div{{width:40px;height:30px;{css}}}</style><div></div>");
        render_parsed_frame(
            DomTree::parse_document(&html),
            Path::new("."),
            &opts(dpr),
            &Axes::default(),
        )
        .map(|(_, _, f)| f)
    }

    fn pixel(frame: &Frame, x: f64, y: f64) -> Vec<[u8; 4]> {
        let mut colors = Vec::new();
        for op in &frame.commands {
            let Command::Image { resource, rect } = op else {
                continue;
            };
            let [px, py] = [x - rect.x, y - rect.y].map(|v| (v * frame.dpr).floor() as i32);
            if px < 0 || py < 0 {
                continue;
            }
            let [w, h] = [rect.width, rect.height].map(|v| (v * frame.dpr).round() as u32);
            if px as u32 >= w || py as u32 >= h {
                continue;
            }
            let image = Image::from_data_url(&frame.images[*resource]).unwrap();
            let bitmap = image.native_png(w, h).unwrap();
            if let Some(c) = bitmap
                .pixel(px as u32, py as u32)
                .filter(|c| c.alpha() != 0)
            {
                colors.push([c.red(), c.green(), c.blue(), c.alpha()]);
            }
        }
        colors
    }

    #[test]
    fn outsets_are_back_to_front_and_the_inside_stays_clear() {
        for dpr in [1., 1.5, 2., 3.] {
            let frame=render("color:blue;box-shadow:currentColor 5px 3px, 6px 2px red;box-shadow:4px 3px red,1px 1px -2px blue",dpr).unwrap();
            assert_eq!(
                pixel(&frame, 62., 30.),
                vec![[255, 0, 0, 255], [0, 0, 255, 255]]
            );
            assert!(pixel(&frame, 59., 30.).is_empty());
            assert!(pixel(&frame, 22., 51.).is_empty());
        }
    }

    #[test]
    fn inset_shadow_is_above_background_and_within_padding_box() {
        let f = render(
            "box-shadow:inset 4px 0 green,0 0 0 3px blue; border:2px solid red;background:#ff0",
            2.,
        )
        .unwrap();
        assert_eq!(pixel(&f, 19., 31.), vec![[0, 0, 255, 255]]);
        assert!(pixel(&f, 21., 31.).is_empty());
        assert_eq!(pixel(&f, 23., 31.), vec![[0, 128, 0, 255]]);
        assert!(pixel(&f, 28., 31.).is_empty());
        let bg = f
            .commands
            .iter()
            .position(|cmd| {
                matches!(
                    cmd,
                    Command::Box {
                        color: [255, 255, 0, 255],
                        ..
                    }
                )
            })
            .unwrap();
        let stroke = f
            .commands
            .iter()
            .position(|cmd| {
                matches!(
                    cmd,
                    Command::Box {
                        color: [255, 0, 0, 255],
                        ..
                    }
                )
            })
            .unwrap();
        assert!(matches!(f.commands[bg + 1], Command::Image { .. }));
        assert!(stroke > bg + 1);
        assert!(matches!(f.commands[bg - 1], Command::Image { .. }));
    }

    #[test]
    fn rounded_blur_bands_do_not_overlap_or_hide_the_corners() {
        let f = render(
            "border-radius:10px;box-shadow:0 0 6px 2px rgba(40,60,80,.5)",
            2.,
        )
        .unwrap();
        assert!(pixel(&f, 30., 25.).is_empty());
        assert!(!pixel(&f, 21., 21.).is_empty());
        let near = pixel(&f, 60., 35.)[0][3];
        let far = pixel(&f, 65., 35.)[0][3];
        assert!(
            near > far && far > 0 && near <= 128,
            "near={near}, far={far}"
        );
        let line: Vec<_> = (29..32).map(|y| pixel(&f, 60., f64::from(y))).collect();
        assert!(line.iter().all(|p| p.len() == 1));
        // 圆角交界处本来有亮度梯度，验证拼接与一次性卷积的整幅蒙版逐像素相等。
        let hole = super::Shape {
            bounds: [20., 20., 60., 50.],
            radii: [[10., 10.]; 4],
        };
        let color = [40, 60, 80, 128];
        let shadow = super::Shadow {
            inset: false,
            lengths: [0., 0., 6., 2.],
            color: super::CascadedColor::Absolute(color),
        };
        let (region, expected) = shadow
            .tile(hole, super::Band::Whole, color, f.dpr, f.viewport)
            .unwrap()
            .unwrap();
        let mut stitched = vec![0; expected.pixels().len()];
        let mut seen = vec![false; stitched.len()];
        for cmd in &f.commands {
            let Command::Image { resource, rect } = cmd else {
                continue;
            };
            let [x, y, w, h] = [
                rect.x - region.x,
                rect.y - region.y,
                rect.width,
                rect.height,
            ]
            .map(|n| (n * f.dpr).round() as usize);
            let image = Image::from_data_url(&f.images[*resource]).unwrap();
            let tile = image.native_png(w as u32, h as u32).unwrap();
            for (j, c) in tile.pixels().iter().enumerate() {
                let i = (y + j / w) * expected.width() as usize + x + j % w;
                assert!(!seen[i], "分片重叠");
                seen[i] = true;
                stitched[i] = c.alpha();
            }
        }
        for (i, c) in expected.pixels().iter().enumerate() {
            assert_eq!(stitched[i], c.alpha(), "分片与整幅模糊结果不一致，像素 {i}");
        }
    }

    #[test]
    fn geometry_only_never_materializes_oversize_shadow() {
        let html =
            "<!doctype html><div style='width:30px;height:20px;box-shadow:0 0 10000px'></div>";
        assert!(render_html(html, Path::new("."), &opts(3.)).is_ok());
        assert!(render("box-shadow:0 0 10000px", 3.).is_err());
        assert!(render("box-shadow:200000px 0 red", 3.)
            .unwrap()
            .images
            .is_empty());
        assert!(render("box-shadow:0 0 transparent", 3.)
            .unwrap()
            .images
            .is_empty());
    }
}
