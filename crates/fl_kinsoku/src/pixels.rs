//! PNG 对照。L2 只豁免参考字形覆盖边缘，L3 逐像素检查。

use tiny_skia::{Pixmap, PremultipliedColorU8};

pub fn differences(
    reference: &Pixmap,
    actual: &Pixmap,
    background: Option<&Pixmap>,
    coverage: Option<&Pixmap>,
) -> Result<usize, String> {
    let dimensions = |image: &Pixmap| (image.width() as usize, image.height() as usize);
    let (width, height) = dimensions(reference);
    if dimensions(actual) != (width, height)
        || background.is_some_and(|image| dimensions(image) != (width, height))
    {
        return Err("PNG 尺寸不一致".into());
    }

    if let Some(image) = coverage {
        let (coverage_width, coverage_height) = dimensions(image);
        if coverage_width < width || coverage_height < height {
            return Err("字形覆盖率图未覆盖截图视口".into());
        }
    }
    let baseline = reference.pixels();
    Ok(baseline
        .iter()
        .zip(actual.pixels())
        .enumerate()
        .filter(|(index, (expected, measured))| {
            expected != measured
                && !background.is_some_and(|background| {
                    at_glyph_edge(baseline, background.pixels(), width, height, *index)
                })
                && !coverage.is_some_and(|coverage| {
                    at_coverage_edge(coverage, *index % width, *index / width)
                })
        })
        .count())
}

fn at_coverage_edge(coverage: &Pixmap, x: usize, y: usize) -> bool {
    let width = coverage.width() as usize;
    let height = coverage.height() as usize;
    let pixels = coverage.pixels();
    let alpha = pixels[y * width + x].alpha();
    if (1..255).contains(&alpha) {
        return true;
    }
    let left = x.saturating_sub(1);
    let right = (x + 1).min(width - 1);
    let top = y.saturating_sub(1);
    let bottom = (y + 1).min(height - 1);
    (top..=bottom).any(|row| {
        pixels[row * width + left..=row * width + right]
            .iter()
            .any(|neighbor| neighbor.alpha() != alpha)
    })
}

fn at_glyph_edge(
    normal: &[PremultipliedColorU8],
    background: &[PremultipliedColorU8],
    width: usize,
    height: usize,
    index: usize,
) -> bool {
    let (x, y) = (index % width, index / width);
    let current = glyph_delta(normal[index], background[index]);
    let left = x.saturating_sub(1);
    let right = (x + 1).min(width - 1);
    let top = y.saturating_sub(1);
    let bottom = (y + 1).min(height - 1);
    (top..=bottom).any(|row| {
        (left..=right).any(|column| {
            let adjacent = row * width + column;
            glyph_delta(normal[adjacent], background[adjacent]) != current
        })
    })
}

fn glyph_delta(normal: PremultipliedColorU8, background: PremultipliedColorU8) -> [i16; 4] {
    [
        i16::from(normal.red()) - i16::from(background.red()),
        i16::from(normal.green()) - i16::from(background.green()),
        i16::from(normal.blue()) - i16::from(background.blue()),
        i16::from(normal.alpha()) - i16::from(background.alpha()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyph_edges_do_not_mask_differences_at_a_background_edge() {
        let mut background = Pixmap::new(7, 3).unwrap();
        background.fill(tiny_skia::Color::WHITE);
        let black = PremultipliedColorU8::from_rgba(0, 0, 0, 255).unwrap();
        let gray = PremultipliedColorU8::from_rgba(128, 128, 128, 255).unwrap();
        background.pixels_mut()[12] = black;
        let mut reference = background.clone();
        reference.pixels_mut()[8] = black;
        let mut actual = reference.clone();
        actual.pixels_mut()[9] = gray;
        actual.pixels_mut()[13] = gray;

        assert_eq!(differences(&reference, &actual, None, None), Ok(2));
        assert_eq!(
            differences(&reference, &actual, Some(&background), None),
            Ok(1)
        );
    }

    #[test]
    fn a_glyph_just_outside_the_viewport_marks_its_clipped_edge() {
        let mut reference = Pixmap::new(5, 3).unwrap();
        reference.fill(tiny_skia::Color::WHITE);
        let mut actual = reference.clone();
        let gray = PremultipliedColorU8::from_rgba(128, 128, 128, 255).unwrap();
        actual.pixels_mut()[11] = gray;
        actual.pixels_mut()[14] = gray;
        let mut coverage = Pixmap::new(6, 4).unwrap();
        coverage.pixels_mut()[19] = PremultipliedColorU8::from_rgba(0, 0, 0, 128).unwrap();
        assert_eq!(
            differences(&reference, &actual, Some(&reference), Some(&coverage)),
            Ok(1)
        );
    }
}
