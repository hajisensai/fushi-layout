//! 层叠上下文与绘制阶段（CSS 2.2 附录 E）。只检查绘制命令的先后与裁剪嵌套，不依赖本机字体。
use fl_engine::{
    dom::DomTree,
    frame::{Command, Frame},
    pipeline::{render_frame, Axes},
    style::MatrixInjection,
    RenderOptions,
};
use std::path::Path;

const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const LIME: [u8; 4] = [0, 255, 0, 255];
const BLACK: [u8; 4] = [0, 0, 0, 255];

fn frame_for(contents: &str) -> Frame {
    let opts = RenderOptions {
        case_id: "stacking.html".into(),
        viewport_width: 200.,
        viewport_height: 200.,
        device_pixel_ratio: 1.,
        font_size_px: 16.,
        line_height: "normal".to_owned(),
        matrix_injection: MatrixInjection::Layer,
        hyphen_data_dir: None,
        resource_root: Some(std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../.."
        ))),
    };
    let html = format!("<!doctype html><body style='margin:0'>{contents}</body>");
    let (_, _, frame) = render_frame(
        DomTree::parse(&html),
        Path::new(env!("CARGO_MANIFEST_DIR")),
        &opts,
        &Axes::default(),
    )
    .unwrap();
    frame
}

/// 按绘制顺序列出纯色填充，以及绘制时所处的裁剪图层深度。
fn fills(frame: &Frame) -> Vec<([u8; 4], usize)> {
    let mut depth = 0usize;
    let mut clips = Vec::new();
    let mut out = Vec::new();
    for cmd in &frame.commands {
        match cmd {
            Command::Push { clip, .. } => {
                clips.push(clip.is_some());
                depth += usize::from(clip.is_some());
            }
            Command::Pop => {
                depth -= usize::from(clips.pop() == Some(true));
            }
            Command::Box {
                widths: None,
                color,
                ..
            } if [RED, BLUE, LIME, BLACK].contains(color) => out.push((*color, depth)),
            _ => {}
        }
    }
    out
}

fn order(frame: &Frame) -> Vec<[u8; 4]> {
    fills(frame).into_iter().map(|(c, _)| c).collect()
}

const BOX: &str = "width:20px;height:20px";

#[test]
fn negative_z_index_paints_after_context_background_and_before_flow() {
    let frame = frame_for(&format!(
        "<div style='isolation:isolate;background:#f00;{BOX}'>\
         <div style='position:absolute;z-index:-1;background:#00f;{BOX}'></div>\
         <div style='background:#0f0;{BOX}'></div></div>"
    ));
    assert_eq!(order(&frame), [RED, BLUE, LIME]);
}

#[test]
fn positive_levels_sort_by_z_index_then_tree_order() {
    let frame = frame_for(&format!(
        "<div style='position:relative;z-index:2;background:#f00;{BOX}'></div>\
         <div style='position:relative;background:#000;{BOX}'></div>\
         <div style='position:relative;z-index:1;background:#00f;{BOX}'></div>\
         <div style='background:#0f0;{BOX}'></div>"
    ));
    // 流内块背景 → 0 层（auto 定位盒）→ z=1 → z=2。
    assert_eq!(order(&frame), [LIME, BLACK, BLUE, RED]);
}

/// 每种触发条件都把子项的 z-index 限制在自身的 0 层之内。
#[test]
fn each_trigger_confines_descendant_z_index() {
    let triggers = [
        "opacity:0.99",
        "isolation:isolate",
        "mix-blend-mode:multiply",
        "filter:blur(0px)",
        "backdrop-filter:blur(1px)",
        "clip-path:inset(0)",
        "mask-image:linear-gradient(#000,#000)",
        "will-change:opacity",
        "will-change:transform",
        "contain:paint",
        "contain:layout",
        "contain:strict",
        "content-visibility:auto",
        "container-type:inline-size",
        "perspective:100px",
        "transform-style:preserve-3d",
        "translate:1px",
        "position:fixed",
        "position:sticky",
        "position:relative;z-index:0",
        "position:absolute;z-index:0",
        "position:relative;will-change:z-index",
    ];
    for trigger in triggers {
        let frame = frame_for(&format!(
            "<div style='{trigger}'><div style='position:relative;z-index:5;background:#f00;{BOX}'></div></div>\
             <div style='position:relative;z-index:1;background:#00f;{BOX}'></div>"
        ));
        // 触发元素自身 z-index 为 auto / 0，作为 0 层（附录 E 第 8 步）整体绘制，z=5 的子项
        // 被限制在它之内；兄弟 z=1 属于正层级（第 9 步），画在整个上下文之后。
        assert_eq!(order(&frame), [RED, BLUE], "{trigger} 应当建立层叠上下文");
    }
}

#[test]
fn non_triggers_let_descendant_z_index_escape() {
    let neutral = [
        "",
        "position:relative",
        "will-change:left",
        "will-change:z-index",
        "contain:size",
        "isolation:auto",
        "mix-blend-mode:normal",
        "filter:none",
        "overflow:hidden",
        "float:left;width:40px",
        "display:inline-block",
        // 非原子行内盒不可变换，transform 不建立上下文。
        "display:inline;transform:scale(2)",
    ];
    for style in neutral {
        let frame = frame_for(&format!(
            "<div style='{style}'><div style='position:relative;z-index:5;background:#f00;{BOX}'></div></div>\
             <div style='position:relative;z-index:1;background:#00f;{BOX}'></div>"
        ));
        assert_eq!(
            order(&frame),
            [BLUE, RED],
            "{style:?} 下 z=5 仍应在 z=1 之上"
        );
        let first = frame_for(&format!(
            "<div style='position:relative;z-index:1;background:#00f;{BOX}'></div>\
             <div style='{style}'><div style='position:relative;z-index:5;background:#f00;{BOX}'></div></div>"
        ));
        assert_eq!(
            order(&first),
            [BLUE, RED],
            "{style:?} 下 z=5 仍应在 z=1 之上"
        );
    }
}

#[test]
fn flex_and_grid_items_honor_z_index_without_position() {
    for display in ["flex", "grid"] {
        let frame = frame_for(&format!(
            "<div style='display:{display}'>\
             <div style='z-index:2;background:#f00;{BOX}'></div>\
             <div style='z-index:1;background:#00f;{BOX}'></div></div>"
        ));
        assert_eq!(order(&frame), [BLUE, RED], "{display}");
    }
}

#[test]
fn block_backgrounds_then_floats_then_inline_content() {
    // 附录 E：全部流内块背景（树序，跨层级）先于浮动，浮动先于行内块。
    let frame = frame_for(&format!(
        "<div><div style='float:left;background:#f00;{BOX}'></div>\
         <div style='background:#00f;height:5px'><div style='background:#000;height:3px'></div></div>\
         <span style='display:inline-block;background:#0f0;{BOX}'></span></div>\
         <div style='background:#000;height:5px'></div>"
    ));
    assert_eq!(order(&frame), [BLUE, BLACK, BLACK, RED, LIME]);
}

#[test]
fn nested_block_backgrounds_keep_tree_order_across_depth() {
    let frame = frame_for(
        "<div><div style='background:#f00;height:5px'></div></div>\
         <div style='background:#00f;height:5px'></div>",
    );
    assert_eq!(order(&frame), [RED, BLUE]);
}

#[test]
fn float_contents_paint_atomically_but_positioned_descendants_escape() {
    let frame = frame_for(&format!(
        "<div style='float:left;background:#f00;{BOX}'>\
         <div style='position:relative;background:#00f;{BOX}'></div>\
         <div style='background:#0f0;height:4px'></div></div>\
         <div style='background:#000;height:5px'></div>"
    ));
    // 浮动内部按自身阶段原子绘制，其中的定位盒进入外层 0 层。
    assert_eq!(order(&frame), [BLACK, RED, LIME, BLUE]);
}

#[test]
fn overflow_clip_does_not_capture_descendant_layers() {
    // 溢出裁剪不是层叠上下文：z=2 的后代与外层 z=1 的兄弟比较层级，
    // 但仍在它的包含块链上，需要重放祖先的裁剪。
    let frame = frame_for(&format!(
        "<div style='overflow:hidden;height:10px'>\
         <div style='position:relative;z-index:2;background:#f00;height:20px'></div></div>\
         <div style='position:relative;z-index:1;background:#00f;margin-top:-5px;{BOX}'></div>"
    ));
    assert_eq!(fills(&frame), [(BLUE, 0), (RED, 1)]);
}

#[test]
fn absolute_descendant_outside_clip_containing_block_is_not_clipped() {
    let frame = frame_for(&format!(
        "<div style='overflow:hidden;height:10px'>\
         <div style='position:absolute;top:0;background:#f00;{BOX}'></div>\
         <div style='position:relative'><div style='position:absolute;background:#00f;{BOX}'></div></div></div>"
    ));
    // 前者的包含块是初始包含块，不受裁剪；后者的包含块在裁剪盒之内。
    assert_eq!(fills(&frame), [(RED, 0), (BLUE, 1)]);
}

#[test]
fn clip_inside_stacking_context_applies_to_its_layers() {
    let frame = frame_for(&format!(
        "<div style='position:relative;z-index:0;overflow:hidden;height:10px'>\
         <div style='position:relative;z-index:-1;background:#f00;{BOX}'></div>\
         <div style='background:#0f0;{BOX}'></div>\
         <div style='position:relative;z-index:1;background:#00f;{BOX}'></div></div>"
    ));
    assert_eq!(fills(&frame), [(RED, 1), (LIME, 1), (BLUE, 1)]);
}

#[test]
fn fixed_descendant_escapes_clip_unless_transformed_ancestor_contains_it() {
    let frame = frame_for(&format!(
        "<div style='overflow:hidden;height:10px;position:relative'>\
         <div style='position:fixed;background:#f00;{BOX}'></div></div>\
         <div style='overflow:hidden;height:10px;transform:translateX(1px)'>\
         <div style='position:fixed;background:#00f;{BOX}'></div></div>"
    ));
    assert_eq!(fills(&frame), [(RED, 0), (BLUE, 1)]);
}

/// 统计帧内每条图片命令（渐变、盒阴影等延迟栅格产物）绘制时所处的裁剪图层深度。
fn image_clip_depths(frame: &Frame) -> Vec<usize> {
    let mut depth = 0usize;
    let mut clips = Vec::new();
    let mut out = Vec::new();
    for cmd in &frame.commands {
        match cmd {
            Command::Push { clip, .. } => {
                clips.push(clip.is_some());
                depth += usize::from(clip.is_some());
            }
            Command::Pop => {
                depth -= usize::from(clips.pop() == Some(true));
            }
            Command::Image { .. } | Command::ImageRect { .. } | Command::ImagePattern { .. } => {
                out.push(depth);
            }
            _ => {}
        }
    }
    out
}

/// #488 回归：子盒仅含渐变或盒阴影（走延迟栅格，录制阶段不新增 Command）且溢出时，
/// 祖先的 `overflow:hidden`（含定位包含块链、流内块、浮动与多层嵌套裁剪）必须保留裁剪命令。
#[test]
fn overflow_hidden_clips_deferred_raster_only_children() {
    // 1. #488 最小复现（绝对定位子盒仅渐变背景且 inset:-9px 溢出），同时检查命令与光栅像素。
    let html = "<!doctype html><body style='margin:0'>\
        <div style='position:absolute;width:31px;height:29px;border:1px solid #000;overflow:hidden'>\
        <div style='position:absolute;inset:-9px;background:linear-gradient(#00f,#00f)'></div>\
        </div></body>";
    let opts = RenderOptions {
        case_id: "issue-488.html".into(),
        viewport_width: 60.,
        viewport_height: 60.,
        device_pixel_ratio: 1.,
        font_size_px: 16.,
        line_height: "normal".to_owned(),
        matrix_injection: MatrixInjection::Layer,
        hyphen_data_dir: None,
        resource_root: Some(std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../.."
        ))),
    };
    let (_, fonts, frame) = render_frame(
        DomTree::parse(html),
        Path::new(env!("CARGO_MANIFEST_DIR")),
        &opts,
        &Axes::default(),
    )
    .unwrap();
    assert_eq!(
        image_clip_depths(&frame),
        [1],
        "绝对定位渐变子盒必须位于父盒 overflow:hidden 裁剪内"
    );
    let pixmap = fl_engine::rasterize(&frame, &fonts).unwrap();
    let px = |x: u32, y: u32| {
        let p = pixmap.pixel(x, y).unwrap();
        [p.red(), p.green(), p.blue(), p.alpha()]
    };
    const WHITE: [u8; 4] = [255, 255, 255, 255];
    // 父盒边框盒 (0..33, 0..31)，内边距盒 (1..32, 1..30)。
    assert_eq!(px(15, 15), BLUE, "内边距盒内应绘出蓝色渐变");
    assert_eq!(px(0, 15), BLACK, "左边框不得被溢出渐变盖住");
    assert_eq!(px(32, 15), BLACK, "右边框不得被溢出渐变盖住");
    assert_eq!(px(15, 0), BLACK, "上边框不得被溢出渐变盖住");
    assert_eq!(px(15, 30), BLACK, "下边框不得被溢出渐变盖住");
    assert_eq!(px(35, 15), WHITE, "父盒右侧外部不得出现蓝色溢出");
    assert_eq!(px(15, 35), WHITE, "父盒下侧外部不得出现蓝色溢出");

    // 1b. 圆角 overflow:hidden 同样裁剪纯渐变绝对定位子盒，角外像素保持画布白底。
    let rounded_html = "<!doctype html><body style='margin:0'>\
        <div style='position:absolute;width:30px;height:30px;border-radius:10px;overflow:hidden'>\
        <div style='position:absolute;inset:-9px;background:linear-gradient(#00f,#00f)'></div>\
        </div></body>";
    let (_, rounded_fonts, rounded_frame) = render_frame(
        DomTree::parse(rounded_html),
        Path::new(env!("CARGO_MANIFEST_DIR")),
        &opts,
        &Axes::default(),
    )
    .unwrap();
    assert_eq!(image_clip_depths(&rounded_frame), [1]);
    let rounded_pixmap = fl_engine::rasterize(&rounded_frame, &rounded_fonts).unwrap();
    let rpx = |x: u32, y: u32| {
        let p = rounded_pixmap.pixel(x, y).unwrap();
        [p.red(), p.green(), p.blue(), p.alpha()]
    };
    assert_eq!(rpx(15, 15), BLUE, "圆角裁剪盒中心应绘出蓝色渐变");
    assert_eq!(rpx(0, 0), WHITE, "圆角裁剪盒左上角外不得绘出蓝色");
    assert_eq!(rpx(35, 15), WHITE, "圆角裁剪盒右侧外不得绘出蓝色");

    // 2. 流内块子盒仅含渐变背景。
    let inflow = frame_for(
        "<div style='width:30px;height:30px;overflow:hidden'>\
         <div style='width:50px;height:50px;background:linear-gradient(#00f,#00f)'></div></div>",
    );
    assert_eq!(image_clip_depths(&inflow), [1], "流内渐变块应被父盒裁剪");

    // 3. 浮动子盒仅含渐变背景。
    let floated = frame_for(
        "<div style='width:30px;height:30px;overflow:hidden'>\
         <div style='float:left;width:50px;height:50px;background:linear-gradient(#00f,#00f)'></div></div>",
    );
    assert_eq!(image_clip_depths(&floated), [1], "浮动渐变盒应被父盒裁剪");

    // 4. 绝对定位子盒仅含 box-shadow（同样走延迟栅格，可能拆成多条边带图元）。
    let shadow_only = frame_for(
        "<div style='position:relative;width:30px;height:30px;overflow:hidden'>\
         <div style='position:absolute;inset:5px;box-shadow:0 0 0 12px #00f'></div></div>",
    );
    let shadow_depths = image_clip_depths(&shadow_only);
    assert!(
        !shadow_depths.is_empty() && shadow_depths.iter().all(|&d| d == 1),
        "仅含盒阴影的定位子盒的所有图元都应被父盒裁剪：{shadow_depths:?}"
    );

    // 5. 多层嵌套 overflow:hidden 均位于包含块链上时，每层裁剪都应保留。
    let nested = frame_for(
        "<div style='position:relative;width:40px;height:40px;overflow:hidden'>\
         <div style='position:relative;width:30px;height:30px;overflow:hidden'>\
         <div style='position:absolute;inset:-9px;background:linear-gradient(#00f,#00f)'></div>\
         </div></div>",
    );
    assert_eq!(
        image_clip_depths(&nested),
        [2],
        "多层嵌套 overflow:hidden 都不得被当作空层删掉"
    );

    // 6. 真正空的 overflow:hidden 盒仍然不输出冗余裁剪命令。
    let empty = frame_for("<div style='width:30px;height:30px;overflow:hidden'></div>");
    assert!(
        !empty
            .commands
            .iter()
            .any(|c| matches!(c, Command::Push { clip: Some(_), .. })),
        "真正空的 overflow:hidden 盒不应输出冗余裁剪"
    );
}
