//! 脱流子盒、偏移、包含块与写入模式的组合；仅检查几何，不依赖本机字体。
use fl_engine::paged::PageOptions;
use fl_engine::{render_html, render_html_paged, style::MatrixInjection, RenderOptions};
use fl_tree::{BoxNode, Rect};
use std::path::Path;

fn body_in(viewport: [f64; 2], content: &str) -> BoxNode {
    let options = RenderOptions {
        case_id: "position".into(),
        viewport_width: viewport[0],
        viewport_height: viewport[1],
        device_pixel_ratio: 1.,
        font_size_px: 16.,
        line_height: "normal".into(),
        matrix_injection: MatrixInjection::Layer,
        hyphen_data_dir: None,
        resource_root: Some(std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../.."
        ))),
    };
    let html = format!("<!doctype html><body style='margin:0'>{content}</body>");
    render_html(&html, Path::new("."), &options)
        .unwrap()
        .layout_dump
        .root
        .children
        .into_iter()
        .find(|n| n.tag == "body")
        .unwrap()
}

fn body(content: &str) -> BoxNode {
    body_in([400., 300.], content)
}
fn check(box_node: &BoxNode, [x, y, width, height]: [f64; 4]) {
    assert_eq!(
        box_node.rect,
        Rect {
            x,
            y,
            width,
            height
        },
        "{}",
        box_node.path
    );
}

#[test]
fn absolute_uses_padding_box_and_does_not_grow_flow() {
    let b=body("<div style='position:relative;border:3px solid;padding:10px;width:180px'><div style='height:80px'><span style='position:absolute;inset:10% calc(5% + 5px) 20% 25%;margin:2px'></span></div></div><div style='height:5px'></div>");
    let parent = &b.children[0];
    check(parent, [0., 0., 206., 106.]);
    check(&parent.children[0].children[0], [55., 15., 131., 66.]);
    check(&b.children[1], [0., 106., 400., 5.]);
}

#[test]
fn positioned_ancestors_and_fixed_have_distinct_containing_blocks() {
    let b=body("<div style='position:relative;left:8px;top:5px;width:180px;height:80px'><div style='position:absolute;right:10px;bottom:10px;width:100px;height:40px'><div style='position:absolute;right:10%;bottom:25%;width:5px;height:5px'></div><div style='position:fixed;right:1px;bottom:2px;width:8px;height:14px'></div></div></div><div style='height:7px'></div>");
    let absolute = &b.children[0].children[0];
    check(absolute, [78., 35., 100., 40.]);
    check(&absolute.children[0], [163., 60., 5., 5.]);
    check(&absolute.children[1], [391., 284., 8., 14.]);
    check(&b.children[1], [0., 80., 400., 7.]);
}

#[test]
fn logical_offsets_are_not_inherited_and_invalid_shorthand_is_atomic() {
    let b=body("<div style='position:relative;width:200px;height:100px'><div style='position:absolute;direction:rtl;inset-inline:12px auto;inset-block:7px auto;inset:10px bad;width:40px;height:20px'><div style='height:3px'></div></div><div style='position:absolute;writing-mode:vertical-rl;direction:rtl;inset-inline-start:10px;inset-block-start:15px;width:24px;height:12px'></div></div>");
    let children = &b.children[0].children;
    check(&children[0], [148., 7., 40., 20.]);
    check(&children[0].children[0], [148., 7., 40., 3.]);
    check(&children[1], [161., 78., 24., 12.]);
}

#[test]
fn absolute_shrink_constraints_and_centering_apply_before_transform() {
    let b=body("<div style='transform:translate(20px,10px);width:200px;height:100px'><div style='position:fixed;inset:0;max-width:60px;max-height:30px;margin:auto'></div><div style='display:none'><div style='position:absolute;inset:0'></div></div></div>");
    let children = &b.children[0].children;
    check(&children[0], [90., 45., 60., 30.]);
    check(&children[1].children[0], [0., 0., 0., 0.]);
}

/// 正交子盒从父级的行内起始边对齐，绝对定位后代的静态位置则由直接父级决定。
#[test]
fn static_origin_follows_the_immediate_parent_across_writing_modes() {
    let b=body("<div style='position:relative;direction:rtl;width:45px;height:40px;border:1px solid;border-width:1px 2px 3px 4px'><div style='writing-mode:vertical-lr;inline-size:35px;block-size:30px'><div style='position:absolute;inline-size:20px;block-size:15px'></div></div></div>");
    let parent = &b.children[0].children[0];
    check(parent, [19., 1., 30., 35.]);
    check(&parent.children[0], [19., 16., 15., 20.]);
}

/// 非 normal 行高下，竖排行内块的背景属于独立盒，不能收缩为内部文字的字体矩形。
#[test]
fn vertical_atomics_contribute_physical_height_and_full_column_width() {
    let b=body("<div style='writing-mode:vertical-rl;height:80px;line-height:30px'><span style='display:inline-block;height:20px;width:30px'></span><span style='display:inline-block;height:40px;width:10px'></span></div>");
    let col = &b.children[0];
    check(col, [0., 0., 30., 80.]);
    check(&col.children[0], [0., 0., 30., 20.]);
    check(&col.children[1], [10., 20., 10., 40.]);
}

#[test]
fn assigned_boxes_keep_their_percentage_basis_for_all_four_sides() {
    for (container, child, x) in [
        ("width:200px;display:flex", "", 0.),
        ("width:200px;display:flex;flex-direction:column", "", 0.),
        (
            "width:300px;display:grid;grid-template-columns:100px 200px",
            "grid-column:2",
            100.,
        ),
        (
            "width:180px;padding:0 10px;position:relative",
            "position:absolute;left:0;top:0",
            0.,
        ),
    ] {
        let page = body(&format!(
            "<div style='{container}'><div style='{child};margin:5% 2%;padding:10% 5%;border:2px solid;box-sizing:border-box;width:140px;height:60px'><div style='height:5px'></div></div></div>"
        ));
        // 包含块行内尺寸均为 200px。边框盒宽 140px，不能把它当百分比的基准。
        let item = &page.children[0].children[0];
        check(item, [x + 4., 10., 140., 60.]);
        check(&item.children[0], [x + 16., 32., 116., 5.]);
    }
}

/// CSS 2.2 §9.3.2 / CSS Position 3：包含块块轴由内容决定时，该轴上的百分比（含 `calc()`）
/// 按 `auto` 处理；另一边若为固定长度仍正常生效；横竖排与根元素包含块遵循同一规则。
#[test]
fn relative_block_axis_percentages_need_a_definite_containing_block() {
    let item = |style: &str| format!("<div style='position:relative;{style};height:10px'></div>");
    let b = body(&format!(
        "<div>{}<div style='height:90px'></div></div>\
         <div style='min-height:100px'>{}</div>\
         <div style='height:100px'>{}</div>\
         <div style='height:100px;max-height:60px'>{}</div>\
         <div>{}<div style='height:90px'></div></div>\
         <div>{}<div style='height:90px'></div></div>",
        item("bottom:50%"),
        item("top:50%"),
        item("top:50%"),
        item("top:50%"),
        item("top:calc(50% + 10px)"),
        item("top:50%;bottom:20px"),
    ));
    // 高度 auto / 仅 min-height / 含百分比 calc 在不确定高度下均按 auto（不偏移）。
    check(&b.children[0].children[0], [0., 0., 400., 10.]);
    check(&b.children[1].children[0], [0., 100., 400., 10.]);
    // 显式高度 100px -> +50px；受 max-height:60px 钳制 -> +30px。
    check(&b.children[2].children[0], [0., 250., 400., 10.]);
    check(&b.children[3].children[0], [0., 330., 400., 10.]);
    check(&b.children[4].children[0], [0., 360., 400., 10.]);
    // top:50% 退回 auto 后，定长 bottom:20px 仍生效（从 y=460 上移 20 到 440）。
    check(&b.children[5].children[0], [0., 440., 400., 10.]);

    // `body` 的包含块是根元素：根块轴由内容决定时百分比不偏移，显式 100% 时参照视口偏移。
    for (axis, side, root_size, moved) in [
        ("horizontal-tb", "top", "", false),
        ("horizontal-tb", "left", "", true),
        ("horizontal-tb", "top", "height:100%", true),
        ("vertical-rl", "left", "", false),
        ("vertical-rl", "top", "", true),
        ("vertical-rl", "left", "width:100%", true),
    ] {
        let at = |inset: &str| {
            body(&format!(
                "<style>html,body{{writing-mode:{axis}}}html{{{root_size}}}body{{position:relative;{side}:{inset}}}</style><p>x</p>"
            ))
            .rect
        };
        let (still, shifted) = (at("0"), at("50%"));
        let same = (still.x, still.y) == (shifted.x, shifted.y);
        assert_eq!(same, !moved, "{axis} {side} {root_size}");
    }

    // 竖排块轴为水平轴：width:auto 时 left:50% 按 auto，行内轴 top:50% 仍按 60px 求值；
    // 正交嵌套下竖排 width:50% 参照横排父盒的确定宽度 400px 得 200px，子盒 left:50% 移 100px。
    let b = body(
        "<div style='writing-mode:vertical-rl;height:60px'>\
           <div style='position:relative;left:50%;top:50%;width:10px'></div>\
           <div style='width:90px'></div>\
         </div>\
         <div style='writing-mode:vertical-rl;width:50%;height:40px'>\
           <div style='position:relative;left:50%;width:10px'></div>\
         </div>",
    );
    let auto_v = &b.children[0];
    assert_eq!(auto_v.children[0].rect.x - auto_v.rect.x, 90.);
    assert_eq!(auto_v.children[0].rect.y, 30.);
    let def_v = &b.children[1];
    assert_eq!(def_v.rect.width, 200.);
    assert_eq!(def_v.children[0].rect.x - def_v.rect.x, 290.);
}

/// 覆盖 #494 的三类确定包含块：双侧偏移脱流盒（`position:fixed;inset:0`）、`aspect-ratio`、
/// 以及中间隔着 `display:contents` / `display:inline` 的确定包含块。
#[test]
fn relative_percentages_resolve_in_fixed_aspect_ratio_and_contents_containing_blocks() {
    // 1. position:fixed; inset:0（视口高 640 -> top:50% 为 320；含嵌套 height:50% -> 160；
    //    竖排 inset:0 视口宽 400 -> left:50% 移 200；仅给单侧 top:0 无 bottom -> 不确定）。
    let b = body_in(
        [400., 640.],
        "<div style='position:fixed;inset:0'>\
           <div style='position:relative;top:50%;height:10px'></div>\
         </div>\
         <div style='position:fixed;inset:0'>\
           <div style='height:50%'><div style='position:relative;top:50%;height:10px'></div></div>\
         </div>\
         <div style='position:fixed;inset:0;writing-mode:vertical-rl'>\
           <div style='position:relative;left:50%;width:10px'></div>\
         </div>\
         <div style='position:fixed;top:0;left:0;width:100px'>\
           <div style='position:relative;top:50%;height:10px'></div>\
           <div style='height:90px'></div>\
         </div>",
    );
    check(&b.children[0].children[0], [0., 320., 400., 10.]);
    check(
        &b.children[1].children[0].children[0],
        [0., 160., 400., 10.],
    );
    // 竖排 400px 宽，首子宽 10px 贴右在 x=390，再 left:50% (+200) -> x=590。
    check(&b.children[2].children[0], [590., 0., 10., 640.]);
    check(&b.children[3].children[0], [0., 0., 100., 10.]);

    // 2. aspect-ratio 得出确定高度 / 宽度（含内容溢出撑高时仍以比例高度 50px 为基准，
    //    以及经嵌套 height:50% 传递与竖排对偶）。
    let b = body(
        "<div style='width:100px;aspect-ratio:2/1'>\
           <div style='position:relative;top:50%;height:10px'></div>\
         </div>\
         <div style='width:100px;aspect-ratio:2/1'>\
           <div style='position:relative;top:50%;height:10px'></div>\
           <div style='height:190px'></div>\
         </div>\
         <div style='width:200px;aspect-ratio:1/1'>\
           <div style='height:50%'><div style='position:relative;top:50%;height:10px'></div></div>\
         </div>\
         <div style='writing-mode:vertical-rl;height:100px;aspect-ratio:2/1'>\
           <div style='position:relative;left:50%;width:10px'></div>\
         </div>",
    );
    // y=0..50，50% 为 +25。
    check(&b.children[0].children[0], [0., 25., 100., 10.]);
    // y=50..250（内容撑高到 200px），但比例确定高度为 50px，偏移仍是 +25 -> y=75。
    assert_eq!(b.children[1].rect.height, 200.);
    check(&b.children[1].children[0], [0., 75., 100., 10.]);
    // y=250..450，中间 height:50% 得 100px，再 top:50% 得 +50 -> y=300。
    assert_eq!(b.children[2].children[0].rect.height, 100.);
    check(
        &b.children[2].children[0].children[0],
        [0., 300., 200., 10.],
    );
    // 竖排高 100px、比例 2/1 -> 宽 200px，贴右在 x=190，left:50% (+100) -> x=290。
    assert_eq!(b.children[3].rect.width, 200.);
    assert_eq!(
        b.children[3].children[0].rect.x - b.children[3].rect.x,
        290.
    );

    // 3. 中间隔着 display:contents（单层、多层含 height:50%、以及 auto 高度对照）与 display:inline。
    let b = body(
        "<div style='height:100px'>\
           <div style='display:contents'><div style='position:relative;top:50%;height:10px'></div></div>\
         </div>\
         <div style='height:200px'>\
           <div style='display:contents'>\
             <div style='height:50%'>\
               <div style='display:contents'><div style='position:relative;top:50%;height:10px'></div></div>\
             </div>\
           </div>\
         </div>\
         <div>\
           <div style='display:contents'><div style='position:relative;top:50%;height:10px'></div></div>\
           <div style='height:90px'></div>\
         </div>\
         <div style='width:200px;height:100px'>\
           <span><span style='position:relative;top:50%;left:50%;display:inline-block;vertical-align:top;width:10px;height:10px'></span></span>\
         </div>\
         <div style='width:200px'>\
           <span><span style='position:relative;top:50%;left:50%;display:inline-block;vertical-align:top;width:10px;height:10px'></span></span>\
           <div style='height:90px'></div>\
         </div>",
    );
    check(&b.children[0].children[0].children[0], [0., 50., 400., 10.]);
    check(
        &b.children[1].children[0].children[0].children[0].children[0],
        [0., 150., 400., 10.],
    );
    check(
        &b.children[2].children[0].children[0],
        [0., 300., 400., 10.],
    );
    let inline_def = &b.children[3].children[0].children[0];
    assert_eq!(inline_def.rect.x, 100.);
    assert_eq!(inline_def.rect.y - b.children[3].rect.y, 50.);
    // 自动高度块内的行内后代：行内轴 left:50% 仍偏移 100，块轴 top:50% 按 auto 不偏移。
    let inline_auto = &b.children[4].children[0].children[0];
    assert_eq!(inline_auto.rect.x, 100.);
    assert_eq!(inline_auto.rect.y - b.children[4].rect.y, 0.);
}

/// 弹性盒、网格、表格单元格与分页容器中的相对定位块轴百分比。
#[test]
fn relative_percentages_respect_flex_grid_table_and_pagination_definiteness() {
    // Flex：auto 高度容器的直接项目不动；被拉伸项目与有确定主尺寸的列项目可解析；
    // 未拉伸且高度 auto 的项目不动。
    let b = body(
        "<div style='display:flex'>\
           <div style='position:relative;top:50%;height:10px'></div>\
           <div style='height:90px'></div>\
         </div>\
         <div style='display:flex'>\
           <div><div style='position:relative;top:50%;height:10px'></div></div>\
           <div style='height:90px'></div>\
         </div>\
         <div style='display:flex;height:100px;align-items:flex-start'>\
           <div><div style='position:relative;top:50%;height:10px'></div><div style='height:50px'></div></div>\
         </div>\
         <div style='display:flex;flex-direction:column;height:200px'>\
           <div style='flex:1'><div style='position:relative;top:50%;height:10px'></div></div>\
         </div>\
         <div style='display:flex;flex-direction:column'>\
           <div style='flex:0 0 100px'><div style='position:relative;top:50%;height:10px'></div></div>\
         </div>\
         <div style='display:flex;flex-direction:column'>\
           <div><div style='position:relative;top:50%;height:10px'></div><div style='height:50px'></div></div>\
         </div>",
    );
    assert_eq!(b.children[0].children[0].rect.y - b.children[0].rect.y, 0.);
    assert_eq!(
        b.children[1].children[0].children[0].rect.y - b.children[1].children[0].rect.y,
        45.
    );
    assert_eq!(
        b.children[2].children[0].children[0].rect.y - b.children[2].children[0].rect.y,
        0.
    );
    assert_eq!(
        b.children[3].children[0].children[0].rect.y - b.children[3].children[0].rect.y,
        100.
    );
    assert_eq!(
        b.children[4].children[0].children[0].rect.y - b.children[4].children[0].rect.y,
        50.
    );
    assert_eq!(
        b.children[5].children[0].children[0].rect.y - b.children[5].children[0].rect.y,
        0.
    );

    // Grid：相对定位的网格项目以自身网格区域为包含块；拉伸项目子盒可解析，start 非拉伸项目不动。
    let b = body(
        "<div style='display:grid;grid-template-rows:100px 60px'>\
           <div style='position:relative;top:50%;height:10px'></div>\
           <div style='position:relative;top:50%;height:10px'></div>\
         </div>\
         <div style='display:grid;grid-template-rows:100px'>\
           <div><div style='position:relative;top:50%;height:10px'></div></div>\
         </div>\
         <div style='display:grid;grid-template-rows:100px'>\
           <div style='align-self:start'><div style='position:relative;top:50%;height:10px'></div><div style='height:50px'></div></div>\
         </div>",
    );
    assert_eq!(b.children[0].children[0].rect.y - b.children[0].rect.y, 50.);
    assert_eq!(
        b.children[0].children[1].rect.y - (b.children[0].rect.y + 100.),
        30.
    );
    assert_eq!(
        b.children[1].children[0].children[0].rect.y - b.children[1].children[0].rect.y,
        50.
    );
    assert_eq!(
        b.children[2].children[0].children[0].rect.y - b.children[2].children[0].rect.y,
        0.
    );

    // Table cell：自动高度单元格不偏移，显式高度单元格按其内容高度偏移。
    let b = body(
        "<table style='border-spacing:0'><tr>\
           <td style='padding:0;vertical-align:top'><div style='position:relative;top:50%;height:10px'></div><div style='height:90px'></div></td>\
           <td style='padding:0;vertical-align:top;height:100px'><div style='position:relative;top:50%;height:10px'></div></td>\
         </tr></table>",
    );
    let cells = &b.children[0].children[0].children[0].children;
    assert_eq!(cells[0].children[0].rect.y - cells[0].rect.y, 0.);
    assert_eq!(cells[1].children[0].rect.y - cells[1].rect.y, 50.);

    // 分页：定高包含块跨两页时仍按其确定内容高度 160px 求 25% (= 40px)，不受跨页并集外框干扰。
    let options = RenderOptions {
        case_id: "position-paged".into(),
        viewport_width: 200.,
        viewport_height: 100.,
        device_pixel_ratio: 1.,
        font_size_px: 16.,
        line_height: "normal".into(),
        matrix_injection: MatrixInjection::Layer,
        hyphen_data_dir: None,
        resource_root: Some(std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../.."
        ))),
    };
    let paged = render_html_paged(
        "<!doctype html><style>@page{size:200px 100px;margin:0}body{margin:0}</style>\
         <div style='height:160px'>\
           <div style='position:relative;top:25%;height:10px'></div>\
         </div>",
        Path::new("."),
        &options,
        &PageOptions::default(),
    )
    .unwrap();
    let pbody = paged
        .output
        .layout_dump
        .root
        .children
        .into_iter()
        .find(|n| n.tag == "body")
        .unwrap();
    assert_eq!(pbody.children[0].children[0].rect.y, 40.);

    // 绝对定位双侧偏移（top:0; bottom:0）即便祖先高度 auto，自身仍获得确定高度。
    let b = body(
        "<div style='position:relative'>\
           <div style='height:120px'></div>\
           <div style='position:absolute;top:0;bottom:0;left:0;width:80px'>\
             <div style='position:relative;top:50%;height:10px'></div>\
           </div>\
         </div>",
    );
    check(&b.children[0].children[1].children[0], [0., 60., 80., 10.]);

    // 竖排自动宽浮动（收缩适应内容宽）：宽度不确定，子盒 left:50% 不偏移。
    let b = body(
        "<div style='writing-mode:vertical-rl;float:left;height:60px'>\
           <div style='position:relative;left:50%;width:10px'></div>\
           <div style='width:90px'></div>\
         </div>",
    );
    assert_eq!(b.children[0].children[0].rect.x - b.children[0].rect.x, 90.);
}
