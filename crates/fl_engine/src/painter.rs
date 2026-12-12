//! 仅供对照使用的 CPU 绘制端。使用布局时持有的字体实例，不查询系统字体或再次整形。
use crate::layers;
use fl_engine::{
    fonts::FontRegistry,
    fragments::Rect as Bounds,
    frame::{Clip, Command, Frame, SCHEMA},
    images::Image,
};
use rustybuzz::ttf_parser::{GlyphId, OutlineBuilder};
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Rect, Transform};

#[derive(Default)]
struct Outline(PathBuilder);
impl OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(x, y)
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(x, y)
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.0.quad_to(x1, y1, x, y)
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.0.cubic_to(x1, y1, x2, y2, x, y)
    }
    fn close(&mut self) {
        self.0.close()
    }
}

fn paint([r, g, b, a]: [u8; 4]) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color_rgba8(r, g, b, a);
    paint
}

fn rect(surface: &mut Pixmap, dpr: f64, [x, y, w, h]: [f64; 4], color: [u8; 4]) {
    // 每条边独立对齐设备像素，避免两个相邻色块之间出现缝隙。
    let px = |v: f64| (v * dpr).round() as f32;
    if let Some(r) = Rect::from_ltrb(px(x), px(y), px(x + w), px(y + h)) {
        surface.fill_rect(r, &paint(color), Transform::identity(), None);
    }
}

fn bounds(r: &Bounds) -> [f64; 4] {
    [r.x, r.y, r.width, r.height]
}

pub(crate) fn draw(frame: &Frame, fonts: &FontRegistry) -> Result<Pixmap, String> {
    if frame.schema != SCHEMA {
        return Err("未知绘制协议".into());
    }
    let dpr = frame.dpr;
    let w = (frame.viewport[0] * dpr).round() as u32;
    let h = (frame.viewport[1] * dpr).round() as u32;
    let pixels = u64::from(w) * u64::from(h);
    if w == 0 || h == 0 || pixels > 64 * 1024 * 1024 {
        return Err(format!("不可分配的画布尺寸 {w}×{h}"));
    }
    let blank = || Pixmap::new(w, h).ok_or("创建画布失败");
    let mut surface = blank()?;
    surface.fill(Color::WHITE);
    let mut stack: Vec<(Pixmap, f64, Option<&Clip>)> = Vec::new();
    let faces = frame
        .fonts
        .iter()
        .map(|key| {
            fonts
                .get(&key.family)
                .filter(|font| key.verify(font))
                .ok_or_else(|| format!("字体摘要或索引不符 {}", key.family))
        })
        .collect::<Result<Vec<_>, _>>()?;
    for item in &frame.commands {
        match item {
            Command::Push { opacity, clip } => {
                if pixels * (stack.len() as u64 + 2) > 128 * 1024 * 1024 {
                    return Err("图层内存预算不足".into());
                }
                stack.push((
                    std::mem::replace(&mut surface, blank()?),
                    *opacity,
                    clip.as_ref(),
                ));
            }
            Command::Pop => {
                let (mut parent, opacity, clip) = stack.pop().ok_or("图层栈下溢")?;
                layers::composite(
                    &mut parent,
                    &surface,
                    dpr,
                    opacity,
                    clip.map(|c| (bounds(&c.rect), c.radii)),
                );
                surface = parent;
            }
            Command::Box {
                rect: r,
                radii,
                widths,
                color,
            } => {
                if widths.is_none() && *radii == [[0.; 2]; 4] {
                    rect(&mut surface, dpr, bounds(r), *color)
                } else {
                    layers::round_rect(&mut surface, dpr, bounds(r), *radii, *widths, *color)
                }
            }
            Command::Image { rect: r, resource } => {
                let (x, y) = ((r.x * dpr).round() as i32, (r.y * dpr).round() as i32);
                let (iw, ih) = (
                    ((r.x + r.width) * dpr - f64::from(x)).round() as u32,
                    ((r.y + r.height) * dpr - f64::from(y)).round() as u32,
                );
                if iw > 0 && ih > 0 {
                    let src = frame.images.get(*resource).ok_or("图片索引越界")?;
                    let image = Image::from_data_url(src)?.rasterize(iw, ih)?;
                    surface.draw_pixmap(
                        x,
                        y,
                        image.as_ref(),
                        &Default::default(),
                        Transform::identity(),
                        None,
                    );
                }
            }
            Command::GlyphRun {
                font,
                font_size,
                font_weight,
                color,
                glyphs,
                linear,
            } => {
                let face = faces
                    .get(*font)
                    .and_then(|f| f.rustybuzz_face(*font_weight))
                    .ok_or("未注册的字体")?;
                let scale = (*font_size * dpr / f64::from(face.units_per_em())) as f32;
                let brush = paint(*color);
                let [a, b, c, d] = linear.map(|k| k as f32 * scale);
                for glyph in glyphs {
                    let gid = GlyphId(glyph.glyph_id);
                    if gid.0 >= face.number_of_glyphs() {
                        return Err("字形编号越界".into());
                    }
                    let mut outline = Outline::default();
                    face.outline_glyph(gid, &mut outline);
                    if let Some(path) = outline.0.finish() {
                        let transform = Transform::from_row(
                            a,
                            b,
                            -c,
                            -d,
                            (glyph.x * dpr) as f32,
                            (glyph.y * dpr) as f32,
                        );
                        surface.fill_path(&path, &brush, FillRule::Winding, transform, None);
                    }
                }
            }
        }
    }
    if !stack.is_empty() {
        return Err("图层栈不平衡".into());
    }
    Ok(surface)
}
