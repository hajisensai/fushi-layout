//! 跑真实仓库条目与声明的交互，校验节点状态。几何、像素另交给引擎严格比对。
use fl_script::{ScriptConfig, ScriptSession};

const ENTRY: &str = include_str!("../../../conformance/corpus/dict/mdx/jquery-entry.html");
const JQUERY: &str =
    include_str!("../../../conformance/corpus/dict/mdx/vendor/jquery-3.7.1.min.js");

fn load() -> ScriptSession {
    let cfg = ScriptConfig {
        script_sources: Some([("vendor/jquery-3.7.1.min.js".to_owned(), JQUERY.to_owned())].into()),
        ..Default::default()
    };
    let mut s = ScriptSession::new(ENTRY, cfg).unwrap();
    let report = s.run_document_scripts().unwrap();
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    s
}

#[test]
fn jquery_load_and_steps() {
    for (step, expected) in [
        (0, None),
        (1, None),
        (2, Some("expanded")),
        (3, Some("collapsed")),
    ] {
        let mut s = load();
        s.run_steps(step).unwrap();
        s.with_dom(|dom| {
            let id = |selector| dom.query_selector(dom.document, selector).unwrap().unwrap();
            assert!(dom
                .attr(id("#entry-compass"), "class")
                .unwrap()
                .contains("jq-ready"));
            assert_eq!(dom.attr(id("li"), "data-sense"), Some("1"));
            assert_eq!(
                dom.attr(id("#usage-note"), "data-anim-state"),
                expected,
                "步骤 {step}，样式 {:?}",
                dom.attr(id("#usage-note"), "style")
            );
            assert_eq!(
                dom.computed_style_map(id(".tr")).get("display").unwrap(),
                if step == 0 { "inline" } else { "none" }
            );
        })
        .unwrap();
        assert!(s.host_actions().unwrap().is_empty());
    }
    assert!(load().run_steps(4).is_err());
}

#[test]
fn offline_sources_are_exact_and_bounded() {
    let html = r#"<script src="ok.js"></script><script src="ok.js?v=1"></script><script src="other.js"></script>"#;
    let cfg = ScriptConfig {
        script_sources: Some([("ok.js".to_owned(), "window.loaded = true;".to_owned())].into()),
        ..Default::default()
    };
    let mut s = ScriptSession::new(html, cfg.clone()).unwrap();
    let report = s.run_document_scripts().unwrap();
    assert_eq!(report.errors.len(), 2);
    assert_eq!(s.eval_script("window.loaded").unwrap(), "true");
    let mut s = ScriptSession::new(
        html,
        ScriptConfig {
            max_script_bytes: 1,
            ..cfg
        },
    )
    .unwrap();
    assert_eq!(s.run_document_scripts().unwrap().errors.len(), 3);
}

#[test]
fn steps_are_validated_and_replayed_without_user_activation() {
    let html = r##"<input id='name'><details id='d'></details><a href='entry://x' id='link'>x</a>
    <script type='application/fl-steps'>[{"focus":"#name"},{"set_value":"#name","value":"中文 ' 4"}]</script>
    <script type='application/fl-steps'>[{"toggle_details":"#d"},{"click":"#link"}]</script>
    <script>
    var log=[];
    document.getElementById('name').addEventListener('focus',function(){log.push(document.activeElement.id)});
    document.addEventListener('input',e=>log.push(e.target.value));
    document.addEventListener('change',()=>log.push('changed'));
    document.getElementById('d').addEventListener('toggle',e=>log.push(String(e.target.open)));
    </script>"##;
    let mut s = ScriptSession::new(html, Default::default()).unwrap();
    assert!(s.run_document_scripts().unwrap().errors.is_empty());
    assert_eq!(s.step_count().unwrap(), 4);
    s.run_steps(4).unwrap();
    assert_eq!(
        s.eval_script("log.join(',')").unwrap(),
        "name,中文 ' 4,changed,true"
    );
    assert!(s.take_host_actions().unwrap().is_empty());
    assert!(s.click("#link").unwrap());
    assert_eq!(s.take_host_actions().unwrap().len(), 1);
}

#[test]
fn individual_steps_keep_the_loaded_plan_but_find_targets_in_the_live_dom() {
    let html = r##"<div id="start"></div><div id="later"></div>
    <script id="plan" type="application/fl-steps">[{"click":"#start"},{"click":"#next"}]</script>
    <script>
    window.hits = 0;
    document.getElementById('start').addEventListener('click', () => {
        document.getElementById('plan').textContent = '[]';
        document.getElementById('later').id = 'next';
    });
    document.getElementById('later').addEventListener('click', () => window.hits++);
    </script>"##;
    let cfg = ScriptConfig {
        host_driven: true,
        ..Default::default()
    };
    let mut s = ScriptSession::new(html, cfg).unwrap();
    assert!(s.run_document_scripts().unwrap().errors.is_empty());
    s.fire_load().unwrap();
    assert_eq!(s.step_count().unwrap(), 2);
    s.run_step(0).unwrap().unwrap();
    assert_eq!(
        s.eval_script("document.getElementById('plan').textContent")
            .unwrap(),
        "[]"
    );
    s.run_step(1).unwrap().unwrap();
    assert_eq!(s.eval_script("window.hits").unwrap(), "1");
    assert_eq!(s.step_count().unwrap(), 2);
    assert!(s.run_step(2).unwrap().is_err());
}

#[test]
fn batch_and_individual_replay_share_the_plan_even_when_a_toggle_replaces_the_declaration() {
    let html = r##"<details><summary>用法</summary></details><output></output>
    <script id="plan" type="application/fl-steps">[{"toggle_details":"details"}]</script>
    <script type="application/fl-steps">[{"click":"#next"}]</script>
    <script>
    document.querySelector("details").ontoggle = e => {
        document.querySelectorAll('script[type="application/fl-steps"]').forEach(s => s.remove());
        document.querySelector('output').innerHTML = '<button id="next">下一页</button>';
        document.getElementById('next').onclick = () => window.seen = e.newState;
    };
    </script>"##;
    let mut s = ScriptSession::new(html, Default::default()).unwrap();
    assert!(s.run_document_scripts().unwrap().errors.is_empty());
    s.run_steps(1).unwrap();
    assert_eq!(s.step_count().unwrap(), 2);
    s.run_step(1).unwrap().unwrap();
    assert_eq!(s.eval_script("window.seen").unwrap(), "open");
    assert!(s.run_step(usize::MAX).unwrap().is_err());
    assert!(!s.is_dead());
}

#[test]
fn steps_refuse_malformed_or_missing_targets_and_report_errors() {
    for block in [
        r#"[{"click":"a","extra":0}]"#,
        r#"[{"focus":""}]"#,
        r#"[{"click":"missing"}]"#,
        r#"[{"toggle_details":"a"}]"#,
        r#"[{"set_value":"a"}]"#,
        r#"[{"set_value":"a","value":"ok"}]"#,
        r#"[{"click":"a"}]"#,
    ] {
        let html = format!(
            r#"<a>x</a><script>document.querySelector('a').addEventListener('click',()=>{{throw Error('x')}});</script><script type='application/fl-steps'>{block}</script>"#
        );
        let mut s = ScriptSession::new(&html, Default::default()).unwrap();
        assert!(s.run_document_scripts().unwrap().errors.is_empty());
        assert!(s.run_steps(1).is_err(), "{block}");
    }
}

// 同一公开页面在 Chromium 中点击“補足”，再同步切换两次并操作 open 布尔属性。
// 每次宿主点击结束时已经交付该轮异步通知，监听器可据此判断折叠方向。
#[test]
fn popup_summary_reports_toggle_state_once_per_task() {
    let html = include_str!("../../../conformance/corpus/dict/yomitan/structured-content.html");
    let mut s = ScriptSession::new(html, Default::default()).unwrap();
    s.run_document_scripts().unwrap();
    s.eval_script(
        r#"var d=document.querySelector('details'), summary=d.querySelector('summary'), events=[];
        d.ontoggle=e=>events.push([e.constructor.name,e.oldState,e.newState,e.target.open,
            e.source===null,e.bubbles,e.cancelable]);"#,
    )
    .unwrap();
    let mut observed = Vec::new();
    for step in [
        None,
        None,
        Some("summary.click();summary.click()"),
        Some("d.removeAttribute('open')"),
        Some("d.setAttribute('OPEN','literal');d.setAttribute('open','later')"),
        Some("d.toggleAttribute('open')"),
    ] {
        if let Some(code) = step {
            s.eval_script(code).unwrap();
            s.settle_timers().unwrap();
        } else {
            assert!(s.click("details summary").unwrap());
        }
        observed.push(s.eval_script("JSON.stringify(events.splice(0))").unwrap());
    }
    let close = r#"[["ToggleEvent","open","closed",false,true,false,false]]"#;
    let open = r#"[["ToggleEvent","closed","open",true,true,false,false]]"#;
    let twice = r#"[["ToggleEvent","open","open",true,true,false,false]]"#;
    assert_eq!(observed, [close, open, twice, close, open, close]);
    assert!(s.take_host_actions().unwrap().is_empty());
}

// 按公开 Yomitan 的“補足”结构组合三个词条，按 Chromium 实测顺序核对每轮事件。
// 每一步同时核对同步状态和任务末的通知，不能只核对最后的 open 属性。
#[test]
fn popup_named_details_follow_their_tree_and_coalesce_in_order() {
    let html = include_str!("../../../conformance/corpus/dict/yomitan/structured-content.html");
    let start = html.find("<details open>").unwrap();
    let end = html[start..].find("</details>").unwrap() + start + "</details>".len();
    let detail = &html[start..end];
    let group: String = ["a", "b", "c"]
        .map(|id| {
            detail.replace(
                "<details open>",
                &format!("<details id='{id}' name='terms' open>"),
            )
        })
        .concat();
    let mut s = ScriptSession::new(&html.replace(detail, &group), Default::default()).unwrap();
    s.run_document_scripts().unwrap();
    s.eval_script(
        r#"var [a,b,c] = ['a','b','c'].map(id=>document.getElementById(id));
        var fragment = document.createDocumentFragment(), updates = [];
        for (const el of [a,b,c]) el.addEventListener('toggle', e =>
            updates.push(el.id + ':' + e.oldState + '>' + e.newState));"#,
    )
    .unwrap();
    let mut observed = Vec::new();
    for step in [
        "",
        "clickB",
        "c.open=true; a.open=true; c.open=true",
        "a.name='other'; a.open=true",
        "a.name='terms'",
        "c.name=''; b.open=true",
        "c.name='TERMS'; c.open=true",
        "c.setAttribute('name','terms')",
        "fragment.appendChild(a); a.open=true",
        "document.body.insertBefore(a,b.parentNode)",
        "a.open=true; b.click()",
        "fragment.appendChild(a); b.open=true; a.open=true",
        "document.body.appendChild(fragment)",
        "a.removeAttribute('name'); a.open=true",
        "a.name='terms'",
    ] {
        if step == "clickB" {
            assert!(s.click("#b summary").unwrap());
        } else {
            s.eval_script(step).unwrap();
        }
        let state = s
            .eval_script("[a,b,c].map(d=>Number(d.open)).join('')")
            .unwrap();
        s.settle_timers().unwrap();
        let events = s.eval_script("updates.splice(0).join(',')").unwrap();
        observed.push(format!("{state} {events}"));
    }
    assert_eq!(
        observed,
        [
            "100 ",
            "010 b:closed>open,a:open>closed",
            "001 b:open>closed,c:closed>open,a:closed>closed",
            "101 a:closed>open",
            "001 a:open>closed",
            "011 b:closed>open",
            "011 ",
            "010 c:open>closed",
            "110 a:closed>open",
            "010 a:open>closed",
            "100 a:closed>open,b:open>closed",
            "110 b:closed>open",
            "010 a:open>closed",
            "110 a:closed>open",
            "010 a:open>closed",
        ]
    );
}
