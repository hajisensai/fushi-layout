//! fl-display/1：与对照树独立的绘制协议。字体按文件摘要和 face index 寻址。
use crate::{
    display_list::{DisplayItem, PositionedGlyph},
    dom::NodeId,
    fonts::{FontRegistry, LoadedFont},
    fragments::Rect,
};
use base64::{engine::general_purpose::STANDARD, Engine};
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

type RasterResult = Result<Option<(Rect, tiny_skia::Pixmap)>, String>;
type RasterTask = Box<dyn FnOnce(f64, [f64; 2]) -> RasterResult>;

// 旧的显示列表与新命令由同一次布局产生，旧调用方无需反序列化新格式。
#[derive(Default)]
pub(crate) struct Scene {
    pub legacy: Vec<DisplayItem>,
    pub commands: Vec<Command>,
    pub images: Vec<String>,
    dpr: f64,
    families: Vec<String>,
    rasters: Vec<(usize, RasterTask)>,
}
/// 分别对齐四条边，避免相邻盒出现缝隙。CSS 盒先对齐到 CSS 像素，
/// 已经变换的盒及文字装饰保留原有的设备像素对齐策略。
fn snapped(rect: Rect, scale: f64) -> Rect {
    let snap = |v: f64| (v * scale + 0.5).floor() / scale;
    let x = snap(rect.x);
    let y = snap(rect.y);
    Rect {
        x,
        y,
        width: snap(rect.x + rect.width) - x,
        height: snap(rect.y + rect.height) - y,
    }
}

fn mix_border(a: [u8; 4], b: [u8; 4], coverage: f64) -> [u8; 4] {
    let alpha_a = f64::from(a[3]) * (1. - coverage);
    let alpha_b = f64::from(b[3]) * coverage;
    let alpha = alpha_a + alpha_b;
    if alpha <= 0. {
        return [0; 4];
    }
    let mut color = [0; 4];
    for i in 0..3 {
        color[i] = ((alpha_a * f64::from(a[i]) + alpha_b * f64::from(b[i])) / alpha) as u8;
    }
    color[3] = alpha.round() as u8;
    color
}

impl Scene {
    pub fn new(dpr: f64) -> Self {
        Self {
            dpr,
            ..Self::default()
        }
    }

    pub fn background_item(&mut self, rect: Rect, radii: Radii, color: [u8; 4], transformed: bool) {
        let scale = if transformed { self.dpr } else { 1. };
        self.box_item(snapped(rect, scale), radii, None, color);
    }

    /// 同色边框保持一条命令。分色时只细分相邻边交界处，避免半透明角被画两遍。
    pub fn border_item(
        &mut self,
        rect: Rect,
        radii: Radii,
        widths: [f64; 4],
        colors: [[u8; 4]; 4],
        transformed: bool,
    ) {
        let scale = if transformed { self.dpr } else { 1. };
        let [t, r, b, l] = widths;
        let inner = snapped(
            Rect {
                x: rect.x + l,
                y: rect.y + t,
                width: rect.width - l - r,
                height: rect.height - t - b,
            },
            scale,
        );
        let rect = snapped(rect, scale);
        let widths = [
            inner.y - rect.y,
            rect.x + rect.width - inner.x - inner.width,
            rect.y + rect.height - inner.y - inner.height,
            inner.x - rect.x,
        ];
        let Some(first) = widths.iter().position(|w| *w > 0.) else {
            return;
        };
        if (0..4).all(|i| widths[i] <= 0. || colors[i] == colors[first]) {
            self.box_item(rect, radii, Some(widths), colors[first]);
            return;
        }

        let [t, r, b, l] = widths;
        let Rect {
            x,
            y,
            width: w,
            height: h,
        } = rect;
        // 圆角需要保留完整的内外曲线。按边带裁剪同一条环形路径，四个带互不重叠。
        if radii != [[0.; 2]; 4] {
            let bands = [
                [x, y, w, t],
                [x + w - r, y + t, r, h - t - b],
                [x, y + h - b, w, b],
                [x, y + t, l, h - t - b],
            ];
            for (i, [x, y, width, height]) in bands.into_iter().enumerate() {
                if width <= 0. || height <= 0. || colors[i][3] == 0 {
                    continue;
                }
                let band = Rect {
                    x,
                    y,
                    width,
                    height,
                };
                self.commands.push(Command::Push {
                    opacity: 1.,
                    clip: Some(Clip {
                        rect: band,
                        radii: [[0.; 2]; 4],
                    }),
                });
                self.commands.push(Command::Box {
                    rect,
                    radii,
                    widths: Some(widths),
                    color: colors[i],
                });
                self.commands.push(Command::Pop);
                self.legacy.push(DisplayItem::FillRect {
                    rect: band.into(),
                    color: colors[i],
                });
            }
            return;
        }

        let bands = [
            [x + l, y, w - l - r, t],
            [x + w - r, y + t, r, h - t - b],
            [x + l, y + h - b, w - l - r, b],
            [x, y + t, l, h - t - b],
        ];
        for (bounds, color) in bands.into_iter().zip(colors) {
            self.band(bounds, color);
        }
        let [top, right, bottom, left] = colors;
        for (corner, a, c) in [
            ([x, y, l, t], top, left),
            ([x + w, y, -r, t], top, right),
            ([x + w, y + h, -r, -b], bottom, right),
            ([x, y + h, l, -b], bottom, left),
        ] {
            self.join(corner, a, c);
        }
    }

    fn band(&mut self, [x, y, width, height]: [f64; 4], color: [u8; 4]) {
        if width > 0. && height > 0. && color[3] != 0 {
            self.box_item(
                Rect {
                    x,
                    y,
                    width,
                    height,
                },
                [[0.; 2]; 4],
                None,
                color,
            );
        }
    }

    /// 把外角到内角的分色线转换为横向色带。先把端点对齐到设备像素，
    /// 再按分色线在像素中的覆盖面积混合两边的预乘色。超大边框限制分段数。
    fn join(&mut self, [x, y, w, h]: [f64; 4], top: [u8; 4], side: [u8; 4]) {
        let dpr = self.dpr;
        let px = |v: f64| (v * dpr).round();
        let (x0, y0) = (px(x), px(y));
        let (dx, dy) = (px(x + w) - x0, px(y + h) - y0);
        if dx == 0. || dy == 0. || !dx.is_finite() || !dy.is_finite() {
            return;
        }
        if top == side {
            self.band([x.min(x + w), y.min(y + h), w.abs(), h.abs()], top);
            return;
        }
        let (nx, ny) = (dx.abs().min(64.), dy.abs().min(64.));
        let mut strip = |j: f64, s: f64, e: f64, color: [u8; 4]| {
            let (x1, x2) = (x0 + dx * s / nx, x0 + dx * e / nx);
            let (y1, y2) = (y0 + dy * j / ny, y0 + dy * (j + 1.) / ny);
            self.band(
                [
                    x1.min(x2) / dpr,
                    y1.min(y2) / dpr,
                    (x2 - x1).abs() / dpr,
                    (y2 - y1).abs() / dpr,
                ],
                color,
            );
        };
        for j in 0..ny as usize {
            let j = j as f64;
            let (start, end) = (nx * j / ny, nx * (j + 1.) / ny);
            strip(j, 0., start.floor(), side);
            for i in start.floor() as usize..end.ceil() as usize {
                let i = i as f64;
                // 线段 x 从 start 到 end，像素列 [i,i+1] 上对 clamp(x-i,0,1) 积分。
                let integrate = |x: f64| {
                    let t = (x - i).max(0.);
                    if t < 1. {
                        t * t / 2.
                    } else {
                        t - 0.5
                    }
                };
                let f = (integrate(end) - integrate(start)) / (end - start);
                strip(j, i, i + 1., mix_border(top, side, f));
            }
            strip(j, end.ceil(), nx, top);
        }
    }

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
    /// 仅在请求 fl-display 帧时生成栅格资源。此处记录命令插入点，纯几何与旧列表不编码 PNG。
    pub fn raster<F>(&mut self, task: F)
    where
        F: FnOnce(f64, [f64; 2]) -> RasterResult + 'static,
    {
        self.rasters.push((self.commands.len(), Box::new(task)));
    }

    fn materialize(&mut self, dpr: f64, viewport: [f64; 2]) -> Result<(), String> {
        if self.rasters.is_empty() {
            return Ok(());
        }
        let mut budget = 64 * 1024 * 1024u64;
        let mut pending = std::mem::take(&mut self.commands)
            .into_iter()
            .enumerate()
            .peekable();
        self.commands.reserve(pending.len() + self.rasters.len());
        for (index, task) in std::mem::take(&mut self.rasters) {
            while pending.peek().is_some_and(|(i, _)| *i < index) {
                self.commands.push(pending.next().unwrap().1);
            }
            let Some((rect, pixmap)) = task(dpr, viewport)? else {
                continue;
            };
            let area = u64::from(pixmap.width()) * u64::from(pixmap.height());
            if area > crate::images::MAX_PIXELS || area > budget {
                return Err("绘制帧生成图片超出像素预算".into());
            }
            budget -= area;
            self.raster_tiles(rect, &pixmap)?;
        }
        self.commands.extend(pending.map(|(_, cmd)| cmd));
        Ok(())
    }

    /// 对生成资源按物理像素分片，单张预留一半编码预算给 PNG 行过滤和容器。
    /// 先按完整背景计算色标、圆角和抖动，再切片，避免每片重启渐变或重复边缘。
    fn raster_tiles(&mut self, rect: Rect, image: &tiny_skia::Pixmap) -> Result<(), String> {
        let (w, h) = (image.width(), image.height());
        let max_area = (crate::images::MAX_BYTES / 8) as u32;
        if u64::from(w) * u64::from(h) <= u64::from(max_area) {
            return self.encode_tile(rect, image);
        }
        // 优先连续扫描行。极宽的单行也必须能单独按列切开。
        let tile_w = w.min(max_area);
        let tile_h = max_area / tile_w;
        let sx = rect.width / f64::from(w);
        let sy = rect.height / f64::from(h);
        for y in (0..h).step_by(tile_h as usize) {
            let th = tile_h.min(h - y);
            for x in (0..w).step_by(tile_w as usize) {
                let tw = tile_w.min(w - x);
                let mut tile = tiny_skia::Pixmap::new(tw, th).ok_or("无法分配绘制资源切片")?;
                let bytes = tw as usize * 4;
                for (row, dst) in tile.data_mut().chunks_exact_mut(bytes).enumerate() {
                    let start = ((y as usize + row) * w as usize + x as usize) * 4;
                    dst.copy_from_slice(&image.data()[start..start + bytes]);
                }
                self.encode_tile(
                    Rect {
                        x: rect.x + f64::from(x) * sx,
                        y: rect.y + f64::from(y) * sy,
                        width: f64::from(tw) * sx,
                        height: f64::from(th) * sy,
                    },
                    &tile,
                )?;
            }
        }
        Ok(())
    }

    fn encode_tile(&mut self, rect: Rect, pixmap: &tiny_skia::Pixmap) -> Result<(), String> {
        let png = pixmap
            .encode_png()
            .map_err(|e| format!("绘制资源编码失败：{e}"))?;
        if png.len() > crate::images::MAX_BYTES {
            return Err("绘制资源超过图片字节上限".into());
        }
        let mut src = String::from("data:image/png;base64,");
        STANDARD.encode_string(&png, &mut src);
        self.image(&src, rect);
        Ok(())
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
                    rect: snapped(
                        Rect {
                            x: *x,
                            y: *y,
                            width: *width,
                            height: *thickness,
                        },
                        self.dpr,
                    ),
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
        mut self,
        viewport: [f64; 2],
        dpr: f64,
        registry: &FontRegistry,
    ) -> Result<Frame, String> {
        self.materialize(dpr, viewport)?;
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
