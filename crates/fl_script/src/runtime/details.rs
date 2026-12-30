//! HTML §4.11.1：解析时的同名折叠组与每个元素的 toggle 任务。
//! 动态插入和改名由 web_shim.js 经普通属性入口关闭冲突项，保留 MutationObserver 记录。

use super::{Allowed, DueTask, HostInner, NodeHandle, NodeId, ScriptDom, TaskKind};
use crate::interrupt::Poller;
use std::collections::{BTreeMap, HashMap, HashSet};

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

/// 折叠通知的来源，决定它受哪一种上限约束。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ToggleOrigin {
    /// 初始文档的解析器产生，条数受文档节点数约束。
    Parsed,
    /// 脚本或用户交互产生，待投递条数受 `max_timers` 约束，但不占用定时器的名额。
    Script,
    /// 另一条折叠通知的回调产生。互相触发的回调没有终点，每次结算另有投递上限。
    Chained,
}

#[derive(Debug, Clone)]
pub(super) struct DetailsTask {
    pub(super) target: NodeHandle,
    pub(super) was_open: bool,
    pub(super) open: bool,
    /// 排队时刻。时钟不后退，因此同一来源内按序号即按到期时刻排列。
    at: u64,
}

/// 待投递的折叠通知。与页面定时器分开存放和计数，只共用时钟的排队序号来确定先后。
#[derive(Debug, Default)]
pub(super) struct ToggleQueue {
    lanes: [BTreeMap<u64, DetailsTask>; 3],
    /// 每个 details 最多有一条，键含节点代际。
    pending: HashMap<NodeHandle, (ToggleOrigin, u64)>,
}

impl ToggleQueue {
    fn lane(&mut self, origin: ToggleOrigin) -> &mut BTreeMap<u64, DetailsTask> {
        &mut self.lanes[origin as usize]
    }

    fn remove(&mut self, target: NodeHandle) -> Option<(ToggleOrigin, DetailsTask)> {
        let (origin, seq) = self.pending.remove(&target)?;
        self.lane(origin).remove(&seq).map(|task| (origin, task))
    }

    /// 由脚本产生、尚未投递的条数。
    fn scripted(&self) -> usize {
        self.lanes[ToggleOrigin::Script as usize].len()
            + self.lanes[ToggleOrigin::Chained as usize].len()
    }

    /// 取出将要投递的一条。先清掉登记，回调中再次切换会另起一轮。
    pub(super) fn take(&mut self, seq: u64) -> Option<DetailsTask> {
        let task = self.lanes.iter_mut().find_map(|lane| lane.remove(&seq))?;
        self.pending.remove(&task.target);
        Some(task)
    }

    /// 到期时刻不晚于 `deadline` 的最早一条，只看 `allowed` 的来源。
    fn earliest(&self, deadline: u64, allowed: Allowed) -> Option<DueTask> {
        let head = |origin: ToggleOrigin| {
            let (&seq, task) = self.lanes[origin as usize].first_key_value()?;
            Some(DueTask {
                at: task.at,
                seq,
                kind: TaskKind::Toggle {
                    chained: origin == ToggleOrigin::Chained,
                    observed: true,
                },
            })
        };
        [
            head(ToggleOrigin::Parsed).filter(|_| allowed.toggles),
            head(ToggleOrigin::Script).filter(|_| allowed.toggles),
            head(ToggleOrigin::Chained).filter(|_| allowed.chained),
        ]
        .into_iter()
        .flatten()
        .filter(|task| task.at <= deadline)
        .min_by_key(|task| (task.at, task.seq))
    }

    fn target(&self, seq: u64) -> Option<NodeHandle> {
        self.lanes
            .iter()
            .find_map(|lane| lane.get(&seq))
            .map(|task| task.target)
    }

    pub(super) fn clear(&mut self) {
        self.lanes.iter_mut().for_each(BTreeMap::clear);
        self.pending.clear();
    }
}

impl HostInner {
    /// 最早的一条折叠通知，并标出是否有监听器会收到它。
    pub(super) fn earliest_toggle(&self, deadline: u64, allowed: Allowed) -> Option<DueTask> {
        let mut due = self.toggles.earliest(deadline, allowed)?;
        if let TaskKind::Toggle { observed, .. } = &mut due.kind {
            let target = self.toggles.target(due.seq)?;
            *observed = self.toggle_observed(target);
        }
        Some(due)
    }

    /// toggle 不冒泡，内容属性处理器只在目标上触发，其余监听器登记时已通知宿主。没有监听器时
    /// 投递没有可见的结果，不必为静态页面的每个折叠项建立脚本包装对象。
    pub(super) fn toggle_observed(&self, target: NodeHandle) -> bool {
        self.toggle_listeners
            || self
                .dom
                .resolve(target)
                .is_ok_and(|id| self.dom.has_attr(id, "ontoggle"))
    }

    /// 初始文档解析出的展开项，由脚本执行前的文档构建调用。
    pub(super) fn queue_parsed_toggle(&mut self, id: NodeId, open: bool) {
        self.enqueue_toggle(id, false, open, ToggleOrigin::Parsed);
    }

    /// 脚本或用户交互改变了 open。
    pub(super) fn queue_details_toggle(&mut self, id: NodeId, was_open: bool, open: bool) {
        let origin = if self.clock.delivering_toggle() {
            ToggleOrigin::Chained
        } else {
            ToggleOrigin::Script
        };
        self.enqueue_toggle(id, was_open, open, origin);
    }

    /// DOM「克隆单个节点」逐个追加属性，会运行属性变更步骤，因此副本的 open 是从无到有。
    /// 模板内容和 DOMParser 文档没有浏览上下文，其中节点的副本仍属于惰性文档，与解析路径
    /// 一样不排队。`import` 表示副本归入当前文档（`importNode`）。
    pub(super) fn queue_cloned_toggles(&mut self, source: NodeId, copy: NodeId, import: bool) {
        let mut opened = Vec::new();
        self.dom.walk_descendant_elements(copy, true, &mut |id| {
            if self.dom.tag_name(id) == Some("details") && self.dom.has_attr(id, "open") {
                opened.push(id);
            }
        });
        if opened.is_empty() || !import && self.dom.in_inert_tree(source) {
            return;
        }
        let mut poll = Poller::new();
        for id in opened {
            if poll.tick() {
                break;
            }
            self.queue_details_toggle(id, false, true);
        }
    }

    /// 同元素再次改变时移除旧任务、保留最早的状态并排到末尾。即使首尾状态相同也须投递。
    fn enqueue_toggle(&mut self, id: NodeId, was_open: bool, open: bool, origin: ToggleOrigin) {
        if !self.config.scripting {
            return;
        }
        let target = self.dom.handle_of(id);
        // 合并不增加条数，沿用原来的来源，不会因为改动已在排队的元素而受到更严的约束。
        let (origin, was_open) = match self.toggles.remove(target) {
            Some((previous, task)) => (previous, task.was_open),
            None => {
                if origin != ToggleOrigin::Parsed
                    && self.toggles.scripted() >= self.config.max_timers
                {
                    // 属性已生效，仍需完成同组互斥。通过宿主错误通道阻断这一轮验收。
                    self.push_error(format!(
                        "折叠通知超过待触发任务上限 {}",
                        self.config.max_timers
                    ));
                    return;
                }
                (origin, was_open)
            }
        };
        let seq = self.clock.take_seq();
        let task = DetailsTask {
            target,
            was_open,
            open,
            at: self.clock.now_ms(),
        };
        self.toggles.lane(origin).insert(seq, task);
        self.toggles.pending.insert(target, (origin, seq));
    }
}
