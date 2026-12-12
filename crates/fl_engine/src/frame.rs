//! fl-display/1：与对照树独立的绘制协议。字体按文件摘要和 face index 寻址。
use crate::{
    display_list::{DisplayItem, PositionedGlyph},
    dom::NodeId,
    fonts::{FontRegistry, LoadedFont},
    fragments::Rect,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub const SCHEMA: &str = "fl-display/1";
pub type Radii = [[f64; 2]; 4];
pub type Linear = [f64; 4];
pub(crate) const IDENTITY: Linear = [1., 0., 0., 1.];
pub(crate) const SIDEWAYS: Linear = [0., 1., -1., 0.];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Frame {
    pub schema: String,
    pub viewport: [f64; 2],
    pub dpr: f64,
    pub fonts: Vec<FontKey>,
    pub images: Vec<String>,
    pub commands: Vec<Command>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FontKey {
    pub family: String,
    pub sha256: String,
    pub face_index: u32,
}

impl FontKey {
    fn digest(font: &LoadedFont) -> String {
        format!("{:x}", Sha256::digest(font.data.as_slice()))
    }
    pub fn verify(&self, font: &LoadedFont) -> bool {
        self.face_index == font.face_index && self.sha256 == Self::digest(font)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Clip {
    pub rect: Rect,
    pub radii: Radii,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Command {
    Push {
        opacity: f64,
        clip: Option<Clip>,
    },
    Pop,
    Box {
        rect: Rect,
        radii: Radii,
        widths: Option<[f64; 4]>,
        color: [u8; 4],
    },
    Image {
        resource: usize,
        rect: Rect,
    },
    // 每个字形的原点已在视口坐标系中；线性变换只作用于相对原点的字形轮廓。
    GlyphRun {
        font: usize,
        font_size: f64,
        font_weight: u16,
        color: [u8; 4],
        linear: Linear,
        glyphs: Vec<PositionedGlyph>,
    },
}

// 旧的显示列表与新命令由同一次布局产生，旧调用方无需反序列化新格式。
#[derive(Default)]
pub(crate) struct Scene {
    pub legacy: Vec<DisplayItem>,
    pub commands: Vec<Command>,
    pub images: Vec<String>,
    families: Vec<String>,
}
impl Scene {
    pub fn box_item(&mut self, rect: Rect, radii: Radii, widths: Option<[f64; 4]>, color: [u8; 4]) {
        self.commands.push(Command::Box {
            rect,
            radii,
            widths,
            color,
        });
        self.legacy.push(match widths {
            None => DisplayItem::FillRect {
                rect: rect.into(),
                color,
            },
            Some(widths) => DisplayItem::BorderRect {
                rect: rect.into(),
                widths,
                color,
            },
        });
    }
    pub fn image(&mut self, src: &str, rect: Rect) {
        let resource = self
            .images
            .iter()
            .position(|s| s == src)
            .unwrap_or_else(|| {
                self.images.push(src.to_owned());
                self.images.len() - 1
            });
        self.commands.push(Command::Image { resource, rect });
    }
    pub fn text(&mut self, runs: &mut PaintRuns, id: NodeId) {
        let Some(indices) = runs.indices.remove(&id) else {
            return;
        };
        for index in indices {
            let (_, linear, item) = &mut runs.entries[index];
            let Some(item) = item.take() else {
                continue;
            };
            match &item {
                DisplayItem::GlyphRun {
                    font_family,
                    font_size,
                    font_weight,
                    color,
                    glyphs,
                    ..
                } => {
                    let font = self
                        .families
                        .iter()
                        .position(|f| f == font_family)
                        .unwrap_or_else(|| {
                            self.families.push(font_family.clone());
                            self.families.len() - 1
                        });
                    self.commands.push(Command::GlyphRun {
                        font,
                        font_size: *font_size,
                        font_weight: *font_weight,
                        color: *color,
                        linear: *linear,
                        glyphs: glyphs.clone(),
                    });
                }
                DisplayItem::TextDecoration {
                    x,
                    y,
                    width,
                    thickness,
                    color,
                } => self.commands.push(Command::Box {
                    rect: Rect {
                        x: *x,
                        y: *y,
                        width: *width,
                        height: *thickness,
                    },
                    radii: [[0.; 2]; 4],
                    widths: None,
                    color: *color,
                }),
                _ => unreachable!("仅文字和装饰线在排版时记录"),
            }
            self.legacy.push(item);
        }
    }
    pub fn frame(
        self,
        viewport: [f64; 2],
        dpr: f64,
        registry: &FontRegistry,
    ) -> Result<Frame, String> {
        let fonts = self
            .families
            .into_iter()
            .map(|family| {
                let font = registry
                    .get(&family)
                    .ok_or_else(|| format!("字体未注册 {family}"))?;
                Ok::<_, String>(FontKey {
                    family,
                    face_index: font.face_index,
                    sha256: FontKey::digest(font),
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Frame {
            schema: SCHEMA.into(),
            viewport,
            dpr,
            fonts,
            images: self.images,
            commands: self.commands,
        })
    }
}

/// 以文本节点为单位索引，匿名块位移只影响块内的字形。试排可以按检查点撤回。
#[derive(Default)]
pub(crate) struct PaintRuns {
    entries: Vec<(NodeId, Linear, Option<DisplayItem>)>,
    indices: BTreeMap<NodeId, Vec<usize>>,
}
impl PaintRuns {
    pub fn len(&self) -> usize {
        self.entries.len()
    }
    pub fn push(&mut self, (owner, item): (NodeId, DisplayItem)) {
        self.push_linear(owner, IDENTITY, item);
    }
    pub fn push_linear(&mut self, owner: NodeId, linear: Linear, item: DisplayItem) {
        self.indices
            .entry(owner)
            .or_default()
            .push(self.entries.len());
        self.entries.push((owner, linear, Some(item)));
    }
    /// 中间的弹性项目重排时保留后续项目及其索引，避免撤销兄弟节点的绘制命令。
    pub fn discard(&mut self, range: std::ops::Range<usize>) {
        for (_, _, item) in &mut self.entries[range] {
            *item = None;
        }
    }
    pub fn truncate(&mut self, n: usize) {
        for (id, _, _) in self.entries.drain(n..).rev() {
            let indices = self.indices.get_mut(&id).expect("试排记录存在");
            indices.pop();
            if indices.is_empty() {
                self.indices.remove(&id);
            }
        }
    }
    /// 行盒布局时记录的连续绘制区间，保留 run 内的字距、缩放和字形朝向。
    pub(crate) fn translate_lines(&mut self, range: std::ops::Range<usize>, dx: f64, dy: f64) {
        for (_, _, item) in &mut self.entries[range] {
            match item {
                Some(DisplayItem::GlyphRun {
                    baseline_y, glyphs, ..
                }) => {
                    *baseline_y += dy;
                    for g in glyphs {
                        g.x += dx;
                        g.y += dy;
                    }
                }
                Some(DisplayItem::TextDecoration { x, y, .. }) => {
                    *x += dx;
                    *y += dy;
                }
                _ => {}
            }
        }
    }
    pub fn transform(&mut self, id: NodeId, sx: f64, sy: f64, tx: f64, ty: f64) {
        let Some(indices) = self.indices.get(&id) else {
            return;
        };
        for &i in indices {
            let (_, linear, item) = &mut self.entries[i];
            let Some(item) = item.as_mut() else {
                continue;
            };
            let [a, b, c, d] = *linear;
            *linear = [a * sx, b * sy, c * sx, d * sy];
            match item {
                DisplayItem::GlyphRun {
                    baseline_y, glyphs, ..
                } => {
                    *baseline_y = *baseline_y * sy + ty;
                    for g in glyphs {
                        g.x = g.x * sx + tx;
                        g.y = g.y * sy + ty;
                        g.x_advance *= sx;
                        g.y_advance *= sy;
                    }
                }
                DisplayItem::TextDecoration {
                    x,
                    y,
                    width,
                    thickness,
                    ..
                } => {
                    *x = *x * sx + tx;
                    *y = *y * sy + ty;
                    *width *= sx;
                    *thickness *= sy.abs();
                }
                _ => unreachable!("仅文字和装饰线在排版时记录"),
            }
        }
    }
}
