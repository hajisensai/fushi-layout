//! 仅测试构建记录断行后的逻辑行内项。保留注音轨道和原子盒的边界，禁止用字形坐标拼行。
use super::{InlineItem, InlinePayload, NodeId};
use crate::glyph_metrics::{with_backend, GlyphMetricsBackend};
use crate::{render_file, MatrixInjection, RenderOptions};
use serde::Serialize;
use std::cell::RefCell;
use std::path::Path;

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Item {
    Text(NodeId, usize),
    Atomic(NodeId),
    Ruby {
        base: Vec<Item>,
        rt_elem: Option<NodeId>,
        rt: Vec<Item>,
        rtc_elem: Option<NodeId>,
        rtc: Vec<Item>,
    },
    Marker,
    Unsupported,
}

fn items(input: &[InlineItem]) -> Vec<Item> {
    input
        .iter()
        .map(|item| match &item.payload {
            InlinePayload::Text {
                text_node_id,
                cluster_idx,
                ..
            } => Item::Text(*text_node_id, *cluster_idx),
            InlinePayload::Atomic { elem_id } => Item::Atomic(*elem_id),
            InlinePayload::RubyColumn {
                base_items,
                rt_elem,
                rt_items,
                rtc_elem,
                rtc_items,
                ..
            } => Item::Ruby {
                base: items(base_items),
                rt_elem: *rt_elem,
                rt: items(rt_items),
                rtc_elem: *rtc_elem,
                rtc: items(rtc_items),
            },
            InlinePayload::ListMarker { .. }
            | InlinePayload::WordBreakOpportunity { .. }
            | InlinePayload::ForcedBreak { cluster: None, .. } => Item::Marker,
            _ => Item::Unsupported,
        })
        .collect()
}

#[derive(Default, Serialize)]
struct Trace {
    sources: usize,
    lines: Vec<(NodeId, usize, Vec<Item>)>,
    elements: Vec<(NodeId, String)>,
    nodes: Vec<(NodeId, String, usize)>,
}

thread_local! {
    static ACTIVE: RefCell<Option<Trace>> = const { RefCell::new(None) };
}

pub(super) fn begin(env: &super::RunEnv<'_>, fragmented: bool) {
    ACTIVE.with_borrow_mut(|state| {
        if let Some(trace) = state {
            assert_eq!(trace.sources, 0, "多次排版需要单独确认最终轮次");
            assert!(!fragmented && env.letter_splits.is_empty());
            assert!(env.styles.values().all(|s| {
                !s.writing_mode.is_vertical() && s.direction == super::Direction::Ltr
            }));
            trace.sources = env.source_len;
        }
    });
}

pub(super) fn line(container: NodeId, index: usize, row: &[InlineItem]) {
    ACTIVE.with_borrow_mut(|state| {
        if let Some(trace) = state {
            trace.lines.push((container, index, items(row)));
        }
    });
}

// 复用导出器的源节点编号、路径和文本下标，生成内容不在导出的源 DOM 中。
pub(crate) fn element(id: NodeId, path: &str) {
    ACTIVE.with_borrow_mut(|state| {
        if let Some(trace) = state {
            trace.elements.push((id, path.into()));
        }
    });
}

pub(crate) fn node(id: NodeId, path: &str, index: usize) {
    ACTIVE.with_borrow_mut(|state| {
        if let Some(trace) = state {
            trace.nodes.push((id, path.into(), index));
        }
    });
}

#[test]
#[ignore = "公开弹窗诊断需要 conformance/fonts/files 的锁定字体"]
fn public_popups() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance");
    for id in [
        "dict/mdx/grid-table-popup.html",
        "dict/yomitan/structured-content.html",
    ] {
        let opts = RenderOptions {
            case_id: id.into(),
            viewport_width: 360.,
            viewport_height: 640.,
            device_pixel_ratio: 2.,
            font_size_px: 16.,
            line_height: "normal".into(),
            matrix_injection: MatrixInjection::Layer,
            hyphen_data_dir: None,
            resource_root: Some(root.clone()),
        };
        let file = root.join("corpus").join(id);
        let html = std::fs::read_to_string(&file).unwrap();
        assert!(!html.to_ascii_lowercase().contains("<script"));
        ACTIVE.set(Some(Trace::default()));
        let output = with_backend(GlyphMetricsBackend::Exact, || render_file(&file, &opts));
        let trace = ACTIVE.take().unwrap();
        let dump = output.unwrap().layout_dump;
        assert!(!trace.lines.is_empty() && !trace.nodes.is_empty());
        let record = serde_json::json!({ "trace": trace, "dump": dump });
        println!("FL_POPUP {record}");
    }
}
