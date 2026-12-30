//! 动画级联依赖可匹配的树和按当前条件激活的规则。布局快照还包含滚动偏移，
//! 不能用它判断样式是否变化。这里对有序输入做流式摘要，只留定长结果，
//! 判等与文档大小无关，也不另存一份样式文本。
use super::{CompiledRule, CssRule, NodeId, NodeKind, ScriptDom};
use crate::LayoutProvider;
use std::hash::{BuildHasher, DefaultHasher, Hasher, RandomState};

type Digest = [u64; 2];

/// 两把不同密钥（标准库从同一随机种子派生，彼此相关）的 SipHash 合为 128 位。密钥不离开本进程，页面无法离线构造碰撞。
/// 变长字段都先写长度，相邻字段不能互相借位。
#[derive(Debug, Clone)]
struct Key([DefaultHasher; 2]);

impl Key {
    fn append(&mut self, data: &[u8]) {
        for h in &mut self.0 {
            h.write(data);
        }
    }

    fn digest(&self) -> Digest {
        self.0.each_ref().map(Hasher::finish)
    }

    fn count(&mut self, n: usize) {
        self.append(&n.to_ne_bytes())
    }

    fn text(&mut self, s: &str) {
        self.count(s.len());
        self.append(s.as_bytes())
    }

    fn node(&mut self, dom: &ScriptDom, id: NodeId) {
        let node = &dom.nodes[id];
        // 先序和子节点数共同确定树。元素即使是用同样的标记重建，也需要独立句柄。
        self.count(node.children.len());
        self.append(&node.kind.node_type().to_ne_bytes());
        match &node.kind {
            NodeKind::Element { tag, attrs } => {
                self.append(&dom.handle_of(id).to_ne_bytes());
                self.append(&[u8::from(dom.disabled_styles.contains(&id))]);
                self.text(tag);
                self.count(attrs.len());
                for (k, v) in attrs.iter() {
                    self.text(k);
                    self.text(v);
                }
                // CSSOM 中待替换的简写和拆开的长属性可能序列化成同一个 style。
                if let Some(groups) = dom.inline_groups(id) {
                    self.count(groups.len() + 1);
                    for g in groups {
                        self.count(g.index);
                        self.text(&g.name);
                        self.text(&g.value);
                        self.append(&[u8::from(g.important), u8::from(g.pending)]);
                    }
                } else {
                    self.count(0);
                }
            }
            NodeKind::Text(t) => self.text(t),
            NodeKind::Document | NodeKind::DocumentFragment | NodeKind::Comment(_) => {}
        }
    }

    /// 遍历被中断时没有完整输入，返回 `None`。
    fn tree(mut self, dom: &ScriptDom) -> Option<Self> {
        dom.walk_polled(dom.document, true, &mut |id| {
            self.node(dom, id);
            true
        })
        .ok()?;
        Some(self)
    }

    fn rules(&mut self, rules: &[CssRule]) {
        for rule in rules {
            self.text(&rule.selector);
            self.count(rule.decls.len());
            for (name, value, important) in &rule.decls {
                self.text(name);
                self.text(value);
                self.append(&[u8::from(*important)]);
            }
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Inputs {
    seeds: [RandomState; 2],
    /// 仅树的摘要，以及树加激活规则的摘要。
    saved: Option<(Digest, Digest)>,
    recheck: bool,
}

impl Inputs {
    pub(crate) fn invalidate_conditions(&mut self, sampling: bool) {
        // 中断已有过渡时，实际插值还依赖新的布局环境，仍要逐项取样。
        if sampling {
            self.saved = None;
        }
        self.recheck = true;
    }

    pub(crate) fn changed(
        &mut self,
        dom: &ScriptDom,
        provider: Option<&dyn LayoutProvider>,
    ) -> Option<Vec<CompiledRule>> {
        let tree = Key(self.seeds.each_ref().map(BuildHasher::build_hasher)).tree(dom);
        let recheck = std::mem::take(&mut self.recheck);
        if let (false, Some((last, _)), Some(now)) = (recheck, &self.saved, &tree) {
            if *last == now.digest() {
                return None;
            }
        }

        // 用同一遍解析判断 style[media]、嵌套 @media 和 @supports。
        // 条件相同才允许跳过级联，变化时把本次规则直接交给选择器编译器。
        let raw = dom.collect_inline_css_rules(provider);
        let key = tree.map(|mut key| {
            let nodes = key.digest();
            key.rules(&raw);
            (nodes, key.digest())
        });
        if key.is_some() && self.saved == key {
            return None;
        }
        self.saved = key;
        Some(ScriptDom::compile_rules(raw))
    }
}
