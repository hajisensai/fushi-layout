//! Blink 仍接受的 `-webkit-` 旧图片函数的语法检查：`-webkit-gradient()`、
//! `-webkit-[repeating-]radial-gradient()` 与 `-webkit-cross-fade()`。它们合法但暂不绘制，
//! 合法性决定整条背景声明是否生效。`-webkit-[repeating-]linear-gradient()` 由 [`super::syntax`]
//! 解析并绘制；Blink 不接受 `-webkit-conic-gradient()` 与 `-moz-*`，这里同样不认。
//! 对应 Blink `css_parsing_utils.cc` 的 `ConsumeDeprecatedGradient`、
//! `ConsumeDeprecatedRadialGradient` 与 `ConsumeCrossFade`，逐条写法已用 `CSS.supports` 核对。
use super::super::css_position::{self, Syntax};
use super::super::presentation::{calculated_number, is_number_or_percentage, literal_number};
use super::super::query_cond::MAX_DEPTH;
use super::super::{
    parse_length_percentage, split_top_level, split_top_level_ws, LengthContext, LengthPercentage,
};
use super::color::StopColor;

/// `depth` 为外层图片函数的层数。`image` 按给定层数判断 `-webkit-cross-fade()` 的操作数
/// 是否为合法的 `<image> | none`。嵌套超过 [`MAX_DEPTH`] 层非法。
pub(super) fn valid(
    token: &str,
    ctx: LengthContext,
    depth: usize,
    image: impl Fn(&str, usize) -> bool,
) -> bool {
    let Some((name, args)) = token
        .trim()
        .strip_suffix(')')
        .and_then(|t| t.split_once('('))
    else {
        return false;
    };
    let args = split_top_level(args, b',');
    match name.to_ascii_lowercase().as_str() {
        "-webkit-gradient" => gradient(&args),
        "-webkit-radial-gradient" | "-webkit-repeating-radial-gradient" => radial(&args, ctx),
        "-webkit-cross-fade" if depth < MAX_DEPTH => {
            matches!(args.as_slice(), [a, b, ratio] if number_or_percentage(ratio)
                && image(a, depth + 1)
                && image(b, depth + 1))
        }
        _ => false,
    }
}

fn number_or_percentage(token: &str) -> bool {
    is_number_or_percentage(token.trim())
}

/// 负的字面值非法；计算式越界时钳制（CSS Values 4 §10.12）。
fn nonnegative_number(token: &str) -> bool {
    let t = token.trim();
    literal_number(t).is_some_and(|v| v >= 0.) || calculated_number(t).is_some()
}

fn one_of(token: Option<&&str>, keywords: &[&str]) -> bool {
    token.is_some_and(|t| keywords.iter().any(|k| t.eq_ignore_ascii_case(k)))
}

/// `linear | radial, <点> [, <半径>], <点> [, <半径>] [, <色标>]*`。没有色标也合法。
fn gradient(args: &[&str]) -> bool {
    let kind = args.first().map(|t| t.trim().to_ascii_lowercase());
    match (kind.as_deref(), args) {
        (Some("linear"), [_, from, to, stops @ ..]) => {
            point(from) && point(to) && stops.iter().all(|s| function_stop(s))
        }
        (Some("radial"), [_, from, r0, to, r1, stops @ ..]) => {
            point(from)
                && point(to)
                && [r0, r1].iter().all(|r| nonnegative_number(r))
                && stops.iter().all(|s| function_stop(s))
        }
        _ => false,
    }
}

/// 先横后纵，每轴为关键字、无单位数字或百分比。
fn point(token: &str) -> bool {
    let axis = |t: &str, keywords: &[&str]| one_of(Some(&t), keywords) || number_or_percentage(t);
    matches!(split_top_level_ws(token).as_slice(),
        [x, y] if axis(x, &["left", "center", "right"]) && axis(y, &["top", "center", "bottom"]))
}

/// `from(<color>)`、`to(<color>)` 或 `color-stop(<number> | <percentage>, <color>)`。
fn function_stop(token: &str) -> bool {
    let Some((name, args)) = token
        .trim()
        .strip_suffix(')')
        .and_then(|t| t.split_once('('))
    else {
        return false;
    };
    // 直接写 currentcolor 非法。
    let color =
        |t: &str| !t.trim().eq_ignore_ascii_case("currentcolor") && StopColor::parse(t).is_some();
    match (
        name.to_ascii_lowercase().as_str(),
        split_top_level(args, b',').as_slice(),
    ) {
        ("from" | "to", [c]) => color(c),
        ("color-stop", [at, c]) => number_or_percentage(at) && color(c),
        _ => false,
    }
}

/// `[<一或两值位置>,]? [[<形状> || <范围>] ,? | <length-percentage>{2} ,?]? <色标>#`。
fn radial(args: &[&str], ctx: LengthContext) -> bool {
    const SHAPE: [&str; 2] = ["circle", "ellipse"];
    const EXTENT: [&str; 6] = [
        "closest-side",
        "closest-corner",
        "farthest-side",
        "farthest-corner",
        "contain",
        "cover",
    ];
    let mut parts: Vec<_> = args.iter().map(|a| split_top_level_ws(a)).collect();
    if parts.first().is_some_and(|p| {
        matches!(p.len(), 1 | 2) && css_position::parse(p, Syntax::Position, ctx).is_some()
    }) {
        parts.remove(0);
    }
    let Some(head) = parts.first_mut() else {
        return false;
    };
    let mut used = usize::from(one_of(head.first(), &SHAPE));
    if one_of(head.get(used), &EXTENT) {
        used += 1;
        if used == 1 && one_of(head.get(1), &SHAPE) {
            used += 1;
        }
    }
    // 只有字面值按符号判断，数学函数求值为负时钳制（CSS Values 4 §10.12）。
    let length = |t: &&str| {
        parse_length_percentage(t, ctx).is_some_and(|v| {
            t.ends_with(')')
                || !matches!(v, LengthPercentage::Px(n) | LengthPercentage::Percent(n) if n < 0.)
        })
    };
    if used == 0 && head.first().is_some_and(length) {
        if !head.get(1).is_some_and(length) {
            return false;
        }
        used = 2;
    }
    head.drain(..used);
    // 形状后的逗号可省，余下的记号是第一个色标。
    if used > 0 && head.is_empty() {
        parts.remove(0);
    }
    !parts.is_empty()
        && parts.iter().all(|p| {
            // 旧语法没有颜色提示。
            matches!(p.as_slice(), [color, at @ ..] if at.len() <= 2
                && StopColor::parse(color).is_some()
                && at.iter().all(|t| parse_length_percentage(t, ctx).is_some()))
        })
}

#[cfg(test)]
mod tests {
    use super::super::super::CascadedColor;
    use super::super::layers::parse_shorthand;
    use super::*;

    /// 被测图片在上、标准渐变在下。返回各层是否绘制与底色；整条声明被丢弃时为 `None`。
    fn shorthand(image: &str) -> Option<(Vec<bool>, CascadedColor)> {
        let ctx = LengthContext {
            em: 16.,
            root_fs: 16.,
            viewport_w: 200.,
            viewport_h: 100.,
            percent_base: None,
        };
        parse_shorthand(&format!("{image}, linear-gradient(red, blue) #222"), ctx)
            .map(|(bg, color)| (bg.images.iter().map(Option::is_some).collect(), color))
    }

    // 期望值取自 Chromium 的 CSS.supports('background', '#222 ' + 值)。
    #[test]
    fn legacy_images_keep_the_layer_and_the_shorthand_color() {
        for css in [
            "-webkit-radial-gradient(#333,#111)",
            "-webkit-radial-gradient(center, circle, red, blue)",
            "-webkit-radial-gradient(center top, circle cover, red, blue)",
            "-webkit-radial-gradient(center, circle red, blue)",
            "-webkit-radial-gradient(center, contain ellipse, red 10%, blue 20px)",
            "-webkit-radial-gradient(10px 20%, 30px 40px, red, blue)",
            "-webkit-radial-gradient(red 10% 20%, blue)",
            "-webkit-radial-gradient(red)",
            "-webkit-repeating-radial-gradient(red, blue 20px)",
            "-webkit-gradient(linear, left top, left bottom, from(#333), to(#111))",
            "-webkit-gradient(linear, 0 0, 0 100%, from(red), color-stop(50%, green), color-stop(0.7, green), to(blue))",
            "-webkit-gradient(radial, center center, 0, center center, 460, from(red), to(blue))",
            "-webkit-gradient(linear, left top, left bottom)",
            "-webkit-cross-fade(url(a.png), url(b.png), 50%)",
            "-webkit-cross-fade(none, linear-gradient(red, blue), 0.5)",
            "-webkit-cross-fade(url(b.png), -webkit-gradient(linear, 0 0, 0 0), 50%)",
            // CSS Values 4 §10：数值与百分比可写成数学函数。
            "-webkit-cross-fade(url(a.png), url(b.png), calc(1 / 2))",
            "-webkit-cross-fade(url(a.png), url(b.png), CALC(25% + 25%))",
            "-webkit-cross-fade(url(a.png), url(b.png), min(1, 2))",
            "-webkit-cross-fade(url(a.png), url(b.png), +.5e0)",
            "-webkit-gradient(linear, calc(1) calc(50%), 0 0, color-stop(calc(1 / 2), red))",
            // CSS Values 4 §10.12：计算式越界时钳制，不使声明失效。
            "-webkit-gradient(radial, 0 0, calc(0 - 1), 0 0, 5, from(red))",
            "-webkit-radial-gradient(center, calc(0px - 5px) 20px, red, blue)",
            "-webkit-radial-gradient(center, 20px min(-5px, 1px), red, blue)",
            "-webkit-radial-gradient(-webkit-link, blue)",
            "-webkit-repeating-radial-gradient(-webkit-link, blue)",
        ] {
            assert_eq!(
                shorthand(css),
                Some((
                    vec![false, true],
                    CascadedColor::Absolute([34, 34, 34, 255])
                )),
                "{css}"
            );
        }
    }

    #[test]
    fn images_rejected_by_blink_still_drop_the_shorthand() {
        for css in [
            "-webkit-conic-gradient(red, blue)",
            "-webkit-repeating-conic-gradient(red, blue)",
            "-moz-radial-gradient(red, blue)",
            "-moz-linear-gradient(red, blue)",
            "-webkit-repeating-gradient(linear, 0 0, 0 0)",
            "-webkit-radial-gradient(bogus)",
            "-webkit-radial-gradient(red, 30%, blue)",
            "-webkit-radial-gradient(red, blue,)",
            "-webkit-radial-gradient(circle at center, red, blue)",
            "-webkit-radial-gradient(circle circle, red, blue)",
            "-webkit-radial-gradient(center, circle 30px, red, blue)",
            "-webkit-radial-gradient(10px 20%, 30px, red, blue)",
            "-webkit-radial-gradient(10px 20%, -30px 40px, red, blue)",
            "-webkit-radial-gradient(left 10px top 10px, circle, red, blue)",
            "-webkit-gradient(conic, 0 0, 0 0, from(red), to(blue))",
            "-webkit-gradient(linear, left, right, from(red), to(blue))",
            "-webkit-gradient(linear, top left, 0 0, from(red), to(blue))",
            "-webkit-gradient(linear, 10px 0, 0 0, from(red), to(blue))",
            "-webkit-gradient(linear, 0 0, 0 0, red, blue)",
            "-webkit-gradient(linear, 0 0, 0 0, from(currentcolor), to(blue))",
            "-webkit-gradient(linear, 0 0, 0 0, color-stop(10px, red))",
            "-webkit-gradient(radial, 0 0, 5px, 0 0, 460, from(red))",
            "-webkit-gradient(radial, 0 0, 0, 0 0, -460, from(red))",
            "-webkit-cross-fade(url(a.png), url(b.png))",
            "-webkit-cross-fade(url(a.png), url(b.png), 50px)",
            "-webkit-cross-fade(red, url(b.png), 50%)",
            // 百分号紧跟数字；小数点后必须有数字（CSS Syntax 3 §4.3.12）。
            "-webkit-cross-fade(url(a.png), url(b.png), 50 %)",
            "-webkit-cross-fade(url(a.png), url(b.png), 5.)",
            "-webkit-cross-fade(url(a.png), url(b.png), calc(1px))",
            "-webkit-cross-fade(url(a.png), url(b.png), calc(1 + 50%))",
            "-webkit-gradient(linear, 0 0, 0 0, color-stop(50 %, red))",
            "-webkit-gradient(linear, 5. 0, 0 0, from(red))",
            "-webkit-gradient(radial, 0 0, calc(50%), 0 0, 5, from(red))",
            "-webkit-radial-gradient(center, 20px -5px, red, blue)",
        ] {
            assert_eq!(shorthand(css), None, "{css}");
        }
    }

    /// 嵌套 32 层合法，再深整条声明失效。两个操作数位置同样计数。
    #[test]
    fn cross_fade_nesting_is_bounded() {
        let first = |n: usize| "-webkit-cross-fade(".repeat(n) + "none" + &", none, 1)".repeat(n);
        let second = |n: usize| "-webkit-cross-fade(none, ".repeat(n) + "none" + &", 1)".repeat(n);
        let kept = Some((
            vec![false, true],
            CascadedColor::Absolute([34, 34, 34, 255]),
        ));
        for n in [1, 31, 32] {
            assert_eq!(shorthand(&first(n)), kept, "{n}");
            assert_eq!(shorthand(&second(n)), kept, "{n}");
        }
        for n in [33, 10_000] {
            assert!(shorthand(&first(n)).is_none(), "{n}");
            assert!(shorthand(&second(n)).is_none(), "{n}");
        }
    }
}
