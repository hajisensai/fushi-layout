//! HTML §4.11.1：解析时的同名折叠组与每个元素的 toggle 任务。
//! 动态插入和改名由 web_shim.js 经普通属性入口关闭冲突项，保留 MutationObserver 记录。

use super::{HostInner, NodeId, QueuedTask, ScriptDom, TimerEntry};
use crate::interrupt::Poller;
use std::collections::HashSet;

/// 同一次树遍历登记文档脚本和展开项，避免为没有折叠项的长章节另扫全树。
#[derive(Default)]
pub(super) struct ParsedContent {
    pub(super) scripts: HashSet<NodeId>,
    pub(super) opened: Vec<NodeId>,
}

/// 新解析的文档尚无观察器。每棵树各自保留同名组中首个展开项，返回原先含 open 的节点，
/// 让活动文档按解析顺序排队。模板内容属于独立的惰性树，不向外层文档派发通知。
pub(super) fn normalize_parsed(dom: &mut ScriptDom, root: NodeId) -> ParsedContent {
    let mut roots = vec![root];
    let mut content = ParsedContent::default();
    let mut poll = Poller::new();
    while let Some(tree) = roots.pop() {
        if poll.tick() {
            break;
        }
        let mut names = HashSet::new();
        let mut close = Vec::new();
        dom.walk_descendant_elements(tree, true, &mut |id| match dom.tag_name(id) {
            Some("template") => roots.extend(dom.existing_template_content(id)),
            Some("script") if tree == root => {
                content.scripts.insert(id);
            }
            Some("details") if dom.has_attr(id, "open") => {
                if tree == root {
                    content.opened.push(id);
                }
                if let Some(name) = dom.attr(id, "name").filter(|s| !s.is_empty()) {
                    if !names.insert(name) {
                        close.push(id);
                    }
                }
            }
            _ => {}
        });
        for id in close {
            if poll.tick() {
                break;
            }
            dom.remove_attr(id, "open");
        }
    }
    content
}

impl HostInner {
    /// 同元素再次改变时移除旧任务、保留最早的状态并排到末尾。即使首尾状态相同也须投递。
    pub(super) fn queue_details_toggle(&mut self, id: NodeId, was_open: bool, open: bool) {
        if !self.config.scripting {
            return;
        }
        let target = self.dom.handle_of(id);
        let previous = self
            .pending_toggles
            .remove(&target)
            .and_then(|seq| self.timers.remove(&seq));
        let was_open = match previous.map(|entry| entry.task) {
            Some(QueuedTask::Details { was_open, .. }) => was_open,
            _ => was_open,
        };
        if self.timers.len() >= self.config.max_timers {
            // 属性已生效，仍需完成同组互斥。通过宿主错误通道阻断这一轮验收。
            self.push_error(format!(
                "折叠通知超过待触发任务上限 {}",
                self.config.max_timers
            ));
            return;
        }
        let seq = self.clock.take_seq();
        self.timers.insert(
            seq,
            TimerEntry {
                fire_at_ms: self.clock.now_ms(),
                task: QueuedTask::Details {
                    target,
                    was_open,
                    open,
                },
            },
        );
        self.pending_toggles.insert(target, seq);
    }
}
