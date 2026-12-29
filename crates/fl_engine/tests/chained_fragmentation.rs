//! CSS Fragmentation 3 §2.1、§5.3 和 Multi-column Layout 1 §6。
//! 检查同一盒跨栏、跨页时各片段的占用，以及平行流与普通流的位置。
use fl_engine::{
    paged::{PageOptions, PageSide, PagedOutput},
    render_html, render_html_paged,
    style::MatrixInjection,
    RenderOptions,
};
use fl_tree::{BoxNode, Rect};
use std::path::Path;

const MODES: [&str; 3] = ["horizontal-tb", "vertical-rl", "vertical-lr"];

fn options() -> RenderOptions {
    RenderOptions {
        case_id: "unit/chained-fragmentation.html".into(),
        viewport_width: 200.,
        viewport_height: 100.,
        device_pixel_ratio: 1.,
        font_size_px: 16.,
        line_height: "normal".into(),
        matrix_injection: MatrixInjection::Layer,
        hyphen_data_dir: None,
        resource_root: None,
    }
}

fn source(mode: &str, css: &str, body: &str) -> String {
    format!("<!doctype html><style>html{{writing-mode:{mode}}}body,p,h2{{margin:0}}section{{columns:2;column-gap:0}}{css}</style><body>{body}")
}

fn pages(mode: &str, css: &str, body: &str) -> PagedOutput {
    render_html_paged(
        &source(mode, css, body),
        Path::new("."),
        &options(),
        &PageOptions::default(),
    )
    .unwrap()
}

fn render(mode: &str, css: &str, body: &str, paged: bool) -> BoxNode {
    let out = if paged {
        pages(mode, css, body).output
    } else {
        render_html(&source(mode, css, body), Path::new("."), &options()).unwrap()
    };
    out.layout_dump.root.children[1].clone()
}

fn extent(mode: &str, r: Rect) -> f64 {
    if mode == "horizontal-tb" {
        r.height
    } else {
        r.width
    }
}

fn sum(mode: &str, node: &BoxNode) -> f64 {
    node.fragment_rects().iter().map(|r| extent(mode, *r)).sum()
}

fn block_start(mode: &str, r: Rect) -> f64 {
    match mode {
        "horizontal-tb" => r.y,
        "vertical-rl" => 200. - r.x - r.width,
        _ => r.x,
    }
}

#[test]
fn viewport_overflow_does_not_discard_later_pages_or_nested_columns() {
    let text = "<p></p>".repeat(24);
    for (body_css, count) in [("height:100px", 5), ("columns:2;column-gap:0", 3)] {
        let run = |overflow: &str| {
            pages(
                "horizontal-tb",
                &format!(
                    "body{{{body_css};overflow:{overflow}}}p{{height:20px;break-inside:avoid}}"
                ),
                &text,
            )
        };
        let expected = run("visible");
        assert_eq!(expected.pages.len(), count);
        for overflow in ["auto", "hidden", "scroll", "clip"] {
            let actual = run(overflow);
            assert_eq!(actual.pages.len(), count, "{body_css} {overflow}");
            assert_eq!(
                actual.output.layout_dump.root, expected.output.layout_dump.root,
                "{body_css} {overflow}"
            );
        }
    }
}

#[test]
fn body_keeps_viewport_identity_after_anonymous_column_rows_are_inserted() {
    let text = format!("{}<h2></h2>{}", "<p></p>".repeat(4), "<p></p>".repeat(6));
    for mode in MODES {
        let run = |overflow: &str| {
            render(
                mode,
                &format!(
                    "html{{columns:2;column-gap:0}}body{{overflow:{overflow}}}\
                      h2{{column-span:all}}p,h2{{block-size:20px;break-inside:avoid}}"
                ),
                &text,
                false,
            )
        };
        let expected = run("visible");
        let heading = expected.children[4].rect;
        let inline = if mode == "horizontal-tb" {
            heading.width
        } else {
            heading.height
        };
        assert_eq!(inline, if mode == "horizontal-tb" { 200. } else { 100. });
        for overflow in ["auto", "scroll", "hidden", "clip"] {
            assert_eq!(run(overflow), expected, "{mode} {overflow}");
        }
    }
}

#[test]
fn a_float_after_columns_starts_where_the_last_row_ends() {
    for mode in MODES {
        let size = if mode == "horizontal-tb" { 20 } else { 40 };
        for count in [4, 14, 24] {
            for avoid in ["auto", "avoid"] {
                let css=format!("div{{block-size:{size}px;break-inside:{avoid}}}i{{float:left;inline-size:30px;block-size:10px}}p{{block-size:10px}}");
                let html = format!(
                    "<section>{}</section><i></i><p></p>",
                    "<div></div>".repeat(count)
                );
                let out = pages(mode, &css, &html);
                assert_eq!(out.pages.len(), count / 10 + 1, "{mode} {count} {avoid}");
                let nodes = &out.output.layout_dump.root.children[1].children;
                let last = *nodes[0].fragment_rects().last().unwrap();
                let expected = block_start(mode, last) + extent(mode, last);
                for i in [1, 2] {
                    let r = nodes[i].rect;
                    assert_eq!(block_start(mode, r), expected, "{mode} {count} {avoid} {i}");
                    let page = out.pages.last().unwrap().page_area;
                    assert!(
                        r.x >= page.x && r.x + r.width <= page.x + page.width,
                        "{mode} {count} {avoid} {i}: {r:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn side_breaks_inside_a_float_leave_primary_pages_and_decoration_intact() {
    for mode in MODES {
        let size = if mode == "horizontal-tb" { 50 } else { 100 };
        let css=format!("aside{{float:left;inline-size:30px;background:silver}}div{{block-size:20px}}p{{block-size:{size}px}}");
        let paragraphs = "<p></p>".repeat(6);
        let baseline = pages(mode, &css, &paragraphs);
        assert_eq!(baseline.pages.len(), 3);
        for rule in ["right", "left", "recto", "verso", "page"] {
            let body = format!(
                "<aside><div></div><div style='break-before:{rule}'></div></aside>{paragraphs}"
            );
            let out = pages(mode, &css, &body);
            assert_eq!(out.pages, baseline.pages, "{mode} {rule}");
            let b = &out.output.layout_dump.root.children[1];
            let base = &baseline.output.layout_dump.root.children[1];
            assert_eq!(b.fragment_rects(), base.fragment_rects(), "{mode} {rule}");
            for (p, q) in b.children[1..].iter().zip(&base.children) {
                assert_eq!(p.rect, q.rect, "{mode} {rule}");
            }
            let side = match rule {
                "right" => PageSide::Right,
                "left" => PageSide::Left,
                "recto" => out.pages[0].side,
                _ => out.pages[1].side,
            };
            let next = out.pages[1..]
                .iter()
                .find(|p| p.side == side)
                .unwrap()
                .page_area;
            let float = &b.children[0];
            assert_eq!(float.fragment_rects().len(), 2);
            for r in [float.children[1].rect, float.fragment_rects()[1]] {
                assert!(
                    r.x >= next.x && r.x + r.width <= next.x + next.width,
                    "{mode} {rule} {r:?}"
                );
            }
        }
    }
}

#[test]
fn floats_respect_existing_blank_pages_and_their_own_independent_breaks() {
    let css="@page:blank{size:80px 100px}aside{float:left;inline-size:30px}div,p{block-size:20px}p:nth-of-type(2){break-before:right}p:nth-of-type(3){break-before:page}";
    let paragraphs = "<p></p>".repeat(3);
    let baseline = pages("horizontal-tb", css, &paragraphs);
    let floated =
        |side: &str| format!("<aside><div></div><div style='break-before:{side}'></div></aside>");
    for (side, other) in [("right", "left"), ("left", "right")] {
        let body = format!(
            "<main>{}{}</main>{paragraphs}",
            floated(side),
            floated(other)
        );
        let out = pages("horizontal-tb", css, &body);
        assert_eq!(out.pages, baseline.pages);
        let b = &out.output.layout_dump.root.children[1];
        let base = &baseline.output.layout_dump.root.children[1];
        for (p, q) in b.children[1..].iter().zip(&base.children) {
            assert_eq!(p.rect, q.rect);
        }
        for (float, side) in b.children[0].children.iter().zip([side, other]) {
            let page = out.pages[if side == "right" { 2 } else { 3 }].page_area;
            let r = float.children[1].rect;
            assert!(
                r.x >= page.x && r.x + r.width <= page.x + page.width,
                "{side} {r:?}"
            );
        }
    }
}

#[test]
fn forced_page_inside_a_float_preserves_the_surrounding_multicolumn_row() {
    let css="section{column-fill:auto}aside{float:left;inline-size:10px}div{height:10px}p{height:50px;break-inside:avoid}";
    let paragraphs = "<p></p>".repeat(12);
    let baseline = pages(
        "horizontal-tb",
        css,
        &format!("<section>{paragraphs}</section>"),
    );
    let out=pages("horizontal-tb",css,&format!("<section><aside><div></div><div style='break-before:right'></div></aside>{paragraphs}</section>"));
    assert_eq!(out.pages, baseline.pages);
    let b = &out.output.layout_dump.root.children[1].children[0];
    let base = &baseline.output.layout_dump.root.children[1].children[0];
    for (p, q) in b.children[1..].iter().zip(&base.children) {
        assert_eq!(p.rect, q.rect);
    }
    let float = &b.children[0];
    assert_eq!(float.fragment_rects().len(), 2);
    assert_eq!(float.children[1].rect.x, 400.);
}

const SPAN_CSS: &str = "h2{column-span:all}div,h2,p{block-size:10px}div{break-inside:avoid}";

#[test]
fn a_split_ancestor_has_one_block_size_even_with_several_spanners() {
    for mode in MODES {
        for paged in [false, true] {
            for count in [1, 2] {
                for (property, total) in [
                    ("block-size:60px", 60.),
                    ("min-block-size:60px", 60.),
                    ("max-block-size:15px", 15.),
                    ("block-size:90px;max-block-size:60px", 60.),
                    (
                        "block-size:20px;min-block-size:60px;max-block-size:40px",
                        60.,
                    ),
                ] {
                    let css = format!("{SPAN_CSS}article{{{property}}}");
                    let html = format!(
                        "<section><article>{}<div></div></article></section><p></p>",
                        "<div></div><h2></h2>".repeat(count)
                    );
                    let b = render(mode, &css, &html, paged);
                    let a = &b.children[0].children[0];
                    assert_eq!(
                        sum(mode, a),
                        total,
                        "{mode} {paged} {property} {count} {:?}",
                        a.fragment_rects()
                    );
                    assert_eq!(block_start(mode, a.children[1].rect), 10.);
                    if total == 60. {
                        assert_eq!(
                            block_start(mode, b.children[1].rect),
                            total + 10. * count as f64
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn split_sizing_counts_borders_once_and_keeps_the_original_percentage_base() {
    for mode in MODES {
        for paged in [false, true] {
            for (deco, total) in [("slice", 60.), ("clone", 66.)] {
                let css=format!("{SPAN_CSS}article{{box-sizing:border-box;border:1px solid;padding:2px;block-size:60px;box-decoration-break:{deco}}}div{{block-size:50%}}");
                let b = render(
                    mode,
                    &css,
                    "<section><article><div></div><h2></h2><div></div></article></section><p></p>",
                    paged,
                );
                let a = &b.children[0].children[0];
                assert_eq!(
                    sum(mode, a),
                    total,
                    "{mode} {paged} {deco} {:?}",
                    a.fragment_rects()
                );
                for i in [0, 2] {
                    assert_eq!(
                        extent(mode, a.children[i].rect),
                        27.,
                        "{mode} {paged} {deco} {i}"
                    );
                }
            }
        }
    }
}

#[test]
fn split_sizing_includes_empty_fragments_and_nested_ancestors() {
    for mode in MODES {
        for paged in [false, true] {
            let css = format!("{SPAN_CSS}article{{block-size:60px}}main{{block-size:50%}}");
            for body in [
                "<h2></h2><div></div>",
                "<div></div><h2></h2>",
                "<div></div><h2></h2><div></div>",
            ] {
                let b = render(
                    mode,
                    &css,
                    &format!("<section><article><main>{body}</main></article></section><p></p>"),
                    paged,
                );
                let a = &b.children[0].children[0];
                assert_eq!(
                    sum(mode, a),
                    60.,
                    "{mode} {paged} {body} {:?}",
                    a.fragment_rects()
                );
                assert_eq!(sum(mode, &a.children[0]), 30., "{mode} {paged} {body}");
            }
        }
    }
}

#[test]
fn space_before_a_break_counts_towards_the_ancestors_block_size() {
    let body =
        "<section><article><div></div><div></div><h2></h2><div></div></article></section><p></p>";
    for mode in MODES {
        for paged in [false, true] {
            for (property, total) in [
                ("block-size:80px", 80.),
                ("min-block-size:80px", 80.),
                ("block-size:200px", 200.),
                ("min-block-size:200px", 200.),
                ("max-block-size:50px", 50.),
            ] {
                let css=format!("{SPAN_CSS}article{{{property}}}div:first-child{{block-size:15px}}div:nth-child(2){{block-size:30px}}");
                let b = render(mode, &css, body, paged);
                let a = &b.children[0].children[0];
                assert_eq!(
                    sum(mode, a),
                    total,
                    "{mode} {paged} {property} {:?}",
                    a.fragment_rects()
                );
                // 15px 的块占第一栏，30px 的块占第二栏。首栏末尾的 15px 也要扣掉。
                if total == 80. {
                    assert_eq!(block_start(mode, b.children[1].rect), 60.);
                }
                if total == 200. && paged && mode == "horizontal-tb" {
                    assert!(
                        b.children[1].rect.x >= 200. && b.children[1].rect.x < 400.,
                        "{property} {:?}",
                        b.children[1].rect
                    );
                }
            }
        }
    }
}

#[test]
fn a_percentage_split_ancestor_uses_the_original_multicolumn_containing_block() {
    for mode in MODES {
        for paged in [false, true] {
            let css = format!("{SPAN_CSS}section{{block-size:80px}}article{{block-size:75%}}");
            let b = render(
                mode,
                &css,
                "<section><article><div></div><h2></h2><div></div></article></section>",
                paged,
            );
            let a = &b.children[0].children[0];
            assert_eq!(sum(mode, a), 60., "{mode} {paged} {:?}", a.fragment_rects());
        }
    }
}

#[test]
fn a_page_skipped_by_every_float_uses_the_blank_page_style() {
    let css =
        "@page:blank{size:80px 100px}aside{float:left;inline-size:30px}div,p{block-size:20px}";
    let first = "<aside><div></div><div style='break-before:right'></div></aside>";
    let second = "<aside><div></div><div style='break-before:left'></div></aside>";
    for (more, width) in [("", 80.), (second, 200.)] {
        let out = pages("horizontal-tb", css, &format!("{first}{more}<p></p>"));
        assert_eq!(out.pages.len(), 3);
        assert_eq!(out.pages[1].page_box.width, width);
        let b = &out.output.layout_dump.root.children[1];
        assert_eq!(b.children[0].children[1].rect.x, 200. + width);
    }
}
