//! CSS Fonts 4 字体族名的默认无大小写匹配。输入已经是字面族名。
//! 使用 Unicode 18.0.0 CaseFolding.txt 的 C、F 映射，不依赖工具链的 Unicode 版本。

#[path = "../data/family-fold/table.rs"]
mod table;

enum Mapping {
    /// 源区间起点、目标起点、源步长。同一段内源和目标的差值恒定。
    Range(u32, u32, u32),
    /// 仅表中指定的单个标量映射为多个标量。
    Text(&'static str),
}

/// 保留引号、空白及规范等价形式的差异。CSS 语法由调用者解析。
pub(super) fn fold(family: &str) -> String {
    let mut result = String::with_capacity(family.len());
    let (first, last, target) = table::ASCII;
    for ch in family.chars() {
        if ch.is_ascii() {
            let byte = ch as u8;
            result.push(if (first..=last).contains(&byte) {
                char::from(target + (byte - first))
            } else {
                ch
            });
            continue;
        }
        let cp = u32::from(ch);
        // 区间按闭区间终点排序。间隙、交错区间未命中的一侧以及表外标量保持原值。
        let i = table::MAPPINGS.partition_point(|&(end, _)| end < cp);
        match table::MAPPINGS.get(i) {
            Some(&(end, Mapping::Text(text))) if end == cp => result.push_str(text),
            Some(&(_, Mapping::Range(first, target, step)))
                if cp >= first && (cp - first) % step == 0 =>
            {
                let mapped = char::from_u32(target + (cp - first)).expect("折叠表目标须为合法标量");
                result.push(mapped);
            }
            _ => result.push(ch),
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::fold;

    #[test]
    fn literal_family_keeps_spaces_quotes_and_normalization_form() {
        assert_eq!(fold(""), "");
        assert_eq!(fold("\t 'A  B' \"C\"\u{a0}"), "\t 'a  b' \"c\"\u{a0}");
        assert_eq!(fold("É E\u{301}"), "é e\u{301}");
        assert_ne!(fold("É"), fold("E\u{301}"));
        assert_eq!(fold("Ａ①"), "ａ①");
    }

    #[test]
    fn full_non_turkic_mappings_are_context_free() {
        assert_eq!(fold("Straße STRAẞE ﬃ"), "strasse strasse ffi");
        assert_eq!(fold("Iİıi"), "ii\u{307}ıi");
        assert_eq!(fold("Σςσ ΟΣ"), "σσσ οσ");
        assert_eq!(fold("ΐ"), "ι\u{308}\u{301}");
        // 切罗基字母按大写折叠；Unicode 18.0 的 U+1DF95 需选 F 而非 S。
        assert_eq!(fold("\u{ab70}\u{13a0}"), "\u{13a0}\u{13a0}");
        assert_eq!(fold("\u{1df40}\u{1df95}"), "\u{1df41}ss");
    }

    #[test]
    fn gaps_alternating_pairs_and_scalar_limits() {
        assert_eq!(fold("@AZ[ßà"), "@az[ssà");
        assert_eq!(fold("ĀāĂăĄą"), "āāăăąą");
        assert_eq!(
            fold("\u{10400}\u{10427}\u{10428}"),
            "\u{10428}\u{1044f}\u{10428}"
        );
        let unchanged = "\0\u{d7ff}\u{e000}字😀\u{10ffff}";
        assert_eq!(fold(unchanged), unchanged);
    }

    #[test]
    fn every_scalar_is_stable_after_one_fold() {
        // 分别统计恒等、单标量、双标量、三标量结果。生成器另逐条对照原始 C/F 数据。
        let mut counts = [0; 4];
        let mut buf = [0; 4];
        for ch in (0..=0x10ffff).filter_map(char::from_u32) {
            let raw: &str = ch.encode_utf8(&mut buf);
            let folded = fold(raw);
            if folded == raw {
                counts[0] += 1;
            } else {
                assert_eq!(fold(&folded), folded);
                counts[folded.chars().count()] += 1;
            }
        }
        assert_eq!(counts, [1_110_458, 1_501, 89, 16]);
    }
}
