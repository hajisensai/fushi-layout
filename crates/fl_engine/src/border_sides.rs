//! 实线边框的 Blink 复杂路径：`BoxBorderPainter::Paint` 在快速路径不适用时（圆角且缺边、
//! 内框圆角互相重叠即 `!inner_.IsRenderable()`）逐边裁剪再绘制。
//!
//! 对照 Chromium `refs/branch-heads/8127`：
//! - `third_party/blink/renderer/core/paint/box_border_painter.cc`：`InitFromEdges`
//!   （`ClampWidth`）、`Paint`（外框圆角时 AA 裁到外框、内框可渲染且非空时 AA 裁掉内框）、
//!   `ComplexBorderInfo`（按透明度、线型、`kSidePriority` 上、下、右、左排序分组）、
//!   `PaintOpacityGroup`（半透明且含相邻边时 `BeginLayer`，成员改用不透明色）、`PaintSide`
//!   （`is_curved`：外框圆角且该边两端的内框圆角任一非零）、`PaintOneBorderSide`（曲线边按
//!   `ColorsMatchAtCorner` 取硬 / 软斜接，`ClipBorderSidePolygon` 后内框不可渲染时再裁掉
//!   `CalculateAdjustedInnerBorder`，`DrawCurvedBoxSide` 实线填充局部外框；
//!   直边按 `ComputeMiter` / `MitersRequireClipping`，`DrawLineForBoxSide` → `DrawSolidBoxSide`
//!   的 `FillRect` 或 `FillQuad`）、`ClipBorderSidePolygon`（圆角为超椭圆曲率 2 时走四边形 /
//!   五边形算法：`edge_quad`、内角圆弧弦交点 `FindIntersection`、`bound_quad`、两端斜接不同时
//!   0.1 外延的两次裁剪）、`CalculateAdjustedInnerBorder`、`CalculateSideRect`；
//! - `.../core/paint/contoured_border_geometry.cc`：`PixelSnappedContouredInnerBorder`
//!   （外框整数矩形按整数边宽内缩，半径 `FloatRoundedRect::Radii::Outset` 逐维独立减边宽，
//!   `gfx::SizeF` 把不大于 8ε 的维度钳成 0）；
//! - `.../platform/geometry/float_rounded_rect.cc`：`IsRenderable`（容差 1.0001）；
//! - `.../platform/graphics/graphics_context.cc`：`ClipContouredRect`（非圆角改 `ClipRect`）、
//!   `ClipPath`、`FillRect`、`BeginLayer` → `saveLayerAlphaf`；`ui/gfx/geometry/line_f.h` 的
//!   `IntersectionWith`（叉积用 double、分母与参数落回 float）。
//!
//! 两条光栅路径共用轮廓、边宽、斜接和逐边裁剪。按 CSS px 构造几何时传入比例 1，
//! 由绘制变换施加真实 DPR。折叠到盒位置的亚像素平移也在区分整数边宽后再施加。
use crate::layers;
use crate::paint_hints;
use crate::paint_hints::clamp_size;
use fl_aaa::{
    draw::{self, ClipOp, Paint, RasterClip},
    FillType, Path, RRect,
};
use tiny_skia::{Pixmap, Transform};

type Bounds = [f64; 4];
type Radii = [[f64; 2]; 4];

/// `BoxSide`：上、右、下、左（与 `BorderEdgeFlag` 的位序一致）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Side {
    Top = 0,
    Right = 1,
    Bottom = 2,
    Left = 3,
}

const ALL_EDGES: u8 = 0b1111;
const ORDER: [Side; 4] = [Side::Top, Side::Bottom, Side::Right, Side::Left];

struct OpacityGroup {
    alpha: u8,
    group: u8,
    lower: u8,
    layered: bool,
}

fn next_opacity_group(colors: &[[u8; 4]; 4], pending: u8) -> Option<OpacityGroup> {
    let mut group = 0;
    let mut alpha = 0;
    for side in ORDER {
        if pending & flag(side) == 0 {
            continue;
        }
        let a = colors[side as usize][3];
        if a > alpha {
            group = 0;
            alpha = a;
        }
        if a == alpha {
            group |= flag(side);
        }
    }
    if alpha == 0 {
        return None;
    }
    let lower = pending & !group;
    let layered = alpha < 255 && (includes_adjacent_edges(group) || lower != 0);

    Some(OpacityGroup {
        alpha,
        group,
        lower,
        layered,
    })
}

/// 多色边框原本走普通的 push/pop 预算检查。合并后也必须计入所有同时存活的
/// 透明层。零宽边的颜色由读取器置空，不会增加峰值。
pub(crate) fn check_layer_budget(
    colors: &[[u8; 4]; 4],
    pixels: u64,
    saved: usize,
) -> Result<(), String> {
    let mut count = saved as u64 + 1;
    let mut pending = ALL_EDGES;
    while let Some(group) = next_opacity_group(colors, pending) {
        count += u64::from(group.layered);
        pending = group.lower;
    }
    if pixels.saturating_mul(count) > 128 * 1024 * 1024 {
        return Err("图层内存预算不足".into());
    }
    Ok(())
}

fn flag(side: Side) -> u8 {
    1 << side as u8
}

/// `IncludesAdjacentEdges`：至少一条水平边与一条竖直边。
fn includes_adjacent_edges(flags: u8) -> bool {
    (flags & (flag(Side::Top) | flag(Side::Bottom))) != 0
        && (flags & (flag(Side::Left) | flag(Side::Right))) != 0
}

/// `MiterType`。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Miter {
    No,
    Soft,
    Hard,
}

/// `gfx::PointF`。
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct P {
    pub x: f32,
    pub y: f32,
}

fn p(x: f32, y: f32) -> P {
    P { x, y }
}

impl P {
    fn add(self, o: P) -> P {
        p(self.x + o.x, self.y + o.y)
    }
    fn sub(self, o: P) -> P {
        p(self.x - o.x, self.y - o.y)
    }
}

/// `gfx::CrossProduct(Vector2dF, Vector2dF)`：double 计算。
fn cross_d(a: P, b: P) -> f64 {
    f64::from(a.x) * f64::from(b.y) - f64::from(a.y) * f64::from(b.x)
}

/// `FindIntersection` → `gfx::LineF(p1, p2).IntersectionWith({d1, d2})`：平行时保持原值。
fn find_intersection(p1: P, p2: P, d1: P, d2: P, out: &mut P) {
    let a_len = p2.sub(p1);
    let b_len = d2.sub(d1);
    let denom = cross_d(a_len, b_len) as f32;
    if denom == 0. {
        return;
    }
    let param = (cross_d(d1.sub(p1), b_len) / f64::from(denom)) as f32;
    *out = p1.add(p(a_len.x * param, a_len.y * param));
}

/// `gfx::RectF`（宽高经 `gfx::SizeF` 钳制）。
#[derive(Clone, Copy, PartialEq, Debug)]
struct RectF {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl RectF {
    fn new(x: f32, y: f32, w: f32, h: f32) -> RectF {
        RectF {
            x,
            y,
            w: clamp_size(w),
            h: clamp_size(h),
        }
    }
    fn right(&self) -> f32 {
        self.x + self.w
    }
    fn bottom(&self) -> f32 {
        self.y + self.h
    }
    fn is_empty(&self) -> bool {
        self.w == 0. || self.h == 0.
    }
    fn ltrb(&self) -> [f32; 4] {
        [self.x, self.y, self.right(), self.bottom()]
    }
}

/// 圆角与矩形始终使用同一坐标空间。
#[derive(Clone, Copy, Debug)]
pub(crate) struct RoundedRect {
    rect: RectF,
    radii: [[f32; 2]; 4],
}

const TL: usize = 0;
const TR: usize = 1;
const BR: usize = 2;
const BL: usize = 3;

fn corner_is_zero(c: [f32; 2]) -> bool {
    c[0] == 0. && c[1] == 0.
}

impl RoundedRect {
    #[cfg(all(windows, feature = "windows-skia"))]
    pub(crate) fn geometry(&self) -> (Bounds, Radii) {
        let RectF { x, y, w, h } = self.rect;
        (
            [x, y, w, h].map(f64::from),
            self.radii.map(|pair| pair.map(f64::from)),
        )
    }

    fn is_rounded(&self) -> bool {
        !self.radii.iter().all(|&c| corner_is_zero(c))
    }

    /// `SkRRect(FloatRoundedRect)` → `setRectRadii`。
    fn sk(&self) -> RRect {
        RRect::new(self.rect.ltrb(), self.radii)
    }
}

/// 设备上的绘制上下文：目标位图、当前裁剪（`GraphicsContextStateSaver` 用克隆保存）与
/// 「设备像素几何 → 设备像素」的矩阵 `ts`（变换分组的 `xf`；没有分组时为单位矩阵）。
struct Ctx<'a> {
    target: &'a mut Pixmap,
    /// 子图层复用设备原点和滚动补片的网格，不继承父层的抗锯齿覆盖率。
    device: &'a RasterClip,
    clip: RasterClip,
    ts: Transform,
}

/// 边框算法只负责生成几何。保存裁剪、恢复裁剪及最终落笔交给具体光栅端。
pub(crate) trait SideCanvas {
    type Saved;
    fn save(&mut self) -> Self::Saved;
    fn restore(&mut self, saved: Self::Saved);
    fn layer(&mut self, opacity: f32, paint: impl FnOnce(&mut Self));
    fn clip_contoured(&mut self, r: &RoundedRect, op: ClipOp);
    fn clip_polygon(&mut self, pts: &[P], aa: bool);
    /// 任意方向上不短于一个设备像素的局部长度。
    fn pixel(&self) -> f32;
    fn fill_rect(&mut self, r: [f32; 4], color: [u8; 4]);
    fn fill_quad(&mut self, q: [P; 4], color: [u8; 4]);
}

impl SideCanvas for Ctx<'_> {
    type Saved = RasterClip;

    fn save(&mut self) -> RasterClip {
        self.clip.clone()
    }

    fn restore(&mut self, saved: RasterClip) {
        self.clip = saved;
    }

    fn layer(&mut self, opacity: f32, paint: impl FnOnce(&mut Self)) {
        let Some(mut layer) = Pixmap::new(self.target.width(), self.target.height()) else {
            return;
        };
        // 父裁剪只在合成时使用一次。否则半覆盖的边缘会再次乘以 1/2。
        let parent = std::mem::replace(&mut self.clip, self.device.clone());
        std::mem::swap(self.target, &mut layer);
        paint(self);
        std::mem::swap(self.target, &mut layer);
        self.clip = parent;
        layers::restore_layer(self.target, &layer, f64::from(opacity), &self.clip);
    }

    /// `GraphicsContext::ClipContouredRect(rect, op, kAntiAliased)`。
    fn clip_contoured(&mut self, r: &RoundedRect, op: ClipOp) {
        if !r.is_rounded() {
            self.clip.clip_rect(r.rect.ltrb(), self.ts, op, true);
        } else {
            self.clip.clip_rrect(&r.sk(), self.ts, op, true);
        }
    }

    /// `ClipPolygon`：`moveTo` + `lineTo`（不闭合），`ClipPath(path, aa)`。
    fn clip_polygon(&mut self, pts: &[P], aa: bool) {
        let mut path = Path::new();
        path.move_to(pts[0].x, pts[0].y);
        for q in &pts[1..] {
            path.line_to(q.x, q.y);
        }
        self.clip.clip_path(&path, self.ts, ClipOp::Intersect, aa);
    }

    fn pixel(&self) -> f32 {
        let t = self.ts;
        local_pixel(t.sx, t.kx, t.ky, t.sy)
    }

    /// `GraphicsContext::FillRect(gfx::Rect, color)`。
    fn fill_rect(&mut self, r: [f32; 4], color: [u8; 4]) {
        let paint = Paint::solid(color, None);
        // 裁剪按同一 surface 的尺寸构造，fl_aaa 的缓冲长度检查恒通过。
        let _ = draw::draw_rect(self.target.data_mut(), &self.clip, r, &paint, self.ts);
    }

    /// `FillQuad`：四点 `moveTo` / `lineTo` 的路径，抗锯齿填充。
    fn fill_quad(&mut self, q: [P; 4], color: [u8; 4]) {
        let mut path = Path::new();
        path.move_to(q[0].x, q[0].y);
        for v in &q[1..] {
            path.line_to(v.x, v.y);
        }
        let paint = Paint::solid(color, None);
        // 裁剪按同一 surface 的尺寸构造，fl_aaa 的缓冲长度检查恒通过。
        let _ = draw::draw_path(
            self.target.data_mut(),
            &self.clip,
            &path,
            FillType::WINDING,
            &paint,
            self.ts,
        );
    }
}

/// 线性变换的逆的 Frobenius 范数，不小于单位设备向量映回局部后的长度。
pub(crate) fn local_pixel(sx: f32, kx: f32, ky: f32, sy: f32) -> f32 {
    let det = (sx * sy - kx * ky).abs();
    let pixel = (sx * sx + kx * kx + ky * ky + sy * sy).sqrt() / det;
    if pixel.is_finite() {
        pixel
    } else {
        0.
    }
}

/// 一组实线边框。同一透明度组按上、下、右、左顺序绘制。
struct Painter {
    outer: RoundedRect,
    inner: RoundedRect,
    /// `inner_.IsRenderable()`，由 `paint_hints::inner_radii_fit` 判断（与 frame 端的单次
    /// 绘制 op、非实线边框共用一份）。
    inner_renderable: bool,
    /// 上、右、下、左的边宽（`BorderEdge::Width()`，经 `ClampWidth`）。
    widths: [f32; 4],
    visible: u8,
    is_rounded: bool,
    colors: [[u8; 4]; 4],
    /// 先画的边是否越过斜接线，由后画的边单独以抗锯齿斜接覆盖。两边各裁一次时，
    /// 两个半覆盖只合成 3/4，斜接线上会透出底色。
    overlap: bool,
}

impl Painter {
    fn new(
        dpr: f64,
        bounds: Bounds,
        radii: Radii,
        css_widths: [f64; 4],
        color: [u8; 4],
    ) -> Painter {
        let [x, y, w, h] = bounds.map(|v| v * dpr);
        let outer_rect = RectF::new(x as f32, y as f32, w as f32, h as f32);
        let radii_dev =
            radii.map(|[a, b]| [clamp_size((a * dpr) as f32), clamp_size((b * dpr) as f32)]);
        let outer = RoundedRect {
            rect: outer_rect,
            radii: radii_dev,
        };
        // 帧生成时已经吸附 CSS 边宽，scale() 或镜像随后会把它映射为分数长度。
        // 再次取整数会让内轮廓、斜接线和背景按不同的边宽绘制。
        let style_widths = css_widths.map(|v| clamp_size((v * dpr) as f32));
        let [t, r, b, l] = style_widths;
        let inner_rect = RectF::new(
            outer_rect.x + l,
            outer_rect.y + t,
            (outer_rect.w - l - r).max(0.),
            (outer_rect.h - t - b).max(0.),
        );
        let inner_radii = paint_hints::inner_radii(radii_dev, style_widths);
        let inner = RoundedRect {
            rect: inner_rect,
            radii: inner_radii,
        };
        // ClampWidth：边宽不超过外框的高（上、下）或宽（左、右）。
        let max_w = outer_rect.w;
        let max_h = outer_rect.h;
        let widths = [
            style_widths[0].min(max_h),
            style_widths[1].min(max_w),
            style_widths[2].min(max_h),
            style_widths[3].min(max_w),
        ];
        let mut visible = 0;
        for (i, &v) in style_widths.iter().enumerate() {
            if v > 0. {
                visible |= 1 << i;
            }
        }
        Painter {
            inner_renderable: paint_hints::inner_radii_fit(inner_rect.w, inner_rect.h, inner_radii),
            is_rounded: outer.is_rounded(),
            outer,
            inner,
            widths,
            visible,
            colors: [color; 4],
            overlap: false,
        }
    }

    fn width(&self, side: Side) -> f32 {
        self.widths[side as usize]
    }

    fn renders(&self, side: Side) -> bool {
        self.visible & flag(side) != 0
    }

    /// `ColorsMatchAtCorner`：两侧都有笔画且颜色相同时才共享硬边。
    fn colors_match_at_corner(&self, side: Side, adjacent: Side) -> bool {
        self.renders(adjacent) && self.colors[side as usize] == self.colors[adjacent as usize]
    }

    /// `ComputeMiter`（实线）。
    fn compute_miter(&self, side: Side, adjacent: Side, completed: u8) -> Miter {
        if self.width(adjacent) == 0. {
            return Miter::No;
        }
        // WillOverdraw：相邻边尚未画且为填满边框区域的线型。
        if completed & flag(adjacent) == 0 {
            return Miter::No;
        }
        if !self.colors_match_at_corner(side, adjacent) {
            return Miter::Soft;
        }
        // BorderStylesRequireMiter(实线, 实线) 为假。
        Miter::No
    }

    /// `BoxBorderPainter::Paint` 的复杂路径部分（调用方已确认快速路径不适用）。`base` 为当前
    /// 光栅裁剪；`bleed_clipping` 为 `BleedAvoidanceIsClipping`——外框裁剪已由
    /// `kBackgroundBleedClipLayer` 施加在整个图层上，这里不再裁外框。
    fn paint(&self, surface: &mut Pixmap, base: &RasterClip, ts: Transform, bleed_clipping: bool) {
        if self.visible == 0 || self.outer.rect.is_empty() {
            return;
        }
        let mut ctx = Ctx {
            clip: base.clone(),
            device: base,
            target: surface,
            ts,
        };
        self.clip(&mut ctx, bleed_clipping);
        self.paint_group(&mut ctx, self.visible, 255);
    }

    fn clip(&self, ctx: &mut impl SideCanvas, bleed_clipping: bool) {
        if self.is_rounded {
            if !bleed_clipping {
                ctx.clip_contoured(&self.outer, ClipOp::Intersect);
            }
            if self.inner_renderable && !self.inner.rect.is_empty() {
                ctx.clip_contoured(&self.inner, ClipOp::Difference);
            }
        }
    }

    /// 不透明度大的边在外层，先绘制不透明度更低的内层。相邻边在一层内按不透明色
    /// 斜接，防止交点二次着色。每次至少消费一条边，递归深度不超过四层。
    fn paint_group<C: SideCanvas>(&self, ctx: &mut C, pending: u8, parent: u8) {
        let Some(OpacityGroup {
            alpha,
            group,
            lower,
            layered,
        }) = next_opacity_group(&self.colors, pending)
        else {
            return;
        };
        let ratio = f32::from(alpha) / f32::from(parent);
        let draw = |target: &mut C| {
            if lower != 0 {
                self.paint_group(target, lower, alpha);
            }
            let mut completed = (!self.visible | lower) & ALL_EDGES;
            for side in ORDER {
                if group & flag(side) == 0 {
                    continue;
                }
                let mut color = self.colors[side as usize];
                color[3] = if layered {
                    255
                } else {
                    (ratio * 255.).round() as u8
                };
                // 同组中还没画的边随后以同样的不透明度覆盖交界处。
                let pending = if self.overlap && color[3] == 255 {
                    group & !completed & !flag(side)
                } else {
                    0
                };
                self.paint_side(target, side, color, completed, pending);
                completed |= flag(side);
            }
        };
        if layered {
            ctx.layer(ratio, draw);
        } else {
            draw(ctx);
        }
    }

    /// `PaintSide`。
    fn paint_side(
        &self,
        ctx: &mut impl SideCanvas,
        side: Side,
        color: [u8; 4],
        completed: u8,
        pending: u8,
    ) {
        let [x1, y1, x2, y2] = self.outer.rect.ltrb();
        let ir = &self.inner.radii;
        let arcs = |a: usize, b: usize| !corner_is_zero(ir[a]) || !corner_is_zero(ir[b]);
        let (adj1, adj2, curved) = match side {
            Side::Top => (Side::Left, Side::Right, self.is_rounded && arcs(TL, TR)),
            Side::Bottom => (Side::Left, Side::Right, self.is_rounded && arcs(BL, BR)),
            Side::Left => (Side::Top, Side::Bottom, self.is_rounded && arcs(BL, TL)),
            Side::Right => (Side::Top, Side::Bottom, self.is_rounded && arcs(BR, TR)),
        };
        let w = self.width(side);
        let side_rect = match side {
            Side::Top => [x1, y1, x2, y1 + w],
            Side::Bottom => [x1, y2 - w, x2, y2],
            Side::Left => [x1, y1, x1 + w, y2],
            Side::Right => [x2 - w, y1, x2, y2],
        };
        self.paint_one_side(
            ctx, side_rect, side, adj1, adj2, curved, color, completed, pending,
        );
    }

    /// `PaintOneBorderSide`。
    #[allow(clippy::too_many_arguments)]
    fn paint_one_side(
        &self,
        ctx: &mut impl SideCanvas,
        side_rect: [f32; 4],
        side: Side,
        adj1: Side,
        adj2: Side,
        curved: bool,
        color: [u8; 4],
        completed: u8,
        pending: u8,
    ) {
        if curved {
            let m1 = if self.colors_match_at_corner(side, adj1) {
                Miter::Hard
            } else {
                Miter::Soft
            };
            let m2 = if self.colors_match_at_corner(side, adj2) {
                Miter::Hard
            } else {
                Miter::Soft
            };
            let saved = ctx.save();
            let spread = |miter, adjacent| {
                if miter == Miter::Soft && pending & flag(adjacent) != 0 {
                    1.5 * ctx.pixel()
                } else {
                    0.
                }
            };
            let spread = [spread(m1, adj1), spread(m2, adj2)];
            self.clip_side_polygon(ctx, side, m1, m2, spread);
            if !self.inner_renderable {
                let adjusted = adjusted_inner_border(&self.inner, side);
                if !adjusted.rect.is_empty() {
                    ctx.clip_contoured(&adjusted, ClipOp::Difference);
                }
            }
            // DrawCurvedBoxSide（实线）：边宽为正时填满已映射的外框。
            if self.width(side) > 0. {
                ctx.fill_rect(self.outer.rect.ltrb(), color);
            }
            ctx.restore(saved);
            return;
        }
        let mut m1 = self.compute_miter(side, adj1, completed);
        let mut m2 = self.compute_miter(side, adj2, completed);
        // MitersRequireClipping：有硬斜接才裁剪（实线不要求多边形裁剪）。
        let should_clip = m1 == Miter::Hard || m2 == Miter::Hard;
        let saved = should_clip.then(|| ctx.save());
        if should_clip {
            self.clip_side_polygon(ctx, side, m1, m2, [0.; 2]);
            m1 = Miter::No;
            m2 = Miter::No;
        }
        let a1 = if m1 != Miter::No {
            self.width(adj1)
        } else {
            0.
        };
        let a2 = if m2 != Miter::No {
            self.width(adj2)
        } else {
            0.
        };
        draw_line_for_box_side(ctx, side_rect, side, color, a1, a2);
        if let Some(s) = saved {
            ctx.restore(s);
        }
    }

    /// `ClipBorderSidePolygon`（圆角曲率为 2，即超椭圆分支之外的四边形 / 五边形算法）。
    fn clip_side_polygon(
        &self,
        ctx: &mut impl SideCanvas,
        side: Side,
        first: Miter,
        second: Miter,
        spread: [f32; 2],
    ) {
        let (mut first, mut second) = (first, second);
        let mut spread = spread;
        let ir = &self.inner.rect;
        let or = &self.outer.rect;
        let inner_points = [
            p(ir.x, ir.y),
            p(ir.right(), ir.y),
            p(ir.right(), ir.bottom()),
            p(ir.x, ir.bottom()),
        ];
        let outer_points = [
            p(or.x, or.y),
            p(or.right(), or.y),
            p(or.right(), or.bottom()),
            p(or.x, or.bottom()),
        ];
        const EXT: f32 = 1e-1;
        let radii = &self.inner.radii;
        let mut q: [P; 4];
        let mut pentagon: Option<[P; 5]> = None;
        let mut b1: P;
        let mut b2: P;
        let ext: P;
        match side {
            Side::Top => {
                q = [
                    outer_points[0],
                    inner_points[0],
                    inner_points[1],
                    outer_points[1],
                ];
                b1 = p(q[0].x, q[1].y);
                b2 = p(q[3].x, q[2].y);
                ext = p(-EXT, 0.);
                if !corner_is_zero(radii[TL]) {
                    let (e0, e1) = (q[0], q[1]);
                    find_intersection(
                        e0,
                        e1,
                        p(e1.x + radii[TL][0], e1.y),
                        p(e1.x, e1.y + radii[TL][1]),
                        &mut q[1],
                    );
                    b1.y = q[1].y;
                    b2.y = q[1].y;
                    if q[1].y > inner_points[2].y {
                        let (e0, e1) = (q[0], q[1]);
                        find_intersection(e0, e1, inner_points[3], inner_points[2], &mut q[1]);
                    }
                    if q[1].x > inner_points[2].x {
                        let (e0, e1) = (q[0], q[1]);
                        find_intersection(e0, e1, inner_points[1], inner_points[2], &mut q[1]);
                    }
                    if q[2].y < q[1].y && q[2].x > q[1].x {
                        pentagon = Some([q[0], q[1], p(q[2].x, q[1].y), q[2], q[3]]);
                    }
                }
                if !corner_is_zero(radii[TR]) {
                    let (e3, e2) = (q[3], q[2]);
                    find_intersection(
                        e3,
                        e2,
                        p(e2.x - radii[TR][0], e2.y),
                        p(e2.x, e2.y + radii[TR][1]),
                        &mut q[2],
                    );
                    if b1.y < q[2].y {
                        b1.y = q[2].y;
                        b2.y = q[2].y;
                    }
                    if q[2].y > inner_points[3].y {
                        let (e3, e2) = (q[3], q[2]);
                        find_intersection(e3, e2, inner_points[3], inner_points[2], &mut q[2]);
                    }
                    if q[2].x < inner_points[3].x {
                        let (e3, e2) = (q[3], q[2]);
                        find_intersection(e3, e2, inner_points[0], inner_points[3], &mut q[2]);
                    }
                    if q[2].y > q[1].y && q[2].x > q[1].x {
                        pentagon = Some([q[0], q[1], p(q[1].x, q[2].y), q[2], q[3]]);
                    }
                }
            }
            Side::Left => {
                std::mem::swap(&mut first, &mut second);
                spread.swap(0, 1);
                q = [
                    outer_points[3],
                    inner_points[3],
                    inner_points[0],
                    outer_points[0],
                ];
                b1 = p(q[1].x, q[0].y);
                b2 = p(q[2].x, q[3].y);
                ext = p(0., EXT);
                if !corner_is_zero(radii[TL]) {
                    let (e3, e2) = (q[3], q[2]);
                    find_intersection(
                        e3,
                        e2,
                        p(e2.x + radii[TL][0], e2.y),
                        p(e2.x, e2.y + radii[TL][1]),
                        &mut q[2],
                    );
                    b1.x = q[2].x;
                    b2.x = q[2].x;
                    if q[2].y > inner_points[2].y {
                        let (e3, e2) = (q[3], q[2]);
                        find_intersection(e3, e2, inner_points[3], inner_points[2], &mut q[2]);
                    }
                    if q[2].x > inner_points[2].x {
                        let (e3, e2) = (q[3], q[2]);
                        find_intersection(e3, e2, inner_points[1], inner_points[2], &mut q[2]);
                    }
                    if q[2].y < q[1].y && q[2].x > q[1].x {
                        pentagon = Some([q[0], q[1], p(q[2].x, q[1].y), q[2], q[3]]);
                    }
                }
                if !corner_is_zero(radii[BL]) {
                    let (e0, e1) = (q[0], q[1]);
                    find_intersection(
                        e0,
                        e1,
                        p(e1.x + radii[BL][0], e1.y),
                        p(e1.x, e1.y - radii[BL][1]),
                        &mut q[1],
                    );
                    if b1.x < q[1].x {
                        b1.x = q[1].x;
                        b2.x = q[1].x;
                    }
                    if q[1].y < inner_points[1].y {
                        let (e0, e1) = (q[0], q[1]);
                        find_intersection(e0, e1, inner_points[0], inner_points[1], &mut q[1]);
                    }
                    if q[1].x > inner_points[1].x {
                        let (e0, e1) = (q[0], q[1]);
                        find_intersection(e0, e1, inner_points[1], inner_points[2], &mut q[1]);
                    }
                    if q[2].y < q[1].y && q[2].x < q[1].x {
                        pentagon = Some([q[0], q[1], p(q[1].x, q[2].y), q[2], q[3]]);
                    }
                }
            }
            Side::Bottom => {
                std::mem::swap(&mut first, &mut second);
                spread.swap(0, 1);
                q = [
                    outer_points[2],
                    inner_points[2],
                    inner_points[3],
                    outer_points[3],
                ];
                b1 = p(q[0].x, q[1].y);
                b2 = p(q[3].x, q[2].y);
                ext = p(EXT, 0.);
                if !corner_is_zero(radii[BL]) {
                    let (e3, e2) = (q[3], q[2]);
                    find_intersection(
                        e3,
                        e2,
                        p(e2.x + radii[BL][0], e2.y),
                        p(e2.x, e2.y - radii[BL][1]),
                        &mut q[2],
                    );
                    b1.y = q[2].y;
                    b2.y = q[2].y;
                    if q[2].y < inner_points[1].y {
                        let (e3, e2) = (q[3], q[2]);
                        find_intersection(e3, e2, inner_points[0], inner_points[1], &mut q[2]);
                    }
                    if q[2].x > inner_points[1].x {
                        let (e3, e2) = (q[3], q[2]);
                        find_intersection(e3, e2, inner_points[1], inner_points[2], &mut q[2]);
                    }
                    if q[2].y < q[1].y && q[2].x < q[1].x {
                        pentagon = Some([q[0], q[1], p(q[1].x, q[2].y), q[2], q[3]]);
                    }
                }
                if !corner_is_zero(radii[BR]) {
                    let (e0, e1) = (q[0], q[1]);
                    find_intersection(
                        e0,
                        e1,
                        p(e1.x - radii[BR][0], e1.y),
                        p(e1.x, e1.y - radii[BR][1]),
                        &mut q[1],
                    );
                    if b1.y > q[1].y {
                        b1.y = q[1].y;
                        b2.y = q[1].y;
                    }
                    if q[1].y < inner_points[0].y {
                        let (e0, e1) = (q[0], q[1]);
                        find_intersection(e0, e1, inner_points[0], inner_points[1], &mut q[1]);
                    }
                    if q[1].x < inner_points[0].x {
                        let (e0, e1) = (q[0], q[1]);
                        find_intersection(e0, e1, inner_points[0], inner_points[3], &mut q[1]);
                    }
                    if q[2].x < q[1].x && q[2].y > q[1].y {
                        pentagon = Some([q[0], q[1], p(q[2].x, q[1].y), q[2], q[3]]);
                    }
                }
            }
            Side::Right => {
                q = [
                    outer_points[1],
                    inner_points[1],
                    inner_points[2],
                    outer_points[2],
                ];
                b1 = p(q[1].x, q[0].y);
                b2 = p(q[2].x, q[3].y);
                ext = p(0., -EXT);
                if !corner_is_zero(radii[TR]) {
                    let (e0, e1) = (q[0], q[1]);
                    find_intersection(
                        e0,
                        e1,
                        p(e1.x - radii[TR][0], e1.y),
                        p(e1.x, e1.y + radii[TR][1]),
                        &mut q[1],
                    );
                    b1.x = q[1].x;
                    b2.x = q[1].x;
                    if q[1].y > inner_points[3].y {
                        let (e0, e1) = (q[0], q[1]);
                        find_intersection(e0, e1, inner_points[3], inner_points[2], &mut q[1]);
                    }
                    if q[1].x < inner_points[3].x {
                        let (e0, e1) = (q[0], q[1]);
                        find_intersection(e0, e1, inner_points[0], inner_points[3], &mut q[1]);
                    }
                    if q[2].y > q[1].y && q[2].x > q[1].x {
                        pentagon = Some([q[0], q[1], p(q[1].x, q[2].y), q[2], q[3]]);
                    }
                }
                if !corner_is_zero(radii[BR]) {
                    let (e3, e2) = (q[3], q[2]);
                    find_intersection(
                        e3,
                        e2,
                        p(e2.x - radii[BR][0], e2.y),
                        p(e2.x, e2.y - radii[BR][1]),
                        &mut q[2],
                    );
                    if b1.x > q[2].x {
                        b1.x = q[2].x;
                        b2.x = q[2].x;
                    }
                    if q[2].y < inner_points[0].y {
                        let (e3, e2) = (q[3], q[2]);
                        find_intersection(e3, e2, inner_points[0], inner_points[1], &mut q[2]);
                    }
                    if q[2].x < inner_points[0].x {
                        let (e3, e2) = (q[3], q[2]);
                        find_intersection(e3, e2, inner_points[0], inner_points[3], &mut q[2]);
                    }
                    if q[2].x < q[1].x && q[2].y > q[1].y {
                        pentagon = Some([q[0], q[1], p(q[2].x, q[1].y), q[2], q[3]]);
                    }
                }
            }
        }
        // 需要由相邻边覆盖的一端沿本边平移斜接线，使它在法线方向越过交界处的全部部分覆盖像素。
        let shift = |spread: f32, a: P, b: P| {
            let d = b.sub(a);
            let across = if ext.x == 0. { d.x } else { d.y };
            let length = spread * (d.x * d.x + d.y * d.y).sqrt() / across.abs();
            if spread > 0. && length.is_finite() {
                p(ext.x / EXT * length, ext.y / EXT * length)
            } else {
                p(0., 0.)
            }
        };
        let start = shift(spread[0], q[0], q[1]);
        let end = shift(spread[1], q[3], q[2]);
        for (point, by) in q
            .iter_mut()
            .zip([start, start, p(0., 0.).sub(end), p(0., 0.).sub(end)])
        {
            *point = point.add(by);
        }
        if let Some(points) = &mut pentagon {
            for (point, by) in points.iter_mut().zip([
                start,
                start,
                p(0., 0.),
                p(0., 0.).sub(end),
                p(0., 0.).sub(end),
            ]) {
                *point = point.add(by);
            }
        }
        if first == second {
            let aa = first == Miter::Soft;
            match pentagon {
                Some(pent) if !self.inner_renderable => ctx.clip_polygon(&pent, aa),
                _ => ctx.clip_polygon(&q, aa),
            }
            return;
        }
        // 两端斜接的抗锯齿设置不同：各用一个夹裁剪（包围盒三边 + 斜接边），沿斜接方向外延 0.1。
        if first != Miter::No {
            // clipping_quad[1] 默认构造为原点，平行时保持。
            let mut c1 = p(0., 0.);
            find_intersection(q[0], q[1], b1, b2, &mut c1);
            let quad = [q[0].add(ext), c1.add(ext), b2, q[3]];
            ctx.clip_polygon(&quad, first == Miter::Soft);
        }
        if second != Miter::No {
            let mut c2 = p(0., 0.);
            find_intersection(q[2], q[3], b1, b2, &mut c2);
            let quad = [q[0], b1, c2.sub(ext), q[3].sub(ext)];
            ctx.clip_polygon(&quad, second == Miter::Soft);
        }
    }
}

/// `CalculateAdjustedInnerBorder`（圆角曲率为超椭圆时）：把内框扩成该边上半径都放得下的圆角矩形，
/// 对边两角的半径清零。
fn adjusted_inner_border(inner: &RoundedRect, side: Side) -> RoundedRect {
    let mut radii = inner.radii;
    let mut r = inner.rect;
    let set_w = |r: &mut RectF, w: f32| r.w = clamp_size(w);
    let set_h = |r: &mut RectF, h: f32| r.h = clamp_size(h);
    match side {
        Side::Top => {
            let overshoot = radii[TL][0] + radii[TR][0] - r.w;
            if overshoot > 0.1 {
                let w = r.w + overshoot;
                set_w(&mut r, w);
                if radii[TL][0] == 0. {
                    r.x += -overshoot;
                }
            }
            radii[BL] = [0., 0.];
            radii[BR] = [0., 0.];
            let max_r = radii[TL][1].max(radii[TR][1]);
            if max_r > r.h {
                set_h(&mut r, max_r);
            }
        }
        Side::Bottom => {
            let overshoot = radii[BL][0] + radii[BR][0] - r.w;
            if overshoot > 0.1 {
                let w = r.w + overshoot;
                set_w(&mut r, w);
                if radii[BL][0] == 0. {
                    r.x += -overshoot;
                }
            }
            radii[TL] = [0., 0.];
            radii[TR] = [0., 0.];
            let max_r = radii[BL][1].max(radii[BR][1]);
            if max_r > r.h {
                r.y += r.h - max_r;
                set_h(&mut r, max_r);
            }
        }
        Side::Left => {
            let overshoot = radii[TL][1] + radii[BL][1] - r.h;
            if overshoot > 0.1 {
                let h = r.h + overshoot;
                set_h(&mut r, h);
                if radii[TL][1] == 0. {
                    r.y += -overshoot;
                }
            }
            radii[TR] = [0., 0.];
            radii[BR] = [0., 0.];
            let max_r = radii[TL][0].max(radii[BL][0]);
            if max_r > r.w {
                set_w(&mut r, max_r);
            }
        }
        Side::Right => {
            let overshoot = radii[TR][1] + radii[BR][1] - r.h;
            if overshoot > 0.1 {
                let h = r.h + overshoot;
                set_h(&mut r, h);
                if radii[TR][1] == 0. {
                    r.y += -overshoot;
                }
            }
            radii[TL] = [0., 0.];
            radii[BL] = [0., 0.];
            let max_r = radii[TR][0].max(radii[BR][0]);
            if max_r > r.w {
                r.x += r.w - max_r;
                set_w(&mut r, max_r);
            }
        }
    }
    RoundedRect { rect: r, radii }
}

/// `DrawLineForBoxSide`（实线）→ `DrawSolidBoxSide`。
fn draw_line_for_box_side(
    ctx: &mut impl SideCanvas,
    r: [f32; 4],
    side: Side,
    color: [u8; 4],
    a1: f32,
    a2: f32,
) {
    let [x1, y1, x2, y2] = r;
    if x1 >= x2 || y1 >= y2 {
        return;
    }
    if a1 == 0. && a2 == 0. {
        ctx.fill_rect(r, color);
        return;
    }
    // 实线的斜接偏量就是相邻边厚度，均已钳制为非负值。
    let quad = match side {
        Side::Top => [p(x1, y1), p(x1 + a1, y2), p(x2 - a2, y2), p(x2, y1)],
        Side::Bottom => [p(x1 + a1, y1), p(x1, y2), p(x2, y2), p(x2 - a2, y1)],
        Side::Left => [p(x1, y1), p(x1, y2), p(x2, y2 - a2), p(x2, y1 + a1)],
        Side::Right => [p(x1, y1 + a1), p(x1, y2 - a2), p(x2, y2), p(x2, y1)],
    };
    ctx.fill_quad(quad, color);
}

/// 平移已折叠到外框时，保留相对于局部整数原点的偏移。否则扩成整数边矩形时
/// 会再次吸附整体平移，切掉分数坐标处的上边或左边。
pub(crate) fn local_origin([x, y, w, h]: Bounds) -> (Bounds, [f32; 2]) {
    (
        [x.trunc(), y.trunc(), w, h],
        [x.fract() as f32, y.fract() as f32],
    )
}

/// 圆角分色的内外轮廓、透明分组与斜接只计算一次。
pub(crate) fn paint_colored(
    ctx: &mut impl SideCanvas,
    bounds: Bounds,
    radii: Radii,
    widths: [f64; 4],
    colors: [[u8; 4]; 4],
    outer_clipped: bool,
) {
    let mut painter = Painter::new(1., bounds, radii, widths, colors[0]);
    painter.colors = colors;
    painter.overlap = crate::frame::exact_metrics();
    if painter.visible != 0 && !painter.outer.rect.is_empty() {
        painter.clip(ctx, outer_clipped);
        painter.paint_group(ctx, painter.visible, 255);
    }
}

/// 圆角分色边框的几何与到设备像素的矩阵。
pub(crate) struct Ring {
    pub xf: Transform,
    pub bounds: Bounds,
    pub radii: Radii,
    pub widths: [f64; 4],
}

/// 画布原点与滚动补片的设备裁剪由上层提供。整圈边框只分解一次。
pub(crate) fn paint_ring(
    target: &mut Pixmap,
    clip: RasterClip,
    ring: Ring,
    colors: [[u8; 4]; 4],
    outer_clipped: bool,
) {
    let (bounds, [dx, dy]) = local_origin(ring.bounds);
    let mut ctx = Ctx {
        target,
        device: &clip,
        clip: clip.clone(),
        ts: ring.xf.pre_translate(dx, dy),
    };
    paint_colored(
        &mut ctx,
        bounds,
        ring.radii,
        ring.widths,
        colors,
        outer_clipped,
    );
}

/// 走 `BoxBorderPainter` 复杂路径画一组同色实线边框。输入为 CSS px（或已吸附的设备像素，
/// 此时 `dpr` 为 1），宽度顺序上、右、下、左；几何乘 `dpr` 后再经 `xf`（变换分组的矩阵）映射到
/// 设备。`clip` 为当前光栅裁剪，`bleed_clipping` 见
/// `Painter::paint`。
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_complex(
    surface: &mut Pixmap,
    clip: &RasterClip,
    dpr: f64,
    xf: Transform,
    bounds: Bounds,
    radii: Radii,
    widths: [f64; 4],
    color: [u8; 4],
    bleed_clipping: bool,
) {
    if color[3] == 0 {
        return;
    }
    let (bounds, [dx, dy]) = local_origin(bounds);
    let xf = xf.pre_translate(dx * dpr as f32, dy * dpr as f32);
    Painter::new(dpr, bounds, radii, widths, color).paint(surface, clip, xf, bleed_clipping);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alpha(p: &Pixmap, x: u32, y: u32) -> u8 {
        p.pixel(x, y).unwrap().alpha()
    }

    #[test]
    fn merged_layers_use_the_same_budget_as_the_group_they_replace() {
        let page = 32 * 1024 * 1024;
        let colors = [8, 32, 64, 128].map(|a| [7, 8, 9, a]);
        // 最底层仅一条边，可原地画，另三层与目标页一起达到上限。
        assert!(check_layer_budget(&colors, page, 0).is_ok());
        assert!(check_layer_budget(&colors, page, 1).is_err());
        assert!(check_layer_budget(&colors, page + 1, 0).is_err());
        assert!(check_layer_budget(&[[0, 0, 0, 255]; 4], page, 3).is_ok());
        assert!(check_layer_budget(&[[0, 0, 0, 128]; 4], page, 3).is_err());
    }

    #[test]
    fn scaled_side_widths_are_not_snapped_twice() {
        // 外框和缩放后的边宽同时进入帧。3 × 1.25 的边必须保留 3.75，
        // 否则内框、斜接和每条边填充会在不同的像素位置结束。
        let border = Painter::new(
            1.,
            [0., 0., 100., 50.],
            [[12.5, 5.]; 4],
            [0., 3.75, 8.75, 3.75],
            [1, 2, 3, 255],
        );
        assert_eq!(border.inner.rect, RectF::new(3.75, 0., 92.5, 41.25));
        assert_eq!(border.inner.radii[BL], [8.75, 0.]);
        assert_eq!(border.inner.radii[TR], [8.75, 5.]);
        assert_eq!(border.width(Side::Right), 3.75);
    }

    #[test]
    fn nested_layer_applies_parent_coverage_only_on_restore() {
        // 非零原点的补片中，首列只有一半落在父裁剪内。子层自身的裁剪仍应生效。
        let device = RasterClip::device_at(12, 8, 4, 3).crop_coverage([24, 18]);
        let mut parent = device.clone();
        parent.clip_rect(
            [12.5, 8., 16., 11.],
            Transform::identity(),
            ClipOp::Intersect,
            true,
        );
        let mut surface = Pixmap::new(4, 3).unwrap();
        let mut ctx = Ctx {
            target: &mut surface,
            device: &device,
            clip: parent.clone(),
            ts: Transform::identity(),
        };
        ctx.layer(0.5, |inside| {
            inside.clip.clip_rect(
                [12., 8., 15., 11.],
                Transform::identity(),
                ClipOp::Intersect,
                true,
            );
            inside.fill_rect([12., 8., 16., 11.], [255, 0, 0, 255]);
        });
        assert_eq!(ctx.clip.coverage(), parent.coverage());
        let mut expected = Pixmap::new(4, 3).unwrap();
        let mut child = Pixmap::new(4, 3).unwrap();
        for row in child.data_mut().chunks_exact_mut(16) {
            for px in row[..12].chunks_exact_mut(4) {
                px.copy_from_slice(&[255, 0, 0, 255]);
            }
        }
        layers::restore_layer(&mut expected, &child, 0.5, &parent);
        assert!(alpha(&expected, 0, 1) > 0 && alpha(&expected, 0, 1) < alpha(&expected, 1, 1));
        assert_eq!(surface.data(), expected.data());
    }

    #[test]
    fn translucent_sides_keep_their_relative_opacity_and_do_not_double_tint() {
        // 同一组有两条相邻的半透明边，另两条边分别更透明和完全不透明。
        let mut s = Pixmap::new(64, 64).unwrap();
        let device = RasterClip::device(64, 64);
        let mut ctx = Ctx {
            target: &mut s,
            device: &device,
            clip: device.clone(),
            ts: Transform::identity(),
        };
        paint_colored(
            &mut ctx,
            [4., 4., 56., 56.],
            [[12., 12.]; 4],
            [6.; 4],
            [
                [220, 0, 0, 128],
                [220, 0, 0, 128],
                [0, 200, 0, 64],
                [0, 0, 200, 255],
            ],
            false,
        );
        assert_eq!(alpha(&s, 32, 7), 128);
        assert_eq!(alpha(&s, 57, 32), 128);
        assert_eq!(alpha(&s, 32, 57), 64);
        assert_eq!(alpha(&s, 7, 32), 255);
        assert_eq!(alpha(&s, 32, 32), 0);
        // 右上角为同色同透明度的两条边，内部不允许产生半透明叠色深缝。
        assert!((4..16).all(|y| (48..60).all(|x| alpha(&s, x, y) <= 128)));
        assert_eq!(alpha(&s, 53, 10), 128);
    }

    #[test]
    fn inner_radii_shrink_per_dimension() {
        // 半径 (10, 4)、上边 6、左边 2：x 维 10 − 2 = 8，y 维 4 − 6 → 钳成 0。
        let pt = Painter::new(
            1.,
            [0., 0., 40., 40.],
            [[10., 4.]; 4],
            [6., 2., 6., 2.],
            [0, 0, 0, 255],
        );
        assert_eq!(pt.inner.radii[TL], [8., 0.]);
        assert_eq!(pt.inner.rect, RectF::new(2., 6., 36., 28.));
    }

    #[test]
    fn fractional_origin_moves_the_entire_border_including_side_clips() {
        let clip = RasterClip::device(96, 96);
        let color = [12, 93, 175, 255];
        for widths in [[1., 0., 0., 0.], [6., 2., 0., 2.]] {
            for (dx, dy) in [(0.25, 0.25), (0.5, 0.5), (-0.25, 0.75)] {
                // 等价的平移写入坐标或矩阵时，外框、内框和斜接线都只能移动一次。
                let paint = |x: f64, y: f64, ts: Transform| {
                    let mut s = Pixmap::new(96, 96).unwrap();
                    paint_complex(
                        &mut s,
                        &clip,
                        1.,
                        ts,
                        [x, y, 40., 40.],
                        [[10., 4.]; 4],
                        widths,
                        color,
                        false,
                    );
                    s
                };
                let scale = Transform::from_scale(1.5, 1.5);
                let moved = paint(8. + dx, 8. + dy, scale);
                let transformed = paint(8., 8., scale.pre_translate(dx as f32, dy as f32));
                assert_ne!(alpha(&moved, 40, 13), 0);
                assert!(
                    moved.data() == transformed.data(),
                    "偏移 {dx} {dy}，边宽 {widths:?}"
                );
            }
        }
    }

    #[test]
    fn find_intersection_keeps_value_on_parallel_lines() {
        let mut out = p(7., 7.);
        find_intersection(p(0., 0.), p(1., 0.), p(0., 1.), p(1., 1.), &mut out);
        assert_eq!(out, p(7., 7.));
        find_intersection(p(0., 0.), p(2., 2.), p(0., 2.), p(2., 0.), &mut out);
        assert_eq!(out, p(1., 1.));
    }

    #[test]
    fn rounded_top_only_border_stays_inside_the_top_band() {
        // 只有上边（宽 4）、四角半径 8：上边是曲线边，软斜接（相邻边不渲染），裁剪多边形
        // 从外角连到内角圆弧弦的交点，左右两侧向下延伸的部分被内角弦截掉。
        let mut s = Pixmap::new(40, 40).unwrap();
        paint_complex(
            &mut s,
            &RasterClip::device(40, 40),
            1.,
            Transform::identity(),
            [4., 4., 32., 32.],
            [[8., 8.]; 4],
            [4., 0., 0., 0.],
            [0, 0, 255, 255],
            false,
        );
        // 上沿中段整像素在边框内。
        assert_eq!(alpha(&s, 20, 5), 255);
        // 内框以下不画。
        assert_eq!(alpha(&s, 20, 9), 0);
        // 底边与左右边缺失。
        assert_eq!(alpha(&s, 20, 35), 0);
        assert_eq!(alpha(&s, 5, 20), 0);
    }

    #[test]
    fn three_sided_rounded_border_draws_curved_sides() {
        let mut s = Pixmap::new(40, 40).unwrap();
        paint_complex(
            &mut s,
            &RasterClip::device(40, 40),
            1.,
            Transform::identity(),
            [4., 4., 32., 32.],
            [[10., 10.]; 4],
            [3., 3., 0., 3.],
            [255, 0, 0, 255],
            false,
        );
        assert_eq!(alpha(&s, 20, 5), 255);
        assert_eq!(alpha(&s, 5, 20), 255);
        assert_eq!(alpha(&s, 34, 20), 255);
        assert_eq!(alpha(&s, 20, 35), 0);
        assert_eq!(alpha(&s, 20, 20), 0);
    }

    #[test]
    fn translucent_adjacent_sides_go_through_one_layer() {
        // 半透明、上边与左边相邻：在一个图层里以不透明色画，角上不会重叠加深。
        let mut s = Pixmap::new(40, 40).unwrap();
        paint_complex(
            &mut s,
            &RasterClip::device(40, 40),
            1.,
            Transform::identity(),
            [4., 4., 32., 32.],
            [[8., 8.]; 4],
            [4., 0., 0., 4.],
            [0, 0, 0, 128],
            false,
        );
        let corner = alpha(&s, 7, 7);
        let edge = alpha(&s, 20, 5);
        assert!(corner <= edge);
        assert_eq!(edge, 128);
    }

    #[test]
    fn clip_layer_bleed_skips_the_outer_clip() {
        // kBackgroundBleedClipLayer：外框裁剪已在图层上，复杂路径不再裁外框。只有上边、
        // 半径 8：不裁外框时左上角外侧（圆弧之外）的像素也会被上边的条带画到。
        let mut clipped = Pixmap::new(40, 40).unwrap();
        let mut unclipped = Pixmap::new(40, 40).unwrap();
        let device = RasterClip::device(40, 40);
        let args = (
            [4., 4., 32., 32.],
            [[8., 8.]; 4],
            [4., 0., 0., 0.],
            [0, 0, 255, 255],
        );
        paint_complex(
            &mut clipped,
            &device,
            1.,
            Transform::identity(),
            args.0,
            args.1,
            args.2,
            args.3,
            false,
        );
        paint_complex(
            &mut unclipped,
            &device,
            1.,
            Transform::identity(),
            args.0,
            args.1,
            args.2,
            args.3,
            true,
        );
        assert_eq!(alpha(&clipped, 4, 4), 0);
        assert!(alpha(&unclipped, 5, 5) > alpha(&clipped, 5, 5));
        assert_eq!(alpha(&unclipped, 20, 5), alpha(&clipped, 20, 5));
    }
}
