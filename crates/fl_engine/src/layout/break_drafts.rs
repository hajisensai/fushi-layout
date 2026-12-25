//! CSS Text 3 §5 的 word-break、line-break 与内容语言都作用于行内文字。每种用到的取值
//! 组合各对整段求一份断点，保留跨元素的字符上下文，再按行内项选用。
use super::*;
use crate::glyph_metrics::{backend, GlyphMetricsBackend};
use crate::style::{LineBreak, WordBreak};
use crate::text::WritingSystem;

#[derive(Clone, Copy, PartialEq)]
struct BreakMode {
    word_break: WordBreak,
    line_break: LineBreak,
    white_space: WhiteSpace,
    system: WritingSystem,
}

struct Draft {
    mode: BreakMode,
    lang: Option<String>,
    breaks: BTreeSet<usize>,
}

pub(super) struct BreakDrafts {
    /// 容器取值排第一。
    drafts: Vec<Draft>,
    /// 每个行内项末端选用的底稿。全部取容器底稿时为空。
    choice: Vec<usize>,
    /// 不占缓冲区的项与前一项同一末端，不能覆盖前一项的选择。
    skips: BTreeSet<usize>,
}

impl BreakDrafts {
    pub(super) fn container(&self) -> &BTreeSet<usize> {
        &self.drafts[0].breaks
    }

    fn after(&self, idx: usize) -> usize {
        self.choice.get(idx).copied().unwrap_or(0)
    }

    pub(super) fn override_after(&self, idx: usize) -> Option<&BTreeSet<usize>> {
        let at = self.after(idx);
        (at > 0 && !self.skips.contains(&idx)).then(|| &self.drafts[at].breaks)
    }

    pub(super) fn line_break_after(&self, idx: usize) -> LineBreak {
        self.drafts[self.after(idx)].mode.line_break
    }

    pub(super) fn has_anywhere(&self) -> bool {
        self.drafts
            .iter()
            .any(|draft| draft.mode.line_break == LineBreak::Anywhere)
    }

    /// 从新行行首重切各底稿的词典段，返回可能改变的字节区间。
    pub(super) fn resegment(&mut self, text: &str, at: usize) -> Vec<std::ops::Range<usize>> {
        self.drafts
            .iter_mut()
            .filter_map(|draft| {
                crate::text::resegment_dictionary_at_line_start(
                    text,
                    at,
                    draft.mode.line_break,
                    draft.mode.word_break,
                    draft.lang.as_deref(),
                    &mut draft.breaks,
                )
            })
            .collect()
    }

    fn select(&mut self, text: &str, mode: BreakMode, lang: Option<String>) -> usize {
        if let Some(at) = self.drafts.iter().position(|draft| draft.mode == mode) {
            return at;
        }
        let breaks = line_break_opportunities_with_white_space(
            text,
            mode.line_break,
            mode.word_break,
            mode.white_space,
            lang.as_deref(),
        );
        self.drafts.push(Draft { mode, lang, breaks });
        self.drafts.len() - 1
    }
}

impl LayoutContext<'_> {
    /// 行内项 `at - 1` 与 `at` 之间适用的 line-break。两侧属于不同元素时 CSS Text 3 未作
    /// 规定，取最近公共祖先，与 white-space 的规则一致。
    pub(super) fn boundary_line_break(
        &self,
        container: NodeId,
        items: &[InlineItem],
        at: usize,
    ) -> LineBreak {
        let left = &items[at - 1];
        // 段尾之后没有行内项。
        let owner = self.boundary_owner(container, left, items.get(at).unwrap_or(left));
        self.style(owner).line_break
    }

    fn boundary_owner(&self, container: NodeId, left: &InlineItem, right: &InlineItem) -> NodeId {
        if left.owner_elem == right.owner_elem {
            return left.owner_elem;
        }
        self.shared_justify_owner(left.owner_elem, right.owner_elem)
            .unwrap_or(container)
    }

    /// `white_space` 是容器取值，供自身禁止折行的行内项沿用。归档度量只区分 word-break。
    pub(super) fn break_drafts(
        &self,
        container: NodeId,
        container_style: &ComputedStyle,
        items: &[InlineItem],
        text: &str,
        white_space: WhiteSpace,
    ) -> BreakDrafts {
        let lang = self.dom.effective_lang(container);
        let base = BreakMode {
            word_break: container_style.word_break,
            line_break: container_style.line_break,
            white_space,
            system: WritingSystem::of(lang.as_deref()),
        };
        let mut out = BreakDrafts {
            drafts: Vec::new(),
            choice: Vec::new(),
            skips: BTreeSet::new(),
        };
        out.select(text, base, lang.clone());
        let exact = backend() == GlyphMetricsBackend::Exact;
        if !exact {
            for item in items {
                let word_break = self.style(item.owner_elem).word_break;
                let mode = BreakMode { word_break, ..base };
                let at = out.select(text, mode, lang.clone());
                out.choice.push(at);
            }
            return out;
        }
        if items.iter().all(|item| item.owner_elem == container) {
            return out;
        }
        let style = |id| {
            if id == container {
                container_style
            } else {
                self.style(id)
            }
        };
        let mut known: BTreeMap<(NodeId, NodeId), usize> = BTreeMap::new();
        let mut last = None;
        out.choice = vec![0; items.len()];
        let mut next: Option<&InlineItem> = None;
        for (idx, item) in items.iter().enumerate().rev() {
            if item.buf_start == item.buf_end {
                out.skips.insert(idx);
                continue;
            }
            let right = next.unwrap_or(item);
            next = Some(item);
            let key = (item.owner_elem, right.owner_elem);
            out.choice[idx] = match last {
                Some((pair, at)) if pair == key => at,
                _ => *known.entry(key).or_insert_with(|| {
                    // 空白之后的断点由空白所在的元素决定，word-break 也沿用左侧元素。
                    let left = style(item.owner_elem);
                    let owner = self.boundary_owner(container, item, right);
                    let lang = self.dom.effective_lang(owner);
                    let mode = BreakMode {
                        word_break: left.word_break,
                        line_break: style(owner).line_break,
                        white_space: match left.white_space {
                            WhiteSpace::Nowrap | WhiteSpace::Pre => white_space,
                            own => own,
                        },
                        system: WritingSystem::of(lang.as_deref()),
                    };
                    out.select(text, mode, lang)
                }),
            };
            last = Some((key, out.choice[idx]));
        }
        for idx in 1..items.len() {
            if out.skips.contains(&idx) {
                out.choice[idx] = out.choice[idx - 1];
            }
        }
        out
    }
}
