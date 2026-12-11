mod display;
mod flow;
mod font;
mod pixels;
mod style;
#[cfg(windows)]
mod windows_metrics;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::{env, fs, process::ExitCode};

use fl_tree::{DumpMeta, LayoutDump, Size, SCHEMA};
use icu_locale_core::{subtags::language, LanguageIdentifier};
use scraper::{Html, Selector};

use crate::flow::Context;
use crate::font::{Font, Palette};
use crate::style::{positive_number, Style, Stylesheet, WritingMode};

struct Options {
    input: PathBuf,
    output: PathBuf,
    viewport: Size,
    dpr: f64,
    font_size: f64,
    line_height: String,
    mode: WritingMode,
    theme: String,
    ui_scale: f64,
    scene_only: bool,
}

impl Options {
    fn parse(mut values: Vec<String>) -> Result<Self, String> {
        let scene_only = values.last().is_some_and(|arg| arg == "--scene-only");
        if scene_only {
            values.pop();
        }
        let mut args = values.into_iter();
        let usage = "用法：fl_kinsoku <语料.html> <输出前缀> [视口] [DPR] [字号] [行高] [书写方向] [主题] [UI 缩放] [--scene-only]";
        let input = args.next().ok_or(usage)?.into();
        let output = args.next().ok_or(usage)?.into();
        let viewport = args.next().unwrap_or_else(|| "360x640".into());
        let (width, height) = viewport.split_once('x').ok_or(usage)?;
        let viewport = Size {
            width: positive_number(width)?,
            height: positive_number(height)?,
        };
        let dpr = positive_number(&args.next().unwrap_or_else(|| "2".into()))?;
        let font_size = positive_number(&args.next().unwrap_or_else(|| "16".into()))?;
        let line_height = args.next().unwrap_or_else(|| "normal".into());
        let mode = match args.next().as_deref() {
            None | Some("horizontal-tb") => WritingMode::Horizontal,
            Some("vertical-rl") => WritingMode::VerticalRl,
            _ => return Err(usage.into()),
        };
        let theme = args.next().unwrap_or_else(|| "light".into());
        let ui_scale = positive_number(&args.next().unwrap_or_else(|| "1".into()))?;
        if args.next().is_some()
            || [viewport.width, viewport.height, dpr, font_size, ui_scale].contains(&0.0)
        {
            return Err(usage.into());
        }
        Ok(Self {
            input,
            output,
            viewport,
            dpr,
            font_size,
            line_height,
            mode,
            theme,
            ui_scale,
            scene_only,
        })
    }

    fn variant(&self) -> String {
        let id = format!(
            "w{}-h{}-dpr{}-f{}-lh{}",
            self.viewport.width, self.viewport.height, self.dpr, self.font_size, self.line_height
        );
        if self.mode == WritingMode::Horizontal && self.theme == "light" && self.ui_scale == 1.0 {
            id
        } else {
            format!(
                "{id}-{}-{}-scale{}",
                self.mode.name(),
                self.theme,
                self.ui_scale
            )
        }
    }
}

fn run(options: Options) -> Result<(), String> {
    let conformance = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance");
    let corpus = conformance
        .join("corpus")
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let input = options.input.canonicalize().map_err(|e| e.to_string())?;
    let case_id = input
        .strip_prefix(corpus)
        .map_err(|_| "输入必须位于 conformance/corpus 下")?
        .components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/");
    let html = fs::read_to_string(&input).map_err(|e| e.to_string())?;
    let mut document = Html::parse_document(&html);
    let stylesheet = Stylesheet::from_document(&document)?;
    insert_environment_style(&mut document)?;
    let root = document.root_element();
    let content_language = root.attr("lang").ok_or("文档需要声明 lang")?;
    let language: LanguageIdentifier = content_language.parse().map_err(|_| "无效的文档语言")?;
    if language.language != language!("zh") {
        return Err("该排版入口目前只支持简体中文锁定字体的语料".into());
    }

    let data = fs::read(conformance.join("fonts/files/NotoSansSC.ttf"))
        .map_err(|e| format!("读取锁定字体失败，请先运行 fetch_fonts.mjs：{e}"))?;
    let palettes: HashMap<String, Palette> =
        serde_json::from_str(include_str!("../../../conformance/themes.json"))
            .map_err(|e| e.to_string())?;
    let font_size = options.font_size * options.ui_scale;
    let palette = palettes
        .get(&options.theme)
        .ok_or("不支持的矩阵主题")?
        .on_paper(font_size * options.dpr)?;
    let font = Font::new(&data, font_size)?;
    let line_height = if options.line_height == "normal" {
        font.height
    } else {
        (positive_number(&options.line_height)? * font_size * 64.0).floor() / 64.0
    };
    let context = Context {
        styles: &stylesheet,
        font: &font,
        font_size,
        line_height,
        viewport_height: options.viewport.height,
        matrix_mode: options.mode,
        language,
        shaping_language: content_language.parse().map_err(|_| "无效的整形语言")?,
    };
    let layout = context.layout(
        root,
        String::new(),
        Style::default(),
        options.viewport.width,
    )?;
    let display_list = DisplayList::new(
        &font,
        &layout.glyphs,
        options.viewport,
        options.dpr,
        &palette,
    );
    let dump = LayoutDump {
        schema: SCHEMA.into(),
        meta: DumpMeta {
            engine: format!("fushi-layout/{}", env!("CARGO_PKG_VERSION")),
            case_id,
            variant: options.variant(),
            viewport: options.viewport,
            device_pixel_ratio: options.dpr,
        },
        root: layout.tree,
    };
    if let Some(parent) = options
        .output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(
        append_extension(&options.output, ".json"),
        dump.to_json() + "\n",
    )
    .map_err(|e| e.to_string())?;
    if !options.scene_only {
        let pixmap = font.paint(
            &layout.glyphs,
            options.viewport.width,
            options.viewport.height,
            options.dpr,
            &palette,
        )?;
        pixmap
            .save_png(append_extension(&options.output, ".png"))
            .map_err(|e| e.to_string())?;
    }
    fs::write(
        append_extension(&options.output, ".scene.json"),
        serde_json::to_vec(&display_list).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// 参考端在文档头部插入环境样式，环境值在此由 Options 直接传给布局。
fn insert_environment_style(document: &mut Html) -> Result<(), String> {
    let head_selector = Selector::parse("head").expect("固定选择器有效");
    let head_id = document
        .select(&head_selector)
        .next()
        .ok_or("缺少文档头部")?
        .id();
    let style_selector = Selector::parse("style").expect("固定选择器有效");
    let fragment = Html::parse_fragment("<style></style>");
    let style_node = fragment
        .select(&style_selector)
        .next()
        .expect("固定样式节点")
        .value()
        .clone();
    document
        .tree
        .get_mut(head_id)
        .ok_or("缺少文档头部")?
        .prepend(scraper::Node::Element(style_node));
    Ok(())
}

fn append_extension(prefix: &Path, extension: &str) -> PathBuf {
    let mut path = prefix.as_os_str().to_owned();
    path.push(extension);
    path.into()
}

fn dispatch(args: Vec<String>) -> Result<bool, String> {
    let values: Vec<&str> = args.iter().map(String::as_str).collect();
    match values.as_slice() {
        ["--matrix-json", path] => {
            let config = fs::read_to_string(path).map_err(|e| e.to_string())?;
            let matrix: toml::Value = toml::from_str(&config).map_err(|e| e.to_string())?;
            println!(
                "{}",
                serde_json::to_string(&matrix).map_err(|e| e.to_string())?
            );
            Ok(true)
        }
        ["--compare-pixels", reference, actual, rest @ ..] => {
            let load =
                |path| tiny_skia::Pixmap::load_png(path).map_err(|e| format!("PNG 无法读取：{e}"));
            let (background, coverage) = match rest {
                [] => (None, None),
                [background, coverage] => (Some(load(background)?), Some(load(coverage)?)),
                _ => return Err("用法：fl_kinsoku --compare-pixels <参考.png> <被测.png> [无字形填充.png 覆盖率.png]".into()),
            };
            let count = pixels::differences(
                &load(reference)?,
                &load(actual)?,
                background.as_ref(),
                coverage.as_ref(),
            )?;
            println!("{count}");
            Ok(count == 0)
        }
        _ => Options::parse(args).and_then(run).map(|()| true),
    }
}

fn main() -> ExitCode {
    match dispatch(env::args().skip(1).collect()) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(2)
        }
    }
}
use crate::display::DisplayList;
