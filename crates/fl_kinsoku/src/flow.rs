//! 块流与行内流以逻辑轴度量，转储时统一换算到视口坐标。

use fl_text::LineBreaker;
use fl_tree::{BoxNode, Cluster, Rect, TextRun};
use icu_locale_core::LanguageIdentifier;
use icu_segmenter::GraphemeClusterSegmenter;
use scraper::{ElementRef, Node};

use crate::font::{to_pixels, to_units, Font, Glyph};
use crate::style::{Style, Stylesheet, WritingMode};

pub(crate) struct Context<'a> {
    pub styles: &'a Stylesheet,
    pub font: &'a Font<'a>,
    pub font_size: f64,
    pub line_height: f64,
    pub viewport_height: f64,
    pub matrix_mode: WritingMode,
    pub language: LanguageIdentifier,
    pub shaping_language: rustybuzz::Language,
}

pub(crate) struct FlowBox {
    pub tree: BoxNode,
    pub glyphs: Vec<Glyph>,
    before: f64,
    after: f64,
    inline_margin: f64,
}

impl FlowBox {
    fn new(tree: BoxNode, style: Style, parent_mode: WritingMode) -> Self {
        let (block_margin, inline_margin) = if style.mode == parent_mode {
            (style.margin_block, style.margin_inline)
        } else {
            (style.margin_inline, style.margin_block)
        };
        Self {
            tree,
            glyphs: Vec::new(),
            before: block_margin,
            after: block_margin,
            inline_margin,
        }
    }

    fn translate(&mut self, x: f64, y: f64) {
        translate_tree(&mut self.tree, x, y);
        for glyph in &mut self.glyphs {
            glyph.x += x;
            glyph.y += y;
        }
    }
}

impl Context<'_> {
    pub(crate) fn layout(
        &self,
        element: ElementRef<'_>,
        path: String,
        parent: Style,
        available: f64,
    ) -> Result<FlowBox, String> {
        let tag = element.value().name();
        if tag == "head" {
            return Ok(FlowBox::new(
                hidden_tree(element, path),
                parent,
                parent.mode,
            ));
        }
        let style = self
            .styles
            .resolve(element, parent, self.font_size, self.matrix_mode)?;
        let orthogonal = style.mode != parent.mode;
        let inline = style.inline_size.unwrap_or_else(|| {
            (if orthogonal {
                self.viewport_height
            } else {
                available
            } - 2.0 * style.margin_inline)
                .max(0.0)
        });
        let mut box_layout = FlowBox::new(node(element, path), style, parent.mode);
        match tag {
            "p" => self.paragraph(element, style, inline, &mut box_layout)?,
            "html" | "body" | "div" | "section" => {
                let collapse_children = tag != "html" && !orthogonal;
                self.blocks(
                    element,
                    style,
                    inline,
                    collapse_children,
                    orthogonal,
                    &mut box_layout,
                )?;
            }
            _ => return Err(format!("暂不支持的块元素：<{tag}>")),
        }
        Ok(box_layout)
    }

    fn blocks(
        &self,
        element: ElementRef<'_>,
        style: Style,
        inline: f64,
        collapse: bool,
        shrink_inline: bool,
        result: &mut FlowBox,
    ) -> Result<(), String> {
        let mut elements = Vec::new();
        let mut extent = 0.0;
        let mut trailing_margin = 0.0_f64;
        let mut intrinsic_inline = 0.0_f64;
        for (index, child) in element.children().enumerate() {
            if let Some(child) = ElementRef::wrap(child) {
                let path = child_path(&result.tree.path, elements.len());
                let layout = self.layout(child, path, style, inline)?;
                let hidden = child.value().name() == "head";
                if !hidden {
                    if collapse && elements.is_empty() {
                        result.before = result.before.max(layout.before);
                    } else {
                        extent += trailing_margin.max(layout.before);
                    }
                    trailing_margin = layout.after;
                    intrinsic_inline = intrinsic_inline.max(
                        inline_size(layout.tree.rect, style.mode) + 2.0 * layout.inline_margin,
                    );
                }
                let block_size = block_size(layout.tree.rect, style.mode);
                elements.push((layout, extent, hidden));
                extent += block_size;
            } else if let Node::Text(text) = child.value() {
                if !text.trim().is_empty() {
                    return Err("块元素中的行内文本需要放在段落内".into());
                }
                result.tree.texts.push(text_run(index, text));
            }
        }

        if collapse {
            result.after = result.after.max(trailing_margin);
        } else {
            extent += trailing_margin;
        }
        let inline = if shrink_inline && style.inline_size.is_none() {
            intrinsic_inline
        } else {
            inline
        };
        result.tree.rect = logical_rect(style.mode, extent, 0.0, 0.0, inline, extent);
        for (mut child, block_start, hidden) in elements {
            if !hidden {
                let position = logical_rect(
                    style.mode,
                    extent,
                    child.inline_margin,
                    block_start,
                    0.0,
                    block_size(child.tree.rect, style.mode),
                );
                child.translate(position.x, position.y);
            }
            result.tree.children.push(child.tree);
            result.glyphs.extend(child.glyphs);
        }
        Ok(())
    }

    fn paragraph(
        &self,
        element: ElementRef<'_>,
        style: Style,
        inline: f64,
        result: &mut FlowBox,
    ) -> Result<(), String> {
        if !style.font_locked {
            return Err("段落未选用简体中文锁定字体".into());
        }

        let breaker = LineBreaker::new(&self.language, style.line_break);
        let mut lines = Paragraph {
            style,
            text_runs: Vec::new(),
            breaks: Vec::new(),
            line_count: 0,
            last_advance: 0.0,
        };
        let mut needs_break = false;
        for (index, child) in element.children().enumerate() {
            match child.value() {
                Node::Text(text) => {
                    if needs_break || text.contains(char::is_whitespace) {
                        return Err("暂不支持段落中的折叠空白或跨节点整形".into());
                    }
                    let run = self.wrap_run(text, index, inline, &breaker, &mut lines)?;
                    lines.text_runs.push(run);
                    needs_break = true;
                }
                Node::Element(tag) if tag.name() == "br" && needs_break => {
                    let path = child_path(&result.tree.path, lines.breaks.len());
                    let child_node = node(ElementRef::wrap(child).expect("元素节点"), path);
                    lines
                        .breaks
                        .push((child_node, lines.line_count - 1, lines.last_advance));
                    needs_break = false;
                }
                Node::Comment(_) => {}
                _ => return Err("段落内目前只支持文本和行间的 <br>".into()),
            }
        }
        let extent = lines.line_count as f64 * self.line_height;
        result.tree.rect = logical_rect(style.mode, extent, 0.0, 0.0, inline, extent);
        for (mut run, positions) in lines.text_runs {
            for (cluster, position) in run.clusters.iter_mut().zip(positions) {
                let rect = self.character_rect(style.mode, extent, &position);
                let (x, y) = match style.mode {
                    WritingMode::Horizontal => (rect.x, rect.y + self.font.ascent),
                    WritingMode::VerticalRl => (rect.x + rect.width / 2.0, rect.y),
                };
                cluster.rects.push(rect);
                result
                    .glyphs
                    .extend(position.glyphs.into_iter().map(|glyph| Glyph {
                        x: glyph.x + x,
                        y: glyph.y + y,
                        ..glyph
                    }));
            }
            result.tree.texts.push(run);
        }
        for (mut child, line, inline) in lines.breaks {
            child.rect = self.character_rect(
                style.mode,
                extent,
                &Position {
                    line,
                    inline,
                    advance: 0.0,
                    glyphs: Vec::new(),
                },
            );
            result.tree.children.push(child);
        }
        Ok(())
    }

    fn wrap_run(
        &self,
        text: &str,
        index: usize,
        available: f64,
        breaker: &LineBreaker,
        paragraph: &mut Paragraph,
    ) -> Result<(TextRun, Vec<Position>), String> {
        let run = text_run(index, text);
        let mut measured = Vec::new();
        let mut cumulative = vec![0_u32; text.len() + 1];
        let mut start = 0;
        let mut width = 0_u32;
        let mode = paragraph.style.mode;
        let shaped = self.font.shape(text, &self.shaping_language, mode)?;
        if shaped.len() != run.clusters.len() {
            return Err("暂不支持跨字素簇连字或重排".into());
        }
        for (cluster, shaped) in run.clusters.iter().zip(shaped) {
            if shaped.start != start {
                return Err("整形结果和字素簇边界不一致".into());
            }
            let end = start + cluster.text.len();
            cumulative[start..end].fill(width);
            measured.push((start, shaped.advance, shaped.glyphs));
            start = end;
            width = width.checked_add(shaped.advance).ok_or("段落太长")?;
        }
        cumulative[text.len()] = width;
        let ranges = if paragraph.style.nowrap {
            std::iter::once(0..text.len()).collect()
        } else {
            breaker.wrap_paragraph(text, to_units(available), |range| {
                cumulative[range.end] - cumulative[range.start]
            })
        };
        let mut measured = measured.into_iter().peekable();
        let mut positions = Vec::new();
        for range in ranges {
            let mut inline = 0.0;
            while measured
                .peek()
                .is_some_and(|(start, _, _)| *start < range.end)
            {
                let (_, advance, glyphs) = measured.next().expect("已检查字素簇");
                let advance = to_pixels(advance);
                positions.push(Position {
                    line: paragraph.line_count,
                    inline,
                    advance,
                    glyphs,
                });
                inline += advance;
            }
            paragraph.last_advance = inline;
            paragraph.line_count += 1;
        }
        Ok((run, positions))
    }

    fn character_rect(&self, mode: WritingMode, extent: f64, position: &Position) -> Rect {
        let leading = ((self.line_height - self.font.height) / 2.0).floor();
        let block = position.line as f64 * self.line_height + leading;
        logical_rect(
            mode,
            extent,
            position.inline,
            block,
            position.advance,
            self.font.height,
        )
    }
}

struct Paragraph {
    style: Style,
    text_runs: Vec<(TextRun, Vec<Position>)>,
    breaks: Vec<(BoxNode, usize, f64)>,
    line_count: usize,
    last_advance: f64,
}

struct Position {
    line: usize,
    inline: f64,
    advance: f64,
    glyphs: Vec<Glyph>,
}

fn logical_rect(
    mode: WritingMode,
    total_block: f64,
    inline: f64,
    block: f64,
    inline_size: f64,
    block_size: f64,
) -> Rect {
    match mode {
        WritingMode::Horizontal => Rect {
            x: inline,
            y: block,
            width: inline_size,
            height: block_size,
        },
        WritingMode::VerticalRl => Rect {
            x: total_block - block - block_size,
            y: inline,
            width: block_size,
            height: inline_size,
        },
    }
}

fn inline_size(rect: Rect, mode: WritingMode) -> f64 {
    match mode {
        WritingMode::Horizontal => rect.width,
        WritingMode::VerticalRl => rect.height,
    }
}

fn block_size(rect: Rect, mode: WritingMode) -> f64 {
    match mode {
        WritingMode::Horizontal => rect.height,
        WritingMode::VerticalRl => rect.width,
    }
}

fn node(element: ElementRef<'_>, path: String) -> BoxNode {
    BoxNode {
        tag: element.value().name().into(),
        path,
        rect: Rect {
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
        },
        texts: Vec::new(),
        children: Vec::new(),
    }
}

fn child_path(parent: &str, index: usize) -> String {
    if parent.is_empty() {
        index.to_string()
    } else {
        format!("{parent}/{index}")
    }
}

fn hidden_tree(element: ElementRef<'_>, path: String) -> BoxNode {
    let mut result = node(element, path);
    result.children = element
        .child_elements()
        .enumerate()
        .map(|(index, child)| hidden_tree(child, child_path(&result.path, index)))
        .collect();
    result
}

fn text_run(index: usize, text: &str) -> TextRun {
    let segmenter = GraphemeClusterSegmenter::new();
    let mut start = 0;
    let mut utf16 = 0;
    let clusters = segmenter
        .segment_str(text)
        .skip(1)
        .map(|end| {
            let value = &text[start..end];
            let cluster = Cluster {
                text: value.into(),
                offset: utf16,
                rects: Vec::new(),
            };
            utf16 += value.encode_utf16().count() as u32;
            start = end;
            cluster
        })
        .collect();
    TextRun {
        node_index: index as u32,
        clusters,
    }
}

fn translate_tree(node: &mut BoxNode, x: f64, y: f64) {
    if node.tag != "head" {
        node.rect.x += x;
        node.rect.y += y;
        for cluster in node.texts.iter_mut().flat_map(|run| &mut run.clusters) {
            for rect in &mut cluster.rects {
                rect.x += x;
                rect.y += y;
            }
        }
        for child in &mut node.children {
            translate_tree(child, x, y);
        }
    }
}
