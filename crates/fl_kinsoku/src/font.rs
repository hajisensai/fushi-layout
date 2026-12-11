use rustybuzz::ttf_parser::{GlyphId, OutlineBuilder};
use rustybuzz::{Direction, Face, UnicodeBuffer};
use serde::{Deserialize, Serialize};
use tiny_skia::{FillRule, Paint, Path, PathBuilder, Pixmap, PremultipliedColorU8, Transform};

use crate::style::WritingMode;
#[cfg(windows)]
use crate::windows_metrics::WindowsFontMetrics;

const NORMAL_FONT_WEIGHT: f32 = 400.0;

pub(crate) struct Font<'a> {
    face: Face<'a>,
    #[cfg(windows)]
    native_metrics: WindowsFontMetrics,
    pub scale: f64,
    pub ascent: f64,
    pub height: f64,
}

#[derive(Clone, Copy)]
pub(crate) struct Glyph {
    pub id: GlyphId,
    pub x: f64,
    pub y: f64,
}

pub(crate) struct ShapedCluster {
    pub start: usize,
    pub advance: u32,
    pub glyphs: Vec<Glyph>,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct Palette {
    ink: [u8; 4],
    paper: [u8; 4],
}

impl Palette {
    /// 将字色合成到纯色纸面，得到供轮廓抗锯齿插值使用的实心字色。
    pub(crate) fn on_paper(&self, device_font_size: f64) -> Result<Self, String> {
        let [_, _, _, paper_a] = self.paper;
        if paper_a != 255 {
            return Err("纸色必须不透明".into());
        }
        let [_, _, _, ink_a] = self.ink;
        let alpha = i32::from(ink_a);
        let mut ink = [255_u8; 4];
        // Chromium 的 Skia 字形蒙版在 48 设备像素以上从 LCD16 切到 A8。
        // 引擎输出轮廓而非 RGB 蒙版，因此先算两种路径在全覆盖像素处的字色。
        const LCD_MAX_DEVICE_SIZE: f64 = 48.0;
        for (index, channel) in ink[..3].iter_mut().enumerate() {
            let source = i32::from(self.ink[index]);
            let paper = i32::from(self.paper[index]);
            let blended = if device_font_size <= LCD_MAX_DEVICE_SIZE {
                let coverage = (alpha + 1) >> 3;
                paper + (((source - paper) * coverage) >> 5)
            } else {
                let premultiplied = (source * alpha + 127) / 255;
                premultiplied + ((paper * (256 - alpha)) >> 8)
            };
            *channel = blended as u8;
        }
        Ok(Self {
            ink,
            paper: self.paper,
        })
    }
}

impl<'a> Font<'a> {
    pub(crate) fn new(data: &'a [u8], size: f64) -> Result<Self, String> {
        let mut face = Face::from_slice(data, 0).ok_or("无法解析锁定字体")?;
        // CSS 的 normal 对应 400，字体文件的可变轴默认值可以不同。
        face.set_variations(&[rustybuzz::Variation {
            tag: rustybuzz::ttf_parser::Tag::from_bytes(b"wght"),
            value: NORMAL_FONT_WEIGHT,
        }]);
        let scale = size / f64::from(face.units_per_em());
        let ascent = (f64::from(face.ascender()) * scale).round();
        let descent = (-f64::from(face.descender()) * scale).round();
        Ok(Self {
            face,
            #[cfg(windows)]
            native_metrics: WindowsFontMetrics::new(data, size, NORMAL_FONT_WEIGHT)?,
            scale,
            ascent,
            height: ascent + descent,
        })
    }

    pub(crate) fn shape(
        &self,
        text: &str,
        language: &rustybuzz::Language,
        mode: WritingMode,
    ) -> Result<Vec<ShapedCluster>, String> {
        let mut buffer = UnicodeBuffer::new();
        buffer.push_str(text);
        buffer.set_direction(match mode {
            WritingMode::Horizontal => Direction::LeftToRight,
            WritingMode::VerticalRl => Direction::TopToBottom,
        });
        buffer.set_language(language.clone());
        buffer.guess_segment_properties();
        let buffer = rustybuzz::shape(&self.face, &[], buffer);
        let mut clusters = Vec::new();
        let mut glyphs = Vec::new();
        let mut start = 0;
        let mut x = 0.0;
        let mut y = 0.0;
        for (info, position) in buffer.glyph_infos().iter().zip(buffer.glyph_positions()) {
            let next = info.cluster as usize;
            if next != start && !glyphs.is_empty() {
                clusters.push(ShapedCluster {
                    start,
                    advance: to_units(if mode == WritingMode::Horizontal {
                        x
                    } else {
                        y
                    }),
                    glyphs: std::mem::take(&mut glyphs),
                });
                x = 0.0;
                y = 0.0;
            }
            start = next;
            if info.glyph_id == 0 {
                return Err(format!("锁定字体缺字：{text}"));
            }
            let id = GlyphId(info.glyph_id as u16);
            let mut y_offset = -f64::from(position.y_offset) * self.scale;
            if mode == WritingMode::VerticalRl
                && self.face.glyph_y_origin(id).is_none()
                && self.face.tables().vmtx.is_some()
            {
                if let (Some(base), Some(top)) = (
                    self.face.tables().glyf.and_then(|table| table.bbox(id)),
                    self.glyph_ink_top(id),
                ) {
                    // 整形器从 glyf 字头取默认轴边界。vmtx 的竖排原点与实际字形墨迹对齐。
                    y_offset += top - f64::from(base.y_max) * self.scale;
                }
            }
            glyphs.push(Glyph {
                id,
                x: x + f64::from(position.x_offset) * self.scale,
                y: y + y_offset,
            });
            x += f64::from(position.x_advance) * self.scale;
            y -= f64::from(position.y_advance) * self.scale;
        }
        if !glyphs.is_empty() {
            clusters.push(ShapedCluster {
                start,
                advance: to_units(if mode == WritingMode::Horizontal {
                    x
                } else {
                    y
                }),
                glyphs,
            });
        }
        Ok(clusters)
    }

    pub(crate) fn outline(&self, id: GlyphId) -> Option<Path> {
        let mut outline = Outline(PathBuilder::new());
        self.face.outline_glyph(id, &mut outline)?;
        outline.0.finish()
    }

    #[cfg(windows)]
    fn glyph_ink_top(&self, id: GlyphId) -> Option<f64> {
        self.native_metrics.ink_top(id.0)
    }

    #[cfg(not(windows))]
    fn glyph_ink_top(&self, id: GlyphId) -> Option<f64> {
        let outline = self.outline(id)?;
        let bounds = outline.compute_tight_bounds()?;
        let scaled = |value| f64::from(value) * self.scale;
        let x = scaled(bounds.left()).floor();
        let top = scaled(bounds.bottom()).ceil();
        let width = (scaled(bounds.right()).ceil() - x) as u32;
        let height = (top - scaled(bounds.top()).floor()) as u32;
        let mut mask = Pixmap::new(width, height)?;
        let scale = self.scale as f32;
        let transform = Transform::from_row(scale, 0.0, 0.0, -scale, -x as f32, top as f32);
        mask.fill_path(
            &outline,
            &Paint::default(),
            FillRule::Winding,
            transform,
            None,
        );
        let row = mask
            .pixels()
            .chunks_exact(width as usize)
            .position(|pixels| pixels.iter().any(|pixel| pixel.alpha() != 0))?;
        Some(top - row as f64)
    }

    pub(crate) fn paint(
        &self,
        glyphs: &[Glyph],
        width: f64,
        height: f64,
        dpr: f64,
        palette: &Palette,
    ) -> Result<Pixmap, String> {
        let mut pixmap = Pixmap::new((width * dpr).round() as u32, (height * dpr).round() as u32)
            .ok_or("无法分配像素缓冲区")?;
        let paint = Paint::default();
        for glyph in glyphs {
            if let Some(path) = self.outline(glyph.id) {
                let scale = (self.scale * dpr) as f32;
                let transform = Transform::from_row(
                    scale,
                    0.0,
                    0.0,
                    -scale,
                    (glyph.x * dpr) as f32,
                    (glyph.y * dpr) as f32,
                );
                pixmap.fill_path(&path, &paint, FillRule::Winding, transform, None);
            }
        }
        // 以栅格覆盖率在纸色和实心字色之间插值。
        let [paper_r, paper_g, paper_b, _] = palette.paper;
        let paper = PremultipliedColorU8::from_rgba(paper_r, paper_g, paper_b, 255)
            .expect("不透明像素有效");
        let [ink_r, ink_g, ink_b, _] = palette.ink;
        for pixel in pixmap.pixels_mut() {
            let coverage = u32::from(pixel.alpha());
            if coverage == 0 {
                *pixel = paper;
                continue;
            }
            let channel = |ink: u8, paper: u8| {
                ((u32::from(ink) * coverage + u32::from(paper) * (255 - coverage) + 127) / 255)
                    as u8
            };
            *pixel = PremultipliedColorU8::from_rgba(
                channel(ink_r, paper_r),
                channel(ink_g, paper_g),
                channel(ink_b, paper_b),
                255,
            )
            .expect("不透明像素有效");
        }
        Ok(pixmap)
    }
}

pub(crate) fn to_units(pixels: f64) -> u32 {
    (pixels * 64.0).round() as u32
}

pub(crate) fn to_pixels(units: u32) -> f64 {
    f64::from(units) / 64.0
}

struct Outline(PathBuilder);

impl OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(x, y);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.0.quad_to(x1, y1, x, y);
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.0.cubic_to(x1, y1, x2, y2, x, y);
    }

    fn close(&mut self) {
        self.0.close();
    }
}

#[cfg(test)]
mod tests {
    use super::Palette;

    #[test]
    fn opaque_paper_translucent_ink_matches_solid_mask_compositing() {
        let light_ink = Palette {
            ink: [255, 255, 255, 153],
            paper: [18, 18, 18, 255],
        };
        let dark_ink = Palette {
            ink: [0, 0, 0, 222],
            paper: [247, 246, 235, 255],
        };
        assert_eq!(light_ink.on_paper(48.0).unwrap().ink, [158, 158, 158, 255]);
        assert_eq!(light_ink.on_paper(49.0).unwrap().ink, [160, 160, 160, 255]);
        assert_eq!(dark_ink.on_paper(48.0).unwrap().ink, [38, 38, 36, 255]);
        assert_eq!(dark_ink.on_paper(49.0).unwrap().ink, [32, 32, 31, 255]);
    }
}
