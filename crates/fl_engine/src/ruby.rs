//! CSS Ruby（`<ruby>` / `<rt>` / `<rp>`）均分与探出（overhang）算法，以及竖排纵中横（`text-combine-upright: all`）整形辅助。
//!
//! 对齐 Blink `ruby_utils.cc` / `JustificationUtils` 与 CSS Ruby / Writing Modes 规范：
//! - `ruby-align: space-around`：在 CJK 扩展机会之间均分间距，并在首尾各留半个间距（拉丁整词无内部机会时首尾各半居中）；
//! - `ruby-overhang: auto`：当 `<rt>` 宽于基文时，允许首尾探出相邻普通文本最多 `min(base_inset, rt_font_size / 2)`；
//! - 纵中横：优先保留自然宽度，超宽时尝试窄体字形，再等比压缩至可用宽度。

use rustybuzz::ttf_parser::Tag;
use rustybuzz::Feature;

use crate::fonts::{FontMetrics, LoadedFont};
use crate::text::{is_cjk_expansion_char, shape_run, ShapeOptions, ShapedGlyph};

/// 词间空格之后或中日韩文字的两侧可以分配额外间距。
pub(crate) fn ruby_expansion_gap(left: &str, right: &str) -> bool {
    left.chars()
        .next_back()
        .is_some_and(|ch| ch == ' ' || is_cjk_expansion_char(ch))
        || right.chars().next().is_some_and(is_cjk_expansion_char)
}

/// 对一条 Ruby 基文或注音的字素簇前进宽度按 `ruby-align: space-around` 展开到 `target_size`。
///
/// 返回 `(每个字素簇调整后的占位宽度, 首字符前的左/上内缩 inset)`。
pub fn distribute_ruby_space_around(
    cluster_texts: &[&str],
    natural_advances: &[f64],
    target_size: f64,
) -> (Vec<f64>, f64) {
    let n = natural_advances.len();
    if n == 0 {
        return (Vec::new(), 0.0);
    }
    let nat_total: f64 = natural_advances.iter().sum();
    let extra = (target_size - nat_total).max(0.0);
    if extra <= 1e-6 {
        return (natural_advances.to_vec(), 0.0);
    }

    // 统计相邻字素簇之间的内部扩展机会（任意一侧为 CJK 字符，或位于词间空格之后）。
    let mut gap_after = vec![false; n];
    let mut num_gaps: usize = 0;
    for i in 0..n.saturating_sub(1) {
        if ruby_expansion_gap(cluster_texts[i], cluster_texts[i + 1]) {
            gap_after[i] = true;
            num_gaps += 1;
        }
    }

    // 首尾各 0.5 份 + 每个内部间隔 1.0 份 = num_gaps + 1 份。
    let total_units = (num_gaps as f64) + 1.0;
    let gap = extra / total_units;
    let inset = gap / 2.0;

    let mut out = natural_advances.to_vec();
    out[0] += inset;
    for i in 0..n.saturating_sub(1) {
        if gap_after[i] {
            out[i] += gap;
        }
    }
    out[n - 1] += inset;
    (out, inset)
}

/// 计算 Ruby 首尾允许探出（overhang）量，对齐 Blink `ComputeRubyOverhang`。
pub fn compute_ruby_overhang(
    base_inset: f64,
    rt_font_size: f64,
    can_overhang_start: bool,
    can_overhang_end: bool,
) -> (f64, f64) {
    // Blink GetOverhang 使用整像素字号，再做整数除法。
    let limit = base_inset
        .max(0.0)
        .min((rt_font_size.round() / 2.0).floor());
    let start = if can_overhang_start { limit } else { 0.0 };
    let end = if can_overhang_end { limit } else { 0.0 };
    (start, end)
}

/// 计算水平排版下 `<rt>` 盒子的顶部 `y` 坐标与高度（空 `<rt>` 返回基线 `y` 与高度 `0`）。
pub fn horizontal_rt_vertical_span(
    base_text_top_y: f64,
    base_metrics: FontMetrics,
    rt_metrics: FontMetrics,
    rt_is_empty: bool,
    under: bool,
) -> (f64, f64) {
    if under {
        // 末像素下标加一得到字面边界。两者之间的距离由 typo 度量确定，
        // 不把 rt 字体自带的额外行距计入基线距离。
        let base_em_bottom = base_text_top_y
            + base_metrics.ascent
            + (base_metrics.typo_descent + 1.0).min(base_metrics.descent)
            + (rt_metrics.typo_ascent + 1.0).min(rt_metrics.ascent)
            - rt_metrics.ascent;
        if rt_is_empty {
            (base_em_bottom + rt_metrics.ascent, 0.0)
        } else {
            (base_em_bottom, rt_metrics.line_height_normal)
        }
    } else {
        let base_em_top = base_text_top_y + base_metrics.ascent
            - (base_metrics.typo_ascent + 1.0).min(base_metrics.ascent);
        let rt_top = base_em_top
            - (rt_metrics.typo_descent + 1.0).min(rt_metrics.descent)
            - rt_metrics.ascent;
        if rt_is_empty {
            (rt_top + rt_metrics.ascent, 0.0)
        } else {
            (rt_top, rt_metrics.line_height_normal)
        }
    }
}

/// 计算 `vertical-rl` 排版下 `<rt>` 盒子的左边缘 `x` 坐标与宽度（over 位于右侧，under 位于左侧）。
pub fn vertical_rl_rt_horizontal_span(
    base_col_x: f64,
    base_font_box_width: f64,
    base_font_size: f64,
    rt_font_size: f64,
    rt_metrics: FontMetrics,
    rt_is_empty: bool,
    under: bool,
) -> (f64, f64) {
    // 中央基线在字体盒中点。基文与注音分别按半个 em 向外取整，再将两个字面贴齐。
    let center = base_col_x + base_font_box_width / 2.0;
    let distance = (base_font_size / 2.0).ceil() + (rt_font_size / 2.0).ceil();
    let rt_center = center + if under { -distance } else { distance };
    let width = if rt_is_empty {
        0.0
    } else {
        rt_metrics.line_height_normal
    };
    (rt_center - width / 2.0, width)
}

/// 竖排纵中横（`text-combine-upright: all`）水平整形结果。
pub struct CombinedRun {
    pub total_width: f64,
    pub cluster_widths: Vec<f64>,
    pub glyphs: Vec<ShapedGlyph>,
}

/// 纵中横在行内方向占 1em；横向两端可各探出 0.05em（CSS Writing Modes §10.1.1）。
pub fn shape_text_combine(
    text: &str,
    cluster_ranges: &[(usize, usize)],
    font: &LoadedFont,
    font_size: f64,
    font_weight: u16,
    lang: Option<&str>,
) -> CombinedRun {
    shape_combined_glyphs(text, cluster_ranges, font, font_size, font_weight, lang).0
}

/// 同时保留最终的轮廓压缩比例。字形的坐标和前进量已压缩，栅格化时仍需缩放轮廓。
pub(crate) fn shape_combined_glyphs(
    text: &str,
    cluster_ranges: &[(usize, usize)],
    font: &LoadedFont,
    font_size: f64,
    font_weight: u16,
    lang: Option<&str>,
) -> (CombinedRun, f64) {
    let count = cluster_ranges.len();
    let shape = |extra_features: &[Feature]| {
        shape_run(
            text,
            font,
            ShapeOptions {
                font_size,
                font_weight,
                rtl: false,
                vertical: false,
                lang,
                letter_spacing: 0.0,
                word_spacing: 0.0,
                han_kerning: false,
                prev_char: None,
                next_char: None,
                extra_features,
            },
        )
    };
    let available = font_size * 1.1;
    let mut shaped = shape(&[]);
    // 由宽到窄尝试字体实际提供的替换，不能按字数强制将比例字形换成半宽。
    if shaped.total_advance > available {
        for tag in [b"hwid", b"twid", b"qwid"] {
            let candidate = shape(&[Feature::new(Tag::from_bytes(tag), 1, ..)]);
            if candidate.total_advance <= available {
                shaped = candidate;
                break;
            }
        }
    }

    let mut cluster_widths = vec![0.0_f64; count];
    for g in &shaped.glyphs {
        if let Some(pos) = cluster_ranges
            .iter()
            .position(|&(s, e)| s < e && g.cluster_byte >= s && g.cluster_byte < e)
        {
            cluster_widths[pos] += g.x_advance;
        }
    }

    let mut scale = 1.;
    let mut total_width = shaped.total_advance;
    let mut glyphs = shaped.glyphs;
    // 所有窄体都放不下时，从原始字形等比压缩，不损失比例字宽。
    if total_width > available && total_width > 0.0 {
        let ratio = available / total_width;
        scale = ratio;
        for w in &mut cluster_widths {
            *w *= ratio;
        }
        for g in &mut glyphs {
            g.x_advance *= ratio;
            g.x_offset *= ratio;
        }
        total_width = available;
    }

    (
        CombinedRun {
            total_width,
            cluster_widths,
            glyphs,
        },
        scale,
    )
}
