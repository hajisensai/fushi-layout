//! 排版引擎的文本断行候选实现。

use std::{borrow::Cow, ops::Range};

use icu_locale_core::{subtags::language, LanguageIdentifier};
use icu_segmenter::options::{LineBreakOptions, LineBreakStrictness};
use icu_segmenter::{LineSegmenter, LineSegmenterBorrowed};

/// 按内容语言和 CSS `line-break` 选项计算软换行。
pub struct LineBreaker {
    segmenter: LineSegmenterBorrowed<'static>,
    tailor_double_quotes: bool,
}

impl LineBreaker {
    pub fn new(language: &LanguageIdentifier, strictness: LineBreakStrictness) -> Self {
        let mut options = LineBreakOptions::default();
        options.content_locale = Some(language);
        options.strictness = Some(strictness);
        Self {
            segmenter: LineSegmenter::new_dictionary(options),
            tailor_double_quotes: [language!("zh"), language!("ja")].contains(&language.language),
        }
    }

    /// 将一个已处理空白与强制换行的段落折行，返回各行的 UTF-8 字节范围。
    /// `measure` 返回候选行在行内轴上的长度，单位与 `available` 一致，且随候选行增长不减。
    /// 若最短的不可分段已超过行宽，保留整段并允许溢出。
    pub fn wrap_paragraph(
        &self,
        text: &str,
        available: u32,
        mut measure: impl FnMut(Range<usize>) -> u32,
    ) -> Vec<Range<usize>> {
        let segment_text = self.text_for_segmentation(text);
        let mut lines = Vec::new();
        let mut start = 0;
        let mut last_break = 0;

        for end in self.segmenter.segment_str(&segment_text).skip(1) {
            if last_break > start && measure(start..end) > available {
                lines.push(start..last_break);
                start = last_break;
            }
            last_break = end;
        }

        if start < text.len() {
            lines.push(start..text.len());
        }
        lines
    }

    fn text_for_segmentation<'a>(&self, text: &'a str) -> Cow<'a, str> {
        if !self.tailor_double_quotes || !text.contains(['“', '”']) {
            return Cow::Borrowed(text);
        }

        // ICU4C 的 line_cj 将 U+201C 和 U+201D 分别归为 OP、CL。
        // ICU4X 2.1 尚未应用此规则。用等长的角引号提供同类属性，保留 UTF-8 偏移和原文度量。
        Cow::Owned(
            text.chars()
                .map(|ch| match ch {
                    '“' => '「',
                    '”' => '」',
                    _ => ch,
                })
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use icu_locale_core::langid;

    #[test]
    fn chinese_punctuation_stays_with_its_text_at_the_line_boundary() {
        let breaker = LineBreaker::new(&langid!("zh-CN"), LineBreakStrictness::Strict);

        for (text, expected) in [
            ("窗前风雨，灯火微明。", ["窗前风", "雨，灯火", "微明。"]),
            ("她低声“等等”又回头。", ["她低声", "“等等”", "又回头。"]),
            ("“风雨来！”灯火微明。", ["“风雨", "来！”灯", "火微明。"]),
        ] {
            let lines = breaker.wrap_paragraph(text, 4, |line| text[line].chars().count() as u32);
            let actual: Vec<&str> = lines.into_iter().map(|range| &text[range]).collect();
            assert_eq!(actual, expected);
        }
    }

    #[test]
    fn an_unbreakable_run_can_overflow_without_losing_text() {
        let breaker = LineBreaker::new(&langid!("zh-CN"), LineBreakStrictness::Strict);
        let text = "天气。";
        let lines = breaker.wrap_paragraph(text, 1, |line| text[line].chars().count() as u32);
        let actual: Vec<&str> = lines.into_iter().map(|range| &text[range]).collect();
        assert_eq!(actual, ["天", "气。"]);
        assert!(breaker.wrap_paragraph("", 1, |_| 0).is_empty());
    }

    #[test]
    fn chinese_normal_line_break_preserves_sentence_punctuation() {
        let breaker = LineBreaker::new(&langid!("zh-CN"), LineBreakStrictness::Normal);
        for (text, expected) in [
            ("池边春水。风过桥头。", ["池边春", "水。风过", "桥头。"]),
            ("他问道“风停了吗？”", ["他问道", "“风停了", "吗？”"]),
        ] {
            let lines = breaker.wrap_paragraph(text, 4, |line| text[line].chars().count() as u32);
            let actual: Vec<&str> = lines.into_iter().map(|range| &text[range]).collect();
            assert_eq!(actual, expected);
        }
    }
}
