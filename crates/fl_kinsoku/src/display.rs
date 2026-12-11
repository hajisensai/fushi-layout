//! 候选引擎的绘制命令，供独立渲染端读取。

use std::collections::BTreeMap;

use fl_tree::Size;
use serde::Serialize;
use tiny_skia::PathSegment;

use crate::font::{Font, Glyph, Palette};

#[derive(Serialize)]
pub(crate) struct DisplayList<'a> {
    viewport: Size,
    device_pixel_ratio: f64,
    font_scale: f64,
    palette: &'a Palette,
    outlines: BTreeMap<u16, Vec<Segment>>,
    glyphs: Vec<PositionedGlyph>,
}

#[derive(Serialize)]
struct PositionedGlyph {
    id: u16,
    x: f64,
    y: f64,
}

#[derive(Serialize)]
#[serde(tag = "command", content = "points", rename_all = "snake_case")]
enum Segment {
    Move([f32; 2]),
    Line([f32; 2]),
    Quad([f32; 4]),
    Cubic([f32; 6]),
    Close,
}

impl<'a> DisplayList<'a> {
    pub(crate) fn new(
        font: &Font<'_>,
        positioned: &[Glyph],
        viewport: Size,
        device_pixel_ratio: f64,
        palette: &'a Palette,
    ) -> Self {
        let mut outlines = BTreeMap::new();
        let mut glyphs = Vec::new();
        for glyph in positioned {
            let id = glyph.id.0;
            outlines.entry(id).or_insert_with(|| {
                font.outline(glyph.id)
                    .map(|path| path.segments().map(Segment::from).collect())
                    .unwrap_or_default()
            });
            glyphs.push(PositionedGlyph {
                id,
                x: glyph.x,
                y: glyph.y,
            });
        }
        Self {
            viewport,
            device_pixel_ratio,
            font_scale: font.scale,
            palette,
            outlines,
            glyphs,
        }
    }
}

impl From<PathSegment> for Segment {
    fn from(segment: PathSegment) -> Self {
        match segment {
            PathSegment::MoveTo(p) => Self::Move([p.x, p.y]),
            PathSegment::LineTo(p) => Self::Line([p.x, p.y]),
            PathSegment::QuadTo(p, q) => Self::Quad([p.x, p.y, q.x, q.y]),
            PathSegment::CubicTo(p, q, r) => Self::Cubic([p.x, p.y, q.x, q.y, r.x, r.y]),
            PathSegment::Close => Self::Close,
        }
    }
}
