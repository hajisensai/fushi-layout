//! Windows 原生 CPU 对照端。沿用布局给出的字形编号、原点和字体，不再分词或整形。
//! Skia 的 Windows 字形预混使用 Chromium 的 sRGB 和对比度配置。
//! https://chromium.googlesource.com/chromium/src/+/main/skia/BUILD.gn
use fl_engine::{
    display_list::PositionedGlyph,
    fonts::FontRegistry,
    fragments::Rect as Bounds,
    frame::{Command, Frame, Linear, Radii, SCHEMA},
    images::Image,
    style::inset_radii,
};
use skia_safe::{
    font::Edging,
    font_arguments::{variation_position::Coordinate, VariationPosition},
    images, surfaces, AlphaType, Canvas, Color, ColorType, Data, Font, FontArguments, FontHinting,
    FontMgr, FourByteTag, ImageInfo, Matrix, Paint, PixelGeometry, Point, RRect, Rect,
    SurfaceProps, Typeface,
};
use std::collections::BTreeMap;
use tiny_skia::Pixmap;

fn ink([r, g, b, a]: [u8; 4]) -> Paint {
    let mut p = Paint::default();
    p.set_color(Color::from_argb(a, r, g, b));
    p
}

fn shape(r: Bounds, radii: Radii, dpr: f64) -> RRect {
    let px = |n: f64| (n * dpr) as f32;
    let mut result = RRect::default();
    if r.width > 0. && r.height > 0. {
        let rect = Rect::new(px(r.x), px(r.y), px(r.x + r.width), px(r.y + r.height));
        let corners = radii.map(|[x, y]| Point::new(px(x), px(y)));
        result.set_rect_radii(rect, &corners);
    }
    result
}

fn draw_box(
    canvas: &Canvas,
    dpr: f64,
    rect: Bounds,
    radii: Radii,
    widths: Option<[f64; 4]>,
    color: [u8; 4],
) {
    if color[3] == 0 || rect.width <= 0. || rect.height <= 0. {
        return;
    }
    let outer = shape(rect, radii, dpr);
    let mut paint = ink(color);
    paint.set_anti_alias(true);
    if let Some([t, r, b, l]) = widths {
        let inner = Bounds {
            x: rect.x + l,
            y: rect.y + t,
            width: rect.width - l - r,
            height: rect.height - t - b,
        };
        if inner.width > 0. && inner.height > 0. {
            canvas.draw_drrect(
                outer,
                shape(inner, inset_radii(radii, [t, r, b, l]), dpr),
                &paint,
            );
            return;
        }
    }
    canvas.draw_rrect(outer, &paint);
}

fn draw_image(canvas: &Canvas, dpr: f64, rect: Bounds, src: &str) -> Result<(), String> {
    let x = (rect.x * dpr).round();
    let y = (rect.y * dpr).round();
    let w = ((rect.x + rect.width) * dpr - x).round() as u32;
    let h = ((rect.y + rect.height) * dpr - y).round() as u32;
    if w == 0 || h == 0 {
        return Ok(());
    }
    // 与默认路径共用带外部引用限制和解码预算的图像加载器。
    let pixels = Image::from_data_url(src)?.rasterize(w, h)?;
    let info = ImageInfo::new(
        (w as i32, h as i32),
        ColorType::RGBA8888,
        AlphaType::Premul,
        None,
    );
    let image =
        images::raster_from_data(&info, Data::new_copy(pixels.data()), info.min_row_bytes())
            .ok_or("Skia 无法创建图像")?;
    canvas.draw_image(image, (x as f32, y as f32), None);
    Ok(())
}

fn weighted(face: &Typeface, index: u32, weight: u16) -> Result<Typeface, String> {
    let wght = FourByteTag::from_chars('w', 'g', 'h', 't');
    let Some(axis) = face
        .variation_design_parameters()
        .unwrap_or_default()
        .into_iter()
        .find(|a| a.tag == wght)
    else {
        return Ok(face.clone());
    };
    let value = f32::from(weight).clamp(axis.min, axis.max);
    if value == axis.def {
        return Ok(face.clone());
    }
    let coordinates = [Coordinate { axis: wght, value }];
    let mut args = FontArguments::new();
    args.set_collection_index(index as usize);
    let args = args.set_variation_design_position(VariationPosition {
        coordinates: &coordinates,
    });
    face.clone_with_arguments(&args)
        .ok_or_else(|| format!("Skia 无法实例化字重 {weight}"))
}

/// 仅校准直立竖排。布局中通过字形轮廓估算的整数像素顶边，在 Windows 下应换成
/// DirectWrite 对 CSS 字号的实际墨迹边界。vmtx 边距已计入布局，这里不再添加。
fn align_vertical_ink(
    face: &Typeface,
    source: &fl_engine::fonts::LoadedFont,
    weight: u16,
    size: f64,
    ids: &[u16],
    positions: &mut [Point],
    dpr: f64,
) {
    let Some(design) = source.rustybuzz_face(weight) else {
        return;
    };
    let tables = design.tables();
    if tables.glyf.is_none() || tables.vmtx.is_none() || tables.vorg.is_some() {
        return;
    }
    let size = (size as f32 * 100.).floor() / 100.;
    let mut measurement = Font::new(face.clone(), size);
    measurement
        .set_subpixel(true)
        .set_hinting(FontHinting::Normal)
        .set_edging(Edging::SubpixelAntiAlias);
    let mut bounds = vec![Rect::default(); ids.len()];
    measurement.get_bounds(ids, &mut bounds, None);
    let scale = f64::from(size) / f64::from(design.units_per_em());
    for ((&id, point), ink) in ids.iter().zip(positions).zip(bounds) {
        if ink.is_empty() {
            continue;
        }
        if let Some(bbox) = design.glyph_bounding_box(rustybuzz::ttf_parser::GlyphId(id)) {
            let estimated = (f64::from(bbox.y_max) * scale).ceil();
            point.y += ((-f64::from(ink.top) - estimated) * dpr) as f32;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_glyphs(
    canvas: &Canvas,
    dpr: f64,
    face: &Typeface,
    size: f64,
    linear: Linear,
    glyphs: &[PositionedGlyph],
    color: [u8; 4],
    source: &fl_engine::fonts::LoadedFont,
    weight: u16,
) -> Result<(), String> {
    if glyphs.is_empty() || color[3] == 0 || size == 0. {
        return Ok(());
    }
    let mut font = Font::new(face.clone(), (size * dpr) as f32);
    font.set_subpixel(true)
        .set_hinting(FontHinting::Normal)
        .set_edging(Edging::SubpixelAntiAlias);
    let count = face.count_glyphs();
    let mut ids = Vec::with_capacity(glyphs.len());
    let mut positions = Vec::with_capacity(glyphs.len());
    for glyph in glyphs {
        if usize::from(glyph.glyph_id) >= count {
            return Err("字形编号越界".into());
        }
        ids.push(glyph.glyph_id);
        positions.push(Point::new((glyph.x * dpr) as f32, (glyph.y * dpr) as f32));
    }
    let [a, b, c, d] = linear.map(|k| k as f32);
    // 竖排直立 run 经 TTB 整形，水平前进量为零。侧转的拉丁文字仍是横排整形。
    if b == 0.
        && d == 1.
        && glyphs.iter().all(|g| g.x_advance == 0.)
        && glyphs.iter().any(|g| g.y_advance < 0.)
    {
        align_vertical_ink(face, source, weight, size, &ids, &mut positions, dpr);
    }
    let save = canvas.save();
    if b == 0. && d == 1. && a > 0. {
        font.set_scale_x(a).set_skew_x(c);
    } else {
        // 字形原点已经包含偏移和变换。逆映射后再施加画布变换，只让字形本身缩放、旋转。
        let transform = Matrix::new_all(a, c, 0., b, d, 0., 0., 0., 1.);
        let Some(inverse) = transform.invert() else {
            canvas.restore_to_count(save);
            return Ok(());
        };
        inverse.map_points_inplace(&mut positions);
        canvas.concat(&transform);
    }
    canvas.draw_glyphs_at(&ids, positions.as_slice(), (0., 0.), &font, &ink(color));
    canvas.restore_to_count(save);
    Ok(())
}

pub(crate) fn draw(frame: &Frame, fonts: &FontRegistry) -> Result<Pixmap, String> {
    if frame.schema != SCHEMA {
        return Err("未知绘制协议".into());
    }
    let dpr = frame.dpr;
    let [w, h] = frame.viewport.map(|v| (v * dpr).round() as u32);
    let pixels = u64::from(w) * u64::from(h);
    if w == 0 || h == 0 || pixels > 64 * 1024 * 1024 {
        return Err(format!("不可分配的画布尺寸 {w}×{h}"));
    }
    let dims = (w as i32, h as i32);
    let info = ImageInfo::new_n32(dims, AlphaType::Opaque, None);
    let props =
        SurfaceProps::new_with_text_properties(Default::default(), PixelGeometry::RGBH, 1., 0.);
    let mut surface = surfaces::raster(&info, None, Some(&props)).ok_or("Skia 无法创建画布")?;
    let canvas = surface.canvas();
    canvas.clear(Color::WHITE);
    let manager = FontMgr::new();
    let faces = frame
        .fonts
        .iter()
        .map(|key| {
            let file = fonts
                .get(&key.family)
                .filter(|f| key.verify(f))
                .ok_or_else(|| format!("字体摘要或索引不符 {}", key.family))?;
            let data = Data::new_copy(file.data.as_slice());
            manager
                .new_from_data(data, key.face_index)
                .ok_or_else(|| format!("Skia 无法读取字体 {}", key.family))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let mut instances = BTreeMap::new();
    let mut saves = Vec::new();
    let mut consumed = None;
    for (index, command) in frame.commands.iter().enumerate() {
        if consumed == Some(index) {
            continue;
        }
        match command {
            Command::Push { opacity, clip } => {
                if pixels * (saves.len() as u64 + 2) > 128 * 1024 * 1024 {
                    return Err("图层内存预算不足".into());
                }
                saves.push(canvas.save());
                if let Some(c) = clip {
                    canvas.clip_rrect(shape(c.rect, c.radii, dpr), None, true);
                }
                if *opacity < 1. {
                    canvas.save_layer_alpha_f(None, opacity.clamp(0., 1.) as f32);
                }
            }
            Command::Pop => {
                canvas.restore_to_count(saves.pop().ok_or("图层栈下溢")?);
            }
            Command::Box {
                rect,
                radii,
                widths,
                color,
            } => {
                // 同一外框不透明填充后紧接另一不透明填充或边框，不能在两次
                // source-over 之间透出被完全覆盖的颜色。边框环和内沿各自保持独立的几何。
                if widths.is_none() && *radii == [[0.; 2]; 4] {
                    if let Some((offset, stroke, ink)) =
                        crate::painter::next_cover(&frame.commands[index + 1..], rect)
                    {
                        let Some([t, r, b, l]) = stroke else {
                            continue;
                        };
                        if color[3] == 255 {
                            consumed = Some(index + 1 + offset);
                            let inside = Bounds {
                                x: rect.x + l,
                                y: rect.y + t,
                                width: rect.width - l - r,
                                height: rect.height - t - b,
                            };
                            draw_box(canvas, dpr, *rect, *radii, stroke, ink);
                            draw_box(canvas, dpr, inside, *radii, None, *color);
                            continue;
                        }
                    }
                }
                draw_box(canvas, dpr, *rect, *radii, *widths, *color)
            }
            Command::Image { resource, rect } => draw_image(
                canvas,
                dpr,
                *rect,
                frame.images.get(*resource).ok_or("图片索引越界")?,
            )?,
            Command::GlyphRun {
                font,
                font_size,
                font_weight,
                color,
                glyphs,
                linear,
            } => {
                use std::collections::btree_map::Entry;
                let face = match instances.entry((*font, *font_weight)) {
                    Entry::Occupied(e) => e.into_mut(),
                    Entry::Vacant(e) => {
                        let base = faces.get(*font).ok_or("字体索引越界")?;
                        e.insert(weighted(base, frame.fonts[*font].face_index, *font_weight)?)
                    }
                };
                let source = fonts.get(&frame.fonts[*font].family).ok_or("字体缺失")?;
                draw_glyphs(
                    canvas,
                    dpr,
                    face,
                    *font_size,
                    *linear,
                    glyphs,
                    *color,
                    source,
                    *font_weight,
                )?;
            }
        }
    }
    if !saves.is_empty() {
        return Err("图层栈不平衡".into());
    }
    let mut output = Pixmap::new(w, h).ok_or("无法分配绘制帧")?;
    let rgba = ImageInfo::new(dims, ColorType::RGBA8888, AlphaType::Premul, None);
    if !canvas.read_pixels(&rgba, output.data_mut(), rgba.min_row_bytes(), (0, 0)) {
        return Err("无法读回 Skia 像素".into());
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fl_engine::frame::Clip;
    use fl_engine::{dom::DomTree, pipeline, style::MatrixInjection, RenderOptions};
    use std::path::Path;

    fn sample(commands: Vec<Command>) -> Frame {
        Frame {
            schema: SCHEMA.into(),
            viewport: [20., 20.],
            dpr: 1.5,
            fonts: vec![],
            images: vec![],
            commands,
        }
    }

    fn fill(rect: Bounds, color: [u8; 4], widths: Option<[f64; 4]>) -> Command {
        Command::Box {
            rect,
            radii: [[0.; 2]; 4],
            widths,
            color,
        }
    }

    #[test]
    fn fractional_edges_have_one_coverage() {
        let rect = Bounds {
            x: 2.,
            y: 1.,
            width: 8.,
            height: 10.,
        };
        let inside = Bounds {
            y: 3.,
            height: 8.,
            ..rect
        };
        let front = fill(inside, [0, 128, 0, 255], None);
        let single = sample(vec![front.clone()]);
        let overlap = sample(vec![fill(inside, [255, 0, 0, 255], None), front]);
        let bordered = sample(vec![
            fill(rect, [0, 128, 0, 255], None),
            fill(rect, [255; 4], Some([2., 0., 0., 0.])),
        ]);
        let registry = FontRegistry::new();
        let expected = draw(&single, &registry).unwrap();
        assert_eq!(expected.data(), draw(&overlap, &registry).unwrap().data());
        assert_eq!(expected.data(), draw(&bordered, &registry).unwrap().data());
    }

    #[test]
    fn layer_clip_and_image_apply_to_the_group() {
        let rect = Bounds {
            x: 0.,
            y: 0.,
            width: 20.,
            height: 20.,
        };
        let clip = Clip {
            rect: Bounds {
                x: 3.,
                y: 3.,
                width: 14.,
                height: 14.,
            },
            radii: [[6.; 2]; 4],
        };
        let mut frame = sample(vec![
            Command::Push {
                opacity: 0.5,
                clip: Some(clip),
            },
            fill(rect, [0, 0, 255, 255], None),
            Command::Image { resource: 0, rect },
            Command::Pop,
        ]);
        let registry = FontRegistry::new();
        assert!(draw(&frame, &registry).is_err());
        frame.images.push("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 20 20'%3E%3Crect width='20' height='20' fill='red'/%3E%3C/svg%3E".into());
        let output = draw(&frame, &registry).unwrap();
        let pixel = |x, y| output.pixel(x, y).unwrap();
        assert_eq!(pixel(5, 5).green(), 255);
        assert_eq!(pixel(15, 15).red(), 255);
        assert!((126..=128).contains(&pixel(15, 15).blue()));
        assert_eq!(pixel(15, 15).green(), pixel(15, 15).blue());
        frame.commands.pop();
        assert!(draw(&frame, &registry).is_err());
        assert!(draw(&sample(vec![Command::Pop]), &registry).is_err());
    }

    fn document(html: &str) -> (FontRegistry, Frame) {
        let options = RenderOptions {
            case_id: "probe.html".into(),
            viewport_width: 160.,
            viewport_height: 100.,
            device_pixel_ratio: 2.,
            font_size_px: 20.,
            line_height: "normal".into(),
            matrix_injection: MatrixInjection::Layer,
            hyphen_data_dir: None,
        };
        let (_, fonts, frame) = pipeline::render_frame(
            DomTree::parse(html),
            Path::new(env!("CARGO_MANIFEST_DIR")),
            &options,
            &pipeline::Axes::default(),
        )
        .unwrap();
        (fonts, frame)
    }

    #[test]
    fn glyph_origins_and_transforms_are_independent() {
        let (fonts,mut frame)=document("<!doctype html><style>@font-face{font-family:Probe;src:url(tests/corpus/assets/ahem.woff)}body{font-family:Probe}</style>X");
        let upright = draw(&frame, &fonts).unwrap();
        let mut rotated = frame.clone();
        for cmd in &mut rotated.commands {
            if let Command::GlyphRun { linear, .. } = cmd {
                *linear = [0., 1., -1., 0.];
            }
        }
        let sideways = draw(&rotated, &fonts).unwrap();
        assert_ne!(upright.data(), sideways.data());
        let ink_count = |img: &Pixmap| img.pixels().iter().filter(|p| p.red() < 32).count();
        assert!(ink_count(&upright) > 0);
        assert_eq!(ink_count(&upright), ink_count(&sideways));
        frame.fonts[0].sha256.clear();
        assert!(draw(&frame, &fonts).is_err());
    }

    #[test]
    #[ignore = "需要锁定的 Noto Sans JP 字体"]
    fn upright_ink_uses_css_size_bounds_before_device_scaling() {
        // 两种轮廓在 16px 下分别覆盖和未覆盖轮廓上界所在的最后一行像素。
        // 直接使用默认 glyf 边界或把变体轮廓一律向外取整，都会错开其中之一。
        for (text, first_ink_row) in [("田", 5), ("。", 2)] {
            let (fonts, frame) = document(&format!(
                r#"<!doctype html><html lang="ja"><style>
                @font-face{{font-family:Probe;src:url(../../conformance/fonts/files/NotoSansJP.ttf);font-weight:100 900}}
                body{{writing-mode:vertical-rl;margin:0;font-family:Probe;font-size:16px;line-height:2}}
                </style><body>{text}</body>"#
            ));
            let image = draw(&frame, &fonts).unwrap();
            let row = image
                .pixels()
                .chunks_exact(image.width() as usize)
                .position(|pixels| pixels.iter().any(|pixel| pixel.red() < 255));
            assert_eq!(row, Some(first_ink_row), "{text}");
        }
    }

    #[test]
    #[ignore = "需要锁定的 Noto Serif 可变字体"]
    fn variable_weight_changes_ink_with_same_glyphs() {
        let (fonts,mut frame)=document("<!doctype html><style>@font-face{font-family:Probe;src:url(../../conformance/fonts/files/NotoSerif.ttf)}body{font-family:Probe}</style>Wmm");
        let normal = draw(&frame, &fonts).unwrap();
        for cmd in &mut frame.commands {
            if let Command::GlyphRun { font_weight, .. } = cmd {
                *font_weight = 800;
            }
        }
        let bold = draw(&frame, &fonts).unwrap();
        let ink_sum = |img: &Pixmap| {
            img.pixels()
                .iter()
                .map(|p| 255 - u64::from(p.green()))
                .sum::<u64>()
        };
        assert!(ink_sum(&bold) > ink_sum(&normal));
    }
}
