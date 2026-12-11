//! 使用 Windows 原生栅格器度量竖排字形的墨迹边界。

use skia_safe::font::Edging;
use skia_safe::font_arguments::{variation_position::Coordinate, VariationPosition};
use skia_safe::{Font, FontArguments, FontHinting, FontMgr, FourByteTag, Rect};

pub(crate) struct WindowsFontMetrics(Font);

impl WindowsFontMetrics {
    pub(crate) fn new(data: &[u8], size: f64, weight: f32) -> Result<Self, String> {
        let face = FontMgr::new()
            .new_from_data(data, None)
            .ok_or("Windows 无法读取锁定字体")?;
        let coordinates = [Coordinate {
            axis: FourByteTag::new(u32::from_be_bytes(*b"wght")),
            value: weight,
        }];
        let args = FontArguments::default().set_variation_design_position(VariationPosition {
            coordinates: &coordinates,
        });
        let face = face
            .clone_with_arguments(&args)
            .ok_or("Windows 无法应用锁定字重")?;
        let mut font = Font::new(face, Some(size as f32));
        font.set_hinting(FontHinting::Normal)
            .set_edging(Edging::SubpixelAntiAlias)
            .set_subpixel(true);
        Ok(Self(font))
    }

    pub(crate) fn ink_top(&self, id: u16) -> Option<f64> {
        let mut bounds = [Rect::default()];
        self.0.get_bounds(&[id], &mut bounds, None);
        // Skia 的像素轴向下，OpenType 的竖排度量以向上为正。
        (!bounds[0].is_empty()).then(|| -f64::from(bounds[0].top))
    }
}
