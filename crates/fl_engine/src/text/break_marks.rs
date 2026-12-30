//! 语种规范与 CSS 在 UAX #14 之外增减的断点：行首禁则、中文单引号、break-spaces。
use super::{is_east_asian_fwh, is_letter_or_number, LbUnit, LineBreak, UaxLb, WritingSystem};
use icu_properties::{maps, GeneralCategory};

/// CLREQ 行首禁则的基本级列出连接号、间隔号、分隔号。KLREQ 글줄 시작 금칙 列出
/// cl-05 与 cl-07，不含分隔号。其余成员已由 UAX #14 LB13、LB21 禁止。
/// loose 与 anywhere 由作者放开。
pub(super) fn forbidden_marks(line_break: LineBreak, system: WritingSystem) -> &'static [char] {
    match (line_break, system) {
        (LineBreak::Loose | LineBreak::Anywhere, _) => &[],
        (_, WritingSystem::Chinese) => &['\u{b7}', '\u{2014}', '\u{ff0f}', '\u{ff5e}'],
        (_, WritingSystem::Korean) => &['\u{b7}', '\u{2014}', '\u{ff5e}'],
        _ => &[],
    }
}

/// 只禁止符号之前的断点，不改写它的行断类：改成 NS 会让 `a·b` 在间隔号后变得可断。
/// 连用的 —— 是破折号，不属于连接号。
pub(super) fn forbids_mark(units: &[LbUnit], i: usize, marks: &[char]) -> bool {
    let mark = units[i].base_char;
    let left = &units[i - 1];
    if !marks.contains(&mark) || left.base_char == '\t' || ends_with_space(left.raw_lb) {
        return false;
    }
    mark != '\u{2014}'
        || (units[i - 1].base_char != mark
            && units.get(i + 1).is_none_or(|next| next.base_char != mark))
}

fn ends_with_space(lb: UaxLb) -> bool {
    matches!(
        lb,
        UaxLb::Space
            | UaxLb::ZWSpace
            | UaxLb::MandatoryBreak
            | UaxLb::CarriageReturn
            | UaxLb::LineFeed
            | UaxLb::NextLine
    )
}

/// CSS Text 3 §3 中 break-spaces 的断点。`left` 是保留的空格、制表符或其他空格分隔符。
/// §5 要求 WJ、ZW、GL 的行为优先，强制换行符与组合符之前也不能断。
pub(super) fn breaks_after_preserved_space(left: char, right: UaxLb) -> bool {
    let lb = maps::line_break().get(left);
    let space = matches!(left, ' ' | '\t')
        || (lb != UaxLb::Glue
            && maps::general_category().get(left) == GeneralCategory::SpaceSeparator);
    space
        && !matches!(
            right,
            UaxLb::WordJoiner
                | UaxLb::ZWSpace
                | UaxLb::CombiningMark
                | UaxLb::ZWJ
                | UaxLb::MandatoryBreak
                | UaxLb::CarriageReturn
                | UaxLb::LineFeed
                | UaxLb::NextLine
        )
}

/// CLREQ 只禁止开始引号在行尾、结束引号在行首，外侧可断。单引号与双引号同样按
/// OP、CL 处理，U+2019 作撇号时保持 QU。右侧是西文字母或数字，并且左侧也是西文
/// （don’t）、左侧是空格或开始标点（‘the ’90s’，结束引号不会紧跟在它们后面），或者
/// 没有待闭合的开始引号（’97）时，都是撇号。
pub(super) fn classify_single_quotes(units: &mut [LbUnit]) {
    let western = |unit: &LbUnit| is_letter_or_number(unit.gc) && !is_east_asian_fwh(unit.ea);
    let mut open = false;
    for i in 0..units.len() {
        let class = match units[i].base_char {
            '\u{2018}' => {
                open = true;
                UaxLb::OpenPunctuation
            }
            '\u{2019}' => {
                let elided = i > 0 && {
                    let left = &units[i - 1];
                    western(left)
                        || ends_with_space(left.raw_lb)
                        || matches!(left.base_char, '\t' | '\u{a0}' | '\u{3000}' | '\u{201c}')
                        || left.base_lb == UaxLb::OpenPunctuation
                };
                if units.get(i + 1).is_some_and(western) && (elided || !open) {
                    continue;
                }
                open = false;
                UaxLb::ClosePunctuation
            }
            _ => continue,
        };
        units[i].base_lb = class;
        units[i].eff_lb = class;
        units[i].profile_reclassified = true;
    }
}
