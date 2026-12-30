//! 离线包的交互子文档。每页共享一个脚本工作线程。资源配额按存活文档计，另对每条宿主命令
//! 内的导航设同样的上限。执行步预算在整个会话内累计。
use crate::{Error, Resources};
use fl_engine::{
    dom::{DomTree, ParsedDocument},
    local_resource::ResourceRoot,
    script_layout::EngineLayout,
    style::unsupported,
    subframe::{frame_source, FrameSource, Sandbox, SubframeDoc},
};
use fl_script::{
    settle_frames, FrameElement, FrameSet, OriginPolicy, ScriptConfig, ScriptSession, SharedClock,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

const MAX_BYTES: usize = 4 * 1024 * 1024;
/// 整页同时存在的子框架数，也是一条宿主命令内的导航次数上限。
const MAX_CHILDREN: usize = 16;
const MAX_DEPTH: usize = 6;
const MAX_SCRIPTS: usize = 32;

#[derive(Clone, Copy, Default)]
pub(super) struct Cost {
    children: usize,
    html: usize,
    scripts: usize,
    script_bytes: usize,
}

impl Cost {
    fn add(&mut self, other: Self) {
        self.children += other.children;
        self.html += other.html;
        self.scripts += other.scripts;
        self.script_bytes += other.script_bytes;
    }

    fn remove(&mut self, other: Self) {
        self.children -= other.children;
        self.html -= other.html;
        self.scripts -= other.scripts;
        self.script_bytes -= other.script_bytes;
    }
}

/// `live` 是仍存活的文档合计，主文档与预载一直计入，子文档卸载时退还。`task` 是当前宿主命令
/// 已消耗的合计，卸载不退还，防止一条命令内无限导航。两者受同一组上限约束。
#[derive(Default)]
pub(super) struct Budget {
    live: Cost,
    task: Cost,
}

impl Budget {
    fn charge(&mut self, cost: Cost) -> bool {
        self.live.add(cost);
        self.task.add(cost);
        [self.live, self.task].iter().all(|used| {
            used.children <= MAX_CHILDREN
                && used.html <= MAX_BYTES
                && used.scripts <= MAX_SCRIPTS
                && used.script_bytes <= MAX_BYTES
        })
    }

    fn html_left(&self) -> usize {
        MAX_BYTES.saturating_sub(self.live.html.max(self.task.html))
    }

    pub(super) fn sources(
        &mut self,
        root: &ResourceRoot,
        dir: &Path,
        html: &str,
        preloads: &[String],
    ) -> Result<(BTreeMap<String, String>, Cost), Error> {
        if preloads.len() > MAX_SCRIPTS {
            return Err(Error::InvalidRequest);
        }
        let dom = DomTree::parse_document(html).dom;
        let declared = dom
            .nodes
            .iter()
            .filter(|n| dom.tag_name(n.id) == Some("script"))
            .filter_map(|n| dom.attr(n.id, "src"));
        let mut seen = BTreeSet::new();
        let requested: Vec<_> = declared
            .chain(preloads.iter().map(String::as_str))
            .filter(|src| seen.insert(*src))
            .take(MAX_SCRIPTS + 1)
            .collect();
        let mut cost = Cost {
            scripts: requested.len(),
            ..Cost::default()
        };
        if !self.charge(cost) {
            return Err(Error::InvalidRequest);
        }
        let mut sources = BTreeMap::new();
        for src in requested {
            // 只有包端点可启用交互。沿用单项传输上限，另行检查整页总量。
            // 若用余量作为单项限额，提供方返回 None 会把合计超限误判为缺失，
            // 还可能让拒绝超限字节的桌面管道断开，丢失此前的有效帧。
            if let Some(bytes) = root.media(crate::ResourceKind::Script, dir, src) {
                let read = Cost {
                    script_bytes: bytes.len(),
                    ..Cost::default()
                };
                if !self.charge(read) {
                    return Err(Error::InvalidRequest);
                }
                cost.add(read);
                // 无效编码照样扣费，执行时仍按缺失脚本处理。
                if let Ok(code) = String::from_utf8(bytes) {
                    sources.insert(src.to_owned(), code);
                }
            }
        }
        Ok((sources, cost))
    }
}

struct Child {
    revision: u64,
    // None 表示来源不可用，不在每个计时器回调后重试读取。
    context: Option<usize>,
}

struct Context {
    js: ScriptSession,
    clock: SharedClock,
    shared: bool,
    sandbox: Sandbox,
    dir: PathBuf,
    srcdoc: bool,
    depth: usize,
    ancestors: Vec<PathBuf>,
    // 按 iframe 元素句柄登记最近一次导航。
    children: BTreeMap<u64, Child>,
    cost: Cost,
    // 由已发布快照的树序映回稳定上下文，隐藏和不可加载的框架仍占序号。
    published: Vec<Option<usize>>,
}

pub(super) struct Page {
    // 编号只增不减，已卸载文档的编号不会指向别的文档。
    contexts: BTreeMap<usize, Context>,
    next: usize,
    shared: Vec<usize>,
    // 已卸载的文档到下一条命令开始才释放，结算途中的框架序号保持不变。
    retired: Vec<usize>,
    root: ResourceRoot,
    dpr: f64,
    enabled: bool,
    // 仅单窗口比较，快照仍受 MAX_BYTES 限制。页面各窗口可独立导航，不能只比较父 DOM。
    published_content: Option<ScriptInput>,
    realtime: bool,
    budget: Budget,
    layout: Option<std::sync::Arc<EngineLayout>>,
}

/// 完整 HTML 是带脚本选项的解析器的唯一输入。平移校验和当前版面共用
/// 同一份冻结快照，只有平移校验能排除视口属性。
#[derive(Clone)]
pub(super) struct ScriptInput(std::sync::Arc<fl_script::dom::SerializedDocument>);

impl ScriptInput {
    pub(super) fn parse(&self) -> ParsedDocument {
        DomTree::parse_document_scripting(self.0.html(), true)
    }

    pub(super) fn len(&self) -> usize {
        self.0.html().len()
    }
}

impl PartialEq for ScriptInput {
    fn eq(&self, other: &Self) -> bool {
        self.0.html() == other.0.html()
    }
}

/// 借用本次脚本会话直至提交，不允许在检查滚动和解析之间再次派发事件。
pub(super) struct Publication<'a> {
    page: &'a mut Page,
    source: fl_script::dom::SerializedDocument,
    remaining: usize,
}

impl Publication<'_> {
    pub(super) fn matches_scroll(&self, to: [f64; 2]) -> bool {
        self.page
            .published_content
            .as_ref()
            .is_some_and(|old| self.source.is_scroll_of_snapshot(&old.0, to))
    }

    pub(super) fn freeze(self, root: &mut Resources) -> Result<ScriptInput, Error> {
        let Self {
            page,
            source,
            mut remaining,
        } = self;
        root.frames = if page.enabled {
            Some(page.children(0, &mut remaining)?)
        } else {
            None
        };
        root.frame_access = page.access(0);
        let input = ScriptInput(std::sync::Arc::new(source));
        page.published_content = (!page.enabled).then(|| input.clone());
        Ok(input)
    }
}

impl Page {
    pub(super) fn new(
        html: &str,
        mut config: ScriptConfig,
        resources: &Resources,
        key: Option<PathBuf>,
        budget: Budget,
    ) -> Result<Self, String> {
        let enabled = key.is_some();
        let clock = SharedClock::new(config.random_seed);
        if enabled {
            config.host_driven = true;
            config.clock = Some(clock.clone());
        }
        let dpr = config.device_pixel_ratio;
        let realtime = config.realtime;
        let js = ScriptSession::new(html, config)?;
        Ok(Self {
            contexts: BTreeMap::from([(
                0,
                Context {
                    js,
                    clock,
                    shared: true,
                    sandbox: Sandbox::NONE,
                    dir: resources.dir.clone(),
                    srcdoc: false,
                    depth: 0,
                    ancestors: key.into_iter().collect(),
                    published: Vec::new(),
                    children: Default::default(),
                    cost: Cost::default(),
                },
            )]),
            next: 1,
            shared: vec![0],
            retired: Vec::new(),
            root: resources.source.clone(),
            dpr,
            enabled,
            published_content: None,
            realtime,
            budget,
            layout: None,
        })
    }

    /// 整页只持有一份临时资源权限。根与同源子文档每次命令都换用新提供者，
    /// 不给不透明源脚本读取宿主包中字体、图片等资源的机会。
    pub(super) fn sync_layout(&mut self, layout: EngineLayout, dpr: f64) -> Result<(), String> {
        let layout = std::sync::Arc::new(layout);
        self.dpr = dpr;
        self.main().sync_layout(layout.clone(), dpr)?;
        for &index in self.shared.iter().skip(1) {
            let context = self.contexts.get_mut(&index).ok_or("子文档已卸载")?;
            let child = layout
                .package_child(context.dir.clone(), context.srcdoc)
                .ok_or("无效的子文档资源")?;
            context.js.sync_layout(std::sync::Arc::new(child), dpr)?;
        }
        self.layout = Some(layout);
        Ok(())
    }

    pub(super) fn main(&mut self) -> &mut ScriptSession {
        self.window(0)
    }

    /// 一条宿主命令开始。释放上一条命令卸载的文档，重新计当前命令的配额。
    pub(super) fn begin(&mut self) -> Result<(), String> {
        self.budget.task = Cost::default();
        for id in std::mem::take(&mut self.retired) {
            if let Some(context) = self.contexts.remove(&id) {
                self.shared.retain(|&n| n != id);
                context.js.close_frame()?;
            }
        }
        Ok(())
    }

    /// 卸载一个子文档及其全部后代，退还存活配额。
    fn retire(&mut self, id: usize) {
        let mut pending = vec![id];
        while let Some(id) = pending.pop() {
            let Some(context) = self.contexts.get_mut(&id) else {
                continue;
            };
            let cost = std::mem::take(&mut context.cost);
            let children = std::mem::take(&mut context.children);
            self.budget.live.remove(cost);
            self.budget.live.children -= children.len();
            pending.extend(children.into_values().filter_map(|child| child.context));
            self.retired.push(id);
        }
    }

    fn unload(&mut self, i: usize, handle: u64) {
        let old = self
            .contexts
            .get_mut(&i)
            .and_then(|parent| parent.children.remove(&handle));
        if let Some(old) = old {
            self.budget.live.children -= 1;
            if let Some(id) = old.context {
                self.retire(id);
            }
        }
    }

    pub(super) fn target(&self, route: &[usize]) -> Option<usize> {
        let mut i = 0;
        for &ordinal in route {
            i = (*self.contexts.get(&i)?.published.get(ordinal)?)?;
            let context = self.contexts.get(&i)?;
            if !context.shared || !context.sandbox.scripts {
                return None;
            }
        }
        Some(i)
    }
    pub(super) fn window(&mut self, i: usize) -> &mut ScriptSession {
        &mut self.contexts.get_mut(&i).expect("只使用存活的上下文").js
    }

    pub(super) fn load(&mut self) -> Result<(), String> {
        self.load_context(0)?;
        self.finish()
    }

    fn load_context(&mut self, i: usize) -> Result<(), String> {
        let report = self.window(i).run_document_scripts()?;
        unsupported::script_report(&report);
        if self.enabled {
            self.load_children(i)?;
            self.window(i).fire_load()?;
            self.load_children(i)?;
        }
        Ok(())
    }

    /// 卸载元素已移除或已请求新导航的子文档，返回元素当前的导航。
    fn unload_stale(&mut self, i: usize) -> Result<Vec<(FrameElement, u64)>, String> {
        let frames = self.window(i).frame_navigations()?;
        let stale: Vec<_> = self.contexts[&i]
            .children
            .iter()
            .filter(|(handle, child)| {
                frames
                    .iter()
                    .all(|(e, revision)| e.handle != **handle || *revision != child.revision)
            })
            .map(|(handle, _)| *handle)
            .collect();
        for handle in stale {
            self.unload(i, handle);
        }
        Ok(frames)
    }

    fn live_contexts(&self) -> Vec<usize> {
        self.contexts
            .keys()
            .copied()
            .filter(|i| !self.retired.contains(i))
            .collect()
    }

    fn load_children(&mut self, i: usize) -> Result<(), String> {
        loop {
            let frames = self.unload_stale(i)?;
            let parent = &self.contexts[&i];
            let next = frames.into_iter().find(|(element, revision)| {
                parent
                    .children
                    .get(&element.handle)
                    .is_none_or(|child| child.revision != *revision)
            });
            let depth = parent.depth;
            let Some((element, revision)) = next else {
                return Ok(());
            };
            let slot = Cost {
                children: 1,
                ..Cost::default()
            };
            if !self.budget.charge(slot) || depth >= MAX_DEPTH {
                return Err("子文档数量或深度超限".into());
            }
            let child = self.open(i, &element)?;
            if let Some(parent) = self.contexts.get_mut(&i) {
                parent.children.insert(
                    element.handle,
                    Child {
                        revision,
                        context: child,
                    },
                );
            }
            if let Some(child) = child {
                self.load_context(child)?;
                self.window(i)
                    .dispatch_frame_load(element.handle, revision)?;
            } else {
                self.window(i).commit_empty_frame(element.handle)?;
            }
        }
    }

    fn open(&mut self, i: usize, element: &FrameElement) -> Result<Option<usize>, String> {
        let parent = &self.contexts[&i];
        let sandbox = Sandbox::parse(element.sandbox.as_deref()).within(parent.sandbox);
        let mut dir = parent.dir.clone();
        let mut ancestors = parent.ancestors.clone();
        let (html, srcdoc, origin) =
            match frame_source(element.srcdoc.as_deref(), element.src.as_deref(), &dir) {
                FrameSource::Unavailable => return Ok(None),
                FrameSource::Blank => (String::new(), false, OriginPolicy::Inherit),
                FrameSource::Srcdoc(html) => (html, true, OriginPolicy::Inherit),
                FrameSource::Data(html) => (html, false, OriginPolicy::Opaque),
                FrameSource::File(path) => {
                    let Some((key, html)) =
                        self.root
                            .package_frame(&path, self.budget.html_left() as u64, &ancestors)
                    else {
                        return Ok(None);
                    };
                    dir = key.parent().ok_or("无效包路径")?.to_owned();
                    ancestors.push(key);
                    (html, false, OriginPolicy::File)
                }
            };
        let mut cost = Cost {
            html: html.len(),
            ..Cost::default()
        };
        if !self.budget.charge(cost) {
            return Err("子文档总大小超限".into());
        }
        let origin = if sandbox.same_origin {
            origin
        } else {
            OriginPolicy::Opaque
        };
        let shared = parent.shared && !matches!(origin, OriginPolicy::Opaque);
        let clock = if !shared && parent.shared {
            SharedClock::new(ScriptConfig::default().random_seed)
        } else {
            parent.clock.clone()
        };
        let depth = parent.depth + 1;
        // 每次导航只读取本子文档声明的脚本，既不继承主文档的预载和动作权限，也不读磁盘。
        let sources = if shared && sandbox.scripts {
            let (sources, read) = self
                .budget
                .sources(&self.root, &dir, &html, &[])
                .map_err(|_| "子文档外链脚本超限")?;
            cost.add(read);
            sources
        } else {
            BTreeMap::new()
        };
        let provider = self
            .layout
            .as_ref()
            .filter(|_| shared)
            .and_then(|layout| layout.package_child(dir.clone(), srcdoc))
            .map(|child| {
                std::sync::Arc::new(child) as std::sync::Arc<dyn fl_script::LayoutProvider>
            });
        let config = ScriptConfig {
            live_viewport: provider.is_some(),
            layout_provider: provider,
            device_pixel_ratio: self.dpr,
            clock: Some(clock.clone()),
            host_driven: true,
            scripting: sandbox.scripts,
            realtime: shared && self.realtime,
            script_sources: Some(sources),
            ..ScriptConfig::default()
        };
        let js = self
            .window(i)
            .open_frame(element.handle, &html, config, origin)?;
        let child = self.next;
        self.next += 1;
        self.contexts.insert(
            child,
            Context {
                js,
                clock,
                shared,
                sandbox,
                dir,
                srcdoc,
                depth,
                ancestors,
                published: Vec::new(),
                children: Default::default(),
                cost,
            },
        );
        if shared {
            self.shared.push(child);
        }
        Ok(Some(child))
    }

    fn discover(&mut self) -> Result<(), String> {
        loop {
            let before = self.next;
            // 先退还整页已卸载文档的配额再计入新导航，跨父文档移动子框架不会短暂超限。
            for i in self.live_contexts() {
                if !self.retired.contains(&i) {
                    self.unload_stale(i)?;
                }
            }
            for i in self.live_contexts() {
                if !self.retired.contains(&i) {
                    self.load_children(i)?;
                }
            }
            if before == self.next {
                return Ok(());
            }
        }
    }

    pub(super) fn advance(&mut self, elapsed: u64) -> Result<Option<u64>, String> {
        if !self.enabled {
            return self.main().advance_frame(elapsed);
        }
        self.discover()?;
        let clock = self.contexts[&0].clock.clone();
        fl_script::advance_frames(self, &clock, &ScriptConfig::default(), elapsed)
    }

    pub(super) fn finish(&mut self) -> Result<(), String> {
        if self.enabled {
            self.discover()?;
            if !self.realtime {
                let clock = self.contexts[&0].clock.clone();
                settle_frames(self, &clock, &ScriptConfig::default())?;
            }
        }
        let mut errors = 0;
        for context in self.contexts.values_mut() {
            errors += context.js.take_script_errors()?.len();
        }
        unsupported::script_errors(errors);
        if errors > 0 {
            return Err("页面脚本失败".into());
        }
        Ok(())
    }

    /// 页面主动上报的 error 和失败断言可能来自已经捕获的异常。
    /// 只向宿主汇总次数，和导致脚本失败的未捕获异常分列。
    pub(super) fn take_console_errors(&mut self) -> Result<usize, Error> {
        let mut count = 0usize;
        for context in self.contexts.values_mut() {
            let report = context
                .js
                .take_console_report()
                .map_err(super::interactive::failed)?;
            for level in ["error", "assert"] {
                count =
                    count.saturating_add(report.messages.get(level).copied().unwrap_or_default());
            }
        }
        Ok(count)
    }

    pub(super) fn can_project(&self) -> bool {
        self.published_content.is_some()
    }

    /// 先冻结主文档。检查滚动和建立新布局都消费同一份动画采样，不会重跑脚本。
    pub(super) fn capture(&mut self) -> Result<Publication<'_>, Error> {
        let source = self
            .main()
            .serialize_snapshot()
            .map_err(super::interactive::failed)?;
        let remaining = MAX_BYTES
            .checked_sub(source.html().len())
            .ok_or(Error::InvalidRequest)?;
        Ok(Publication {
            page: self,
            source,
            remaining,
        })
    }

    fn access(&self, i: usize) -> crate::semantics::FrameAccess {
        let mut access = crate::semantics::FrameAccess::default();
        for (ordinal, child) in self.contexts[&i].published.iter().enumerate() {
            if let Some(index) = child.filter(|&n| self.contexts[&n].shared) {
                access.0.insert(ordinal, self.access(index));
            }
        }
        access
    }

    fn serialize(&mut self, i: usize, left: &mut usize) -> Result<String, Error> {
        let html = self
            .window(i)
            .serialize_html()
            .map_err(super::interactive::failed)?;
        *left = left.checked_sub(html.len()).ok_or(Error::InvalidRequest)?;
        Ok(html)
    }

    fn children(&mut self, i: usize, left: &mut usize) -> Result<Vec<Option<SubframeDoc>>, Error> {
        let mut frames = Vec::new();
        let mut published = Vec::new();
        for (element, revision) in self
            .window(i)
            .frame_navigations()
            .map_err(super::interactive::failed)?
        {
            let child = self.contexts[&i]
                .children
                .get(&element.handle)
                .filter(|child| child.revision == revision)
                .and_then(|child| child.context);
            published.push(child);
            let Some(child) = child else {
                frames.push(None);
                continue;
            };
            frames.push(Some(SubframeDoc {
                html: self.serialize(child, left)?,
                base_dir: self.contexts[&child].dir.clone(),
                srcdoc: self.contexts[&child].srcdoc,
                scripting: self.contexts[&child].sandbox.scripts,
                children: self.children(child, left)?,
            }));
        }
        if let Some(context) = self.contexts.get_mut(&i) {
            context.published = published;
        }
        Ok(frames)
    }
}

impl FrameSet for Page {
    fn len(&self) -> usize {
        self.shared.len()
    }
    fn session(&mut self, index: usize) -> &mut ScriptSession {
        self.window(self.shared[index])
    }
    fn after_task(&mut self, _: usize) -> Result<(), String> {
        self.discover()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 每份 1.5 MiB，依次替换。存活合计从未超过一份，第三份仍因本命令合计超限被拒绝，
    /// 下一条命令重新计。存活文档的份额跨命令保留。
    #[test]
    fn unloading_refunds_live_bytes_but_not_the_current_command() {
        for doc in [
            Cost {
                html: 3 << 19,
                ..Cost::default()
            },
            Cost {
                script_bytes: 3 << 19,
                ..Cost::default()
            },
        ] {
            let mut budget = Budget::default();
            for _ in 0..2 {
                assert!(budget.charge(doc));
                budget.live.remove(doc);
            }
            assert_eq!(budget.html_left(), MAX_BYTES - 2 * doc.html);
            assert!(!budget.charge(doc));

            let mut budget = Budget::default();
            for _ in 0..2 {
                assert!(budget.charge(doc));
                budget.task = Cost::default();
            }
            assert_eq!(budget.html_left(), MAX_BYTES - 2 * doc.html);
            assert!(!budget.charge(doc));
        }
    }
}
