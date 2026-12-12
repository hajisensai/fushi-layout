use fl_engine::{render_html, style::MatrixInjection, RenderOptions};
use fl_tree::{BoxNode, Rect};
use std::path::Path;

fn run(html: &str) -> BoxNode {
    let opts = RenderOptions {
        case_id: "table-probe".into(),
        viewport_width: 360.,
        viewport_height: 640.,
        device_pixel_ratio: 2.,
        font_size_px: 16.,
        line_height: "normal".into(),
        matrix_injection: MatrixInjection::Layer,
        hyphen_data_dir: None,
    };
    render_html(html, Path::new("."), &opts)
        .unwrap()
        .layout_dump
        .root
}

fn boxes(root: &BoxNode, tag: &str) -> Vec<Rect> {
    let mut result = vec![];
    if root.tag == tag {
        result.push(root.rect);
    }
    for child in &root.children {
        result.extend(boxes(child, tag));
    }
    result
}

#[test]
fn shared_edges_caption_and_colspan() {
    let root = run(
        r#"<style>body{margin:0}table{border-collapse:collapse}td{padding:2px;border:1px solid}div{width:25px;height:8px}caption{height:9px}</style><table><caption></caption><tbody><tr><td><div></div></td><td><div></div></td></tr><tr><td colspan=2><div></div></td></tr></tbody></table>"#,
    );
    let table = boxes(&root, "table")[0];
    let cells = boxes(&root, "td");
    assert_eq!((table.width, table.height), (61., 36.));
    assert_eq!((cells[0].x, cells[0].y), (0.5, 9.5));
    assert_eq!(cells[2].width, cells[0].width + cells[1].width);
    assert_eq!(boxes(&root, "caption")[0].width, table.width);
}

#[test]
fn css_roles_separate_spacing_and_row_alignment() {
    let root = run(
        r#"<style>body{margin:0}section{display:table;border-spacing:4px 3px}p{display:table-row;margin:0}span{display:table-cell;width:15px}b{display:block;height:10px}i{display:block;height:6px}</style><section><p><span><b></b></span><span><i></i></span></p></section>"#,
    );
    let table = boxes(&root, "section")[0];
    assert_eq!((table.width, table.height), (42., 16.));
    assert_eq!(boxes(&root, "span")[1].x, 23.);
    assert_eq!(boxes(&root, "i")[0].y, 5.);
}

#[test]
fn rowspan_zero_stops_at_group_boundary() {
    let root = run(
        r#"<style>body{margin:0}table{border-spacing:0}td{padding:0;width:12px;height:10px}</style><table><tbody><tr><td rowspan="0"></td><td></td></tr><tr><td></td></tr></tbody><tbody><tr><td></td><td></td></tr></tbody></table>"#,
    );
    let cells = boxes(&root, "td");
    assert_eq!(cells[0].height, 20.);
    assert_eq!(cells[2].x, 12.);
    assert_eq!(cells[3].x, 0.);
    assert_eq!(cells[3].y, 20.);
}
