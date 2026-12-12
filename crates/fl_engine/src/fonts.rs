//! 锁定字体加载器、度量计算（对齐 Blink `line-height: normal`）与字体回退栈。

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};

use rustybuzz::ttf_parser;
use rustybuzz::{Face, UnicodeBuffer};

/// 单个已加载的 `@font-face` 字体文件。
#[derive(Debug, Clone)]
pub struct LoadedFont {
    pub family: String,
    pub data: Arc<Vec<u8>>,
    pub face_index: u32,
}

/// 从字体表按指定字号算出的垂直度量（CSS px）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FontMetrics {
    pub ascent: f64,
    pub descent: f64,
    pub line_gap: f64,
    /// `line-height: normal` 对应的整数 CSS px 行高（对齐 Blink `LineSpacing`）。
    pub line_height_normal: f64,
    /// OS/2 `sTypoAscender` 对应像素值（用于 Ruby 文本上沿定位）。
    pub typo_ascent: f64,
    /// OS/2 `-sTypoDescender` 对应像素值（用于 Ruby 文本下沿定位）。
    pub typo_descent: f64,
}

/// 文档级字体注册表（只加载 `@font-face` 声明的锁定字体，不做系统字体回退）。
#[derive(Debug, Default, Clone)]
pub struct FontRegistry {
    /// 小写族名 → 字体数据。
    faces: BTreeMap<String, Arc<RegisteredFont>>,
}

#[derive(Debug)]
struct RegisteredFont {
    font: LoadedFont,
    /// 同一字在测量、断行和最终排版中会多次查询。仅缓存 cmap 未命中后的分解探测。
    decompositions: Mutex<BTreeMap<char, bool>>,
}

impl RegisteredFont {
    fn supports(&self, ch: char) -> bool {
        let Ok(face) = ttf_parser::Face::parse(&self.font.data, self.font.face_index) else {
            return false;
        };
        if face.glyph_index(ch).is_some() {
            return true;
        }
        if icu_properties::sets::nfd_inert().contains(ch) {
            return false;
        }
        let mut cache = self
            .decompositions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *cache
            .entry(ch)
            .or_insert_with(|| can_shape_decomposition(face, ch))
    }
}

impl FontRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// 注册一个 `@font-face` 字体文件。
    pub fn load_file(&mut self, family: &str, path: &Path) -> Result<(), String> {
        let bytes =
            fs::read(path).map_err(|e| format!("读不到字体文件 {}：{e}", path.display()))?;
        // 预先验证字体头合法。
        Face::from_slice(&bytes, 0)
            .ok_or_else(|| format!("字体文件 {} 不是合法 TrueType/OpenType", path.display()))?;
        let key = normalize_family(family);
        self.faces.insert(
            key,
            Arc::new(RegisteredFont {
                font: LoadedFont {
                    family: family.to_owned(),
                    data: Arc::new(bytes),
                    face_index: 0,
                },
                decompositions: Mutex::default(),
            }),
        );
        Ok(())
    }

    /// 按族名查找已加载字体。
    pub fn get(&self, family: &str) -> Option<&LoadedFont> {
        self.faces
            .get(&normalize_family(family))
            .map(|entry| &entry.font)
    }

    /// 沿 `font-family` 回退栈查找第一个包含字符 `ch`（或其非控制基字符）的锁定字体。
    pub fn resolve_for_char(&self, stack: &[String], ch: char) -> Option<&LoadedFont> {
        let mut first_loaded: Option<&LoadedFont> = None;
        for fam in stack {
            let Some(entry) = self.faces.get(&normalize_family(fam)) else {
                continue;
            };
            first_loaded.get_or_insert(&entry.font);
            if entry.supports(ch) {
                return Some(&entry.font);
            }
        }
        first_loaded
    }

    /// 按 `font-family` 栈取主字体（第一个可用锁定字体），用于计算默认行高。
    pub fn primary_font(&self, stack: &[String]) -> Option<&LoadedFont> {
        stack.iter().find_map(|fam| self.get(fam))
    }
}

impl LoadedFont {
    /// 构建指定字重（可变字体 `wght` 轴）的 `rustybuzz::Face`。
    pub fn rustybuzz_face(&self, weight: u16) -> Option<Face<'_>> {
        let mut face = Face::from_slice(&self.data, self.face_index)?;
        if face.is_variable() {
            let _ = face.set_variation(ttf_parser::Tag::from_bytes(b"wght"), f32::from(weight));
        }
        Some(face)
    }

    /// 计算对齐 Blink `SimpleFontData::PlatformInit` 的垂直度量。
    pub fn metrics(&self, font_size: f64) -> FontMetrics {
        let Ok(face) = ttf_parser::Face::parse(&self.data, self.face_index) else {
            let asc = (font_size * 0.8).round();
            let desc = (font_size * 0.2).round();
            return FontMetrics {
                ascent: asc,
                descent: desc,
                line_gap: 0.0,
                line_height_normal: (font_size * 1.2).round(),
                typo_ascent: asc,
                typo_descent: desc,
            };
        };

        let upem = f64::from(face.units_per_em()).max(1.0);
        let scale = font_size / upem;

        // Blink / Skia 规则：若 OS/2 表设置 USE_TYPO_METRICS（fsSelection bit 7）优先用 typo 度量，
        // 否则用 hhea 度量（Google Noto 家族与 Blink 一致）。
        let (raw_asc, raw_desc, raw_gap) = match face.tables().os2 {
            Some(os2) if os2.use_typographic_metrics() => (
                f64::from(os2.typographic_ascender()),
                f64::from(-os2.typographic_descender()),
                f64::from(os2.typographic_line_gap()),
            ),
            _ => (
                f64::from(face.ascender()),
                f64::from(-face.descender()),
                f64::from(face.line_gap()),
            ),
        };

        // Blink `FontMetrics::Ascent/Descent/LineSpacing` 对 ascent、descent、line_gap 分别取整。
        let ascent = (raw_asc * scale).round();
        let descent = (raw_desc * scale).round();
        let line_gap = (raw_gap * scale).round();
        let line_height_normal = (ascent + descent + line_gap).max(1.0);

        let (typo_ascent, typo_descent) = match face.tables().os2 {
            Some(os2) => (
                // Blink `SimpleFontData::PlatformInit` 对 OS/2 typo 度量向零取整（截断为整数像素）。
                (f64::from(os2.typographic_ascender()) * scale).floor(),
                (f64::from(-os2.typographic_descender()) * scale).floor(),
            ),
            None => (ascent, descent),
        };

        FontMetrics {
            ascent,
            descent,
            line_gap,
            line_height_normal,
            typo_ascent,
            typo_descent,
        }
    }

    /// OS/2 的上下度量之和未必是 1em。保留其比例供注音布局按实际字号归一化。
    pub(crate) fn typo_ascent_ratio(&self) -> Option<f64> {
        let face = ttf_parser::Face::parse(&self.data, self.face_index).ok()?;
        let os2 = face.tables().os2?;
        let ascent = f64::from(os2.typographic_ascender());
        let descent = -f64::from(os2.typographic_descender());
        (ascent > 0.0 && descent >= 0.0).then(|| ascent / (ascent + descent))
    }

    /// 字体 cmap 是否含字符 `ch`。
    pub fn has_glyph(&self, ch: char) -> bool {
        ttf_parser::Face::parse(&self.data, self.face_index)
            .is_ok_and(|face| face.glyph_index(ch).is_some())
    }

    /// 检查字符 `ch` 在该字体中是否为全宽字形（水平前进宽度 >= 0.9 * upem）。
    pub fn is_fullwidth_char(&self, ch: char) -> bool {
        let Ok(face) = ttf_parser::Face::parse(&self.data, self.face_index) else {
            return false;
        };
        let Some(gid) = face.glyph_index(ch) else {
            return false;
        };
        let upem = f64::from(face.units_per_em()).max(1.0);
        face.glyph_hor_advance(gid)
            .is_some_and(|adv| f64::from(adv) >= upem * 0.9)
    }
}

/// 预组字符可能没有自己的 cmap 条目，但可由同一字体的基字和附加符号组成。
/// 仅在查表失败且字符可能发生规范分解时试整形，缺少任何一个字形都继续回退。
fn can_shape_decomposition(face: ttf_parser::Face<'_>, ch: char) -> bool {
    let mut buf = UnicodeBuffer::new();
    buf.add(ch, 0);
    let shaped = rustybuzz::shape(&Face::from_face(face), &[], buf);
    let glyphs = shaped.glyph_infos();
    !glyphs.is_empty() && glyphs.iter().all(|g| g.glyph_id != 0)
}

fn normalize_family(family: &str) -> String {
    family
        .trim()
        .trim_matches('"')
        .trim_matches('\'')
        .trim()
        .to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "需要 conformance/fonts/files 中的锁定字体"]
    fn fallback_checks_the_whole_decomposition() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/fonts/files");
        let mut fonts = FontRegistry::new();
        fonts.load_file("kr", &dir.join("NotoSansKR.ttf")).unwrap();
        fonts
            .load_file("serif", &dir.join("NotoSerif.ttf"))
            .unwrap();
        let stack = ["kr".to_owned(), "serif".to_owned()];
        let kr = fonts.get("kr").unwrap();
        assert!(!kr.has_glyph('ź') && kr.has_glyph('z') && kr.has_glyph('\u{301}'));
        assert!(!kr.has_glyph('ą') && kr.has_glyph('a') && !kr.has_glyph('\u{328}'));
        for (ch, expected) in [('ź', "kr"), ('ą', "serif"), ('Ł', "serif")] {
            assert_eq!(fonts.resolve_for_char(&stack, ch).unwrap().family, expected);
        }
        // 同名字体被替换后，不能沿用之前的阴性缓存。
        fonts.load_file("kr", &dir.join("NotoSerif.ttf")).unwrap();
        assert_eq!(fonts.resolve_for_char(&stack, 'ą').unwrap().family, "kr");
    }
}
