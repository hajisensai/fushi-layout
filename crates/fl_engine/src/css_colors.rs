//! CSS Color 常用颜色与 sRGB 表示。解析失败时整条声明失效，不把无效分量静默丢弃。

pub(super) fn parse_color(raw: &str) -> Option<[u8; 4]> {
    let lower = raw.trim().to_ascii_lowercase();
    let rgb = match lower.as_str() {
        "transparent" => return Some([0, 0, 0, 0]),
        "black" => 0x000000u32,
        "silver" => 0xc0c0c0,
        "gray" | "grey" => 0x808080,
        "white" => 0xffffff,
        "maroon" => 0x800000,
        "red" => 0xff0000,
        "purple" => 0x800080,
        "fuchsia" | "magenta" => 0xff00ff,
        "green" => 0x008000,
        "lime" => 0x00ff00,
        "olive" => 0x808000,
        "yellow" => 0xffff00,
        "navy" => 0x000080,
        "blue" => 0x0000ff,
        "teal" => 0x008080,
        "aqua" | "cyan" => 0x00ffff,
        "orange" => 0xffa500,
        "rebeccapurple" => 0x663399,
        "pink" => 0xffc0cb,
        "darkgray" | "darkgrey" => 0xa9a9a9,
        "lightgray" | "lightgrey" => 0xd3d3d3,
        _ => {
            if let Some(hex) = lower.strip_prefix('#') {
                if !hex.is_ascii() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return None;
                }
                let width = match hex.len() {
                    3 | 4 => 1,
                    6 | 8 => 2,
                    _ => return None,
                };
                let mut rgba = [255; 4];
                for (i, v) in rgba.iter_mut().take(hex.len() / width).enumerate() {
                    let byte = u8::from_str_radix(&hex[i * width..(i + 1) * width], 16).ok()?;
                    *v = if width == 1 { byte * 17 } else { byte };
                }
                return Some(rgba);
            }
            let inner = lower
                .strip_prefix("rgb(")
                .or_else(|| lower.strip_prefix("rgba("))?
                .strip_suffix(')')?;
            return rgb_function(inner);
        }
    };
    let [_, r, g, b] = rgb.to_be_bytes();
    Some([r, g, b, 255])
}

fn component(token: &str, max: f64) -> Option<u8> {
    let (raw, scale) = token.strip_suffix('%').map_or((token, max), |v| (v, 100.));
    let value = raw.parse::<f64>().ok().filter(|x| x.is_finite())?;
    Some(((value / scale).clamp(0., 1.) * 255.).round() as u8)
}

fn rgb_function(inner: &str) -> Option<[u8; 4]> {
    let mut rgb = [0, 0, 0, 255];
    let legacy = inner.contains(',');
    let (channels, alpha) = if legacy {
        let mut fields: Vec<_> = inner.split(',').map(str::trim).collect();
        let alpha = if fields.len() == 4 {
            fields.pop()
        } else {
            None
        };
        (fields, alpha)
    } else {
        let (body, alpha) = inner
            .split_once('/')
            .map_or((inner, None), |(v, a)| (v, Some(a.trim())));
        (body.split_ascii_whitespace().collect(), alpha)
    };
    if channels.len() != 3 {
        return None;
    }
    for (i, token) in channels.iter().enumerate() {
        if legacy && token.ends_with('%') != channels[0].ends_with('%') {
            return None;
        }
        rgb[i] = component(token, 255.)?;
    }
    if let Some(a) = alpha {
        rgb[3] = component(a, 1.)?;
    }
    Some(rgb)
}

#[cfg(test)]
mod tests {
    use super::parse_color;
    #[test]
    fn alpha_and_channels() {
        assert_eq!(parse_color("#f0a8"), Some([255, 0, 170, 136]));
        assert_eq!(parse_color("#ff00aa88"), Some([255, 0, 170, 136]));
        assert_eq!(
            parse_color("rgb(100% 50% 0 / 50%)"),
            Some([255, 128, 0, 128])
        );
        assert_eq!(
            parse_color("rgba(200, 128, 0, .5)"),
            Some([200, 128, 0, 128])
        );
        assert_eq!(parse_color("rgb(200, bogus, 128, 0)"), None);
        assert_eq!(parse_color("rgb(10 20 30 40)"), None);
        assert_eq!(parse_color("#0+10"), None);
        assert_eq!(parse_color("rgb(1.3 2 nan)"), None);
    }
}
