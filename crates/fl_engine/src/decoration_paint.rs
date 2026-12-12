//! 横排文字装饰。输出沿用 TextDecoration 矩形，不引入渲染器私有指令。
use super::{ComputedStyle, DisplayItem, FontMetrics, LoadedFont, PositionedGlyph};
use crate::style::decoration::Pattern;
use rustybuzz::ttf_parser::GlyphId;

pub(super) struct Run<'a> {
    pub x: f64,
    pub width: f64,
    pub glyphs: &'a [PositionedGlyph],
    pub font: Option<&'a LoadedFont>,
    pub size: f64,
    pub weight: u16,
}

#[derive(Default)]
pub(super) struct Lines {
    pub below: Vec<DisplayItem>,
    pub above: Vec<DisplayItem>,
}

#[derive(Clone, Copy)]
struct Stroke {
    left: f64,
    right: f64,
    y: f64,
    width: f64,
    color: [u8; 4],
    pattern: Pattern,
}

impl Run<'_> {
    pub fn decorate(
        &self,
        style: &ComputedStyle,
        metrics: FontMetrics,
        baseline: f64,
        lines: &mut Lines,
    ) {
        let deco = style.decoration;
        let face = self.font.and_then(|f| f.rustybuzz_face(self.weight));
        let underline = face.as_ref().and_then(|face| {
            let u = face.underline_metrics()?;
            let scale = style.font_size / f64::from(face.units_per_em());
            Some((
                -f64::from(u.position) * scale,
                f64::from(u.thickness) * scale,
            ))
        });
        let width = deco.thickness(style.font_size, underline.map(|(_, t)| t));
        if width <= 0. || !width.is_finite() || self.width <= 0. || !self.width.is_finite() {
            return;
        }
        let line = Stroke {
            left: self.x,
            right: self.x + self.width,
            y: baseline,
            width,
            color: deco.color(style.color),
            pattern: deco.pattern,
        };
        let thickness = width.floor().max(1.);
        if style.text_underline {
            let offset = deco.underline(
                style.font_size,
                metrics.typo_descent,
                underline.map(|(p, _)| p),
                width,
            );
            self.draw(
                Stroke {
                    y: baseline + offset,
                    ..line
                },
                1.,
                !deco.skip_none,
                &mut lines.below,
            );
        }
        if style.text_overline {
            self.draw(
                Stroke {
                    y: baseline - metrics.ascent - thickness,
                    ..line
                },
                -1.,
                !deco.skip_none,
                &mut lines.below,
            );
        }
        if style.text_line_through {
            self.draw(
                Stroke {
                    y: baseline - (style.font_size * 0.4).round(),
                    ..line
                },
                1.,
                false,
                &mut lines.above,
            );
        }
    }

    /// 在装饰带与字形包围盒相交的地方留出墨迹间隔。裁剪只改变可见区间，
    /// 虚线和波浪线都以整段起点为相位原点，不在缺口后重新从头绘制。
    fn draw(&self, line: Stroke, direction: f64, skip: bool, out: &mut Vec<DisplayItem>) {
        let mut start = line.left;
        if skip {
            if let Some(face) = self.font.and_then(|font| font.rustybuzz_face(self.weight)) {
                let scale = self.size / f64::from(face.units_per_em());
                let clearance = line.width.min(3.);
                for glyph in self.glyphs {
                    let Some(bounds) = face.glyph_bounding_box(GlyphId(glyph.glyph_id)) else {
                        continue;
                    };
                    let top = glyph.y - f64::from(bounds.y_max) * scale;
                    let bottom = glyph.y - f64::from(bounds.y_min) * scale;
                    if bottom <= line.y || top >= line.y + line.width {
                        continue;
                    }
                    let edge = glyph.x + f64::from(bounds.x_min) * scale - clearance;
                    if edge > start {
                        line.segment(start, edge.min(line.right), direction, out);
                    }
                    start = start.max(glyph.x + f64::from(bounds.x_max) * scale + clearance);
                    if start >= line.right {
                        return;
                    }
                }
            }
        }
        line.segment(start, line.right, direction, out);
    }
}

impl Stroke {
    fn segment(&self, left: f64, right: f64, direction: f64, out: &mut Vec<DisplayItem>) {
        if right <= left {
            return;
        }
        let mut emit = |x: f64, end: f64, y: f64, thickness: f64| {
            let x = x.max(left);
            let width = end.min(right) - x;
            if width > 0. {
                out.push(DisplayItem::TextDecoration {
                    x,
                    y,
                    width,
                    thickness,
                    color: self.color,
                });
            }
        };
        let thickness = self.width.floor().max(1.);
        let pen = self.width.round().max(1.);
        let length = self.right - self.left;
        match self.pattern {
            Pattern::Solid => emit(left, right, self.y, thickness),
            Pattern::Double => {
                emit(left, right, self.y, thickness);
                emit(left, right, self.y + direction * (pen + 1.), thickness);
            }
            Pattern::Dotted | Pattern::Dashed => {
                let dotted = self.pattern == Pattern::Dotted;
                let mark = if dotted { pen } else { 3. * pen };
                let space = if dotted { pen } else { 2. * pen };
                // 首尾均有笔划，把余量均摊到间隙。巨大溢出盒不能分配无限个图元。
                let gaps = ((length - mark) / (mark + space)).round().clamp(1., 4096.);
                let step = ((length - mark) / gaps).max(mark);
                let first = ((left - self.left) / step).floor() as usize;
                let y = self.y + (thickness - pen) / 2.;
                for i in first..=gaps as usize {
                    let x = self.left + step * i as f64;
                    if x >= right {
                        break;
                    }
                    emit(x, x + mark, y, pen);
                }
            }
            Pattern::Wavy => {
                let period = (self.width * 5.5).round().max(6.);
                let amplitude = period / 6.;
                let center = self.y + direction * (amplitude + self.width * 0.5);
                // 每段根据连续曲线的两端取包络；相邻列衔接，在高 DPR 下也不会断开。
                let step = (period / 24.).clamp(0.25, 0.5).max(length / 8192.);
                let wave = |x: f64| {
                    let phase = (x - self.left) * std::f64::consts::TAU / period;
                    center + direction * phase.sin() * amplitude
                };
                let first = ((left - self.left) / step).floor() as usize;
                for i in first..8192 {
                    let x = self.left + i as f64 * step;
                    if x >= right {
                        break;
                    }
                    let y0 = wave(x);
                    let y1 = wave(x + step);
                    emit(x, x + step, y0.min(y1), self.width + (y0 - y1).abs());
                }
            }
        }
    }
}
