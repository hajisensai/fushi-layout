use fl_host::{
    endpoint::{Endpoint, Reply, PROTOCOL},
    Error, ResourceKind, ResourceProvider,
};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Package(Mutex<Vec<String>>);
impl ResourceProvider for Package {
    fn read(&self, kind: ResourceKind, key: &str, _: u64) -> Option<Vec<u8>> {
        self.0.lock().unwrap().push(key.to_string());
        match (kind,key) {
            (ResourceKind::Font,"a.woff")=>Some(include_bytes!("../../fl_engine/tests/corpus/assets/ahem.woff").to_vec()),
            (ResourceKind::Frame,"docs/child.html")=>Some(b"<body style='margin:0;background:red'><script>parent.note();document.body.style.background='green'</script>".to_vec()),
            _=>None,
        }
    }
}

fn view(width: u32) -> Value {
    json!({"width":width,"height":210,"dpr":1,"font_size":16,"writing_mode":"horizontal-tb","theme":"light"})
}
fn call(host: &mut Endpoint, req: Value) -> Result<Reply, Error> {
    host.dispatch(PROTOCOL, &serde_json::to_vec(&req).unwrap())
}
fn request(body: &str) -> Value {
    let html=format!("<!doctype html><style>@font-face{{font-family:A;src:url(a.woff)}}body{{font-family:A;margin:0}}iframe{{border:0;display:block;width:70px;height:40px}}</style><body>{body}");
    json!({"op":"load_interactive","frame_document":"index.html","html":html,"view":view(210)})
}
fn version(frame: &Reply) -> Value {
    json!({"document":frame.metadata["document"],"revision":frame.metadata["revision"]})
}

#[test]
fn child_mutations_survive_reflow_and_input() {
    let pkg = Arc::new(Package::default());
    let mut host = Endpoint::interactive(pkg.clone());
    let page=call(&mut host,request(r#"<script>function note(){document.getElementById('msg').textContent='Loaded'}</script><div id=msg>Start</div><iframe src="docs/child.html"></iframe><div style="width:60px;height:60px" onclick="frames[0].document.body.style.background='blue'">Click</div>"#)).unwrap();
    assert_eq!(page.metadata["semantics"][0]["label"], "Loaded");
    let resized = call(
        &mut host,
        json!({"op":"reflow","version":version(&page),"view":view(260)}),
    )
    .unwrap();
    let restored = call(
        &mut host,
        json!({"op":"reflow","version":version(&resized),"view":view(210)}),
    )
    .unwrap();
    assert_eq!(page.png, restored.png);
    let changed = call(
        &mut host,
        json!({"op":"activate","version":version(&restored),"x":12,"y":82}),
    )
    .unwrap();
    assert_ne!(page.png, changed.png);
    assert_eq!(
        pkg.0
            .lock()
            .unwrap()
            .iter()
            .filter(|key| key.as_str() == "docs/child.html")
            .count(),
        1
    );
}

fn click(host: &mut Endpoint, page: &Reply) -> Result<Reply, Error> {
    let r = &page.metadata["semantics"][0]["rect"];
    let center = |at: &str, size: &str| r[at].as_f64().unwrap() + r[size].as_f64().unwrap() / 2.;
    call(
        host,
        json!({"op":"activate","version":version(page),
            "x":center("x", "width"),"y":center("y", "height")}),
    )
}

#[test]
fn nested_permissions_and_budgets() {
    let pkg = Arc::new(Package::default());
    let mut host = Endpoint::interactive(pkg.clone());
    let mut req = request(
        r#"<div id=msg>Safe</div><iframe sandbox="allow-same-origin" srcdoc="<iframe srcdoc=&quot;<script>top.document.getElementById('msg').textContent='Changed'</script>&quot;></iframe>"></iframe><iframe sandbox="allow-scripts" srcdoc="<script>try{parent.document.getElementById('msg').textContent='Changed'}catch(e){if(e.name!='SecurityError')throw e}</script>"></iframe><iframe src='../escape'></iframe><iframe src='https://example.invalid'></iframe>"#,
    );
    let page = call(&mut host, req.clone()).unwrap();
    assert_eq!(page.metadata["semantics"][0]["label"], "Safe");
    assert!(pkg.0.lock().unwrap().iter().all(|key| key == "a.woff"));
    req["op"] = json!("load_resilient");
    req["scripts"] = json!(false);
    assert!(matches!(call(&mut host, req), Err(Error::InvalidRequest)));
    let too_many = "<iframe></iframe>".repeat(17);
    assert!(matches!(
        call(&mut host, request(&too_many)),
        Err(Error::Render(_))
    ));
    assert_eq!(
        call(&mut host, json!({"op":"frame","version":version(&page)}))
            .unwrap()
            .png,
        page.png
    );
}

/// #241：配额按存活子文档计。逐次点击替换同一个子文档，次数远超同时存在的上限仍可用。
#[test]
fn replacing_one_child_across_commands_never_exhausts_the_live_quota() {
    struct Assets;
    impl ResourceProvider for Assets {
        fn read(&self, kind: ResourceKind, key: &str, _: u64) -> Option<Vec<u8>> {
            match (kind, key) {
                (ResourceKind::Font, "a.woff") => {
                    Some(include_bytes!("../../fl_engine/tests/corpus/assets/ahem.woff").to_vec())
                }
                // 每份 200 KiB。累计 40 次为 8 MiB，超过 4 MiB 的存活上限。
                (ResourceKind::Script, "child.js") => {
                    Some(format!("parent.note(name)//{}", " ".repeat(200 * 1024)).into_bytes())
                }
                _ => None,
            }
        }
    }
    let mut host = Endpoint::interactive(Arc::new(Assets));
    let mut page = call(
        &mut host,
        request(
            r#"<button id=log onclick="turn()">0</button><script>
        let n=0,first=null;
        function note(name){document.getElementById('log').textContent=n+name}
        function turn(){
          n++;
          const f=document.getElementById('f');
          first=first||f.contentWindow;
          if(first!==f.contentWindow)throw Error('proxy');
          if(n%5===0){f.remove();first=null;const g=document.createElement('iframe');g.id='f';document.body.append(g)}
          document.getElementById('f').srcdoc='<script>var name="v'+n+'"</'+'script><script src=child.js></'+'script><iframe></iframe>';
        }</script><iframe id=f></iframe>"#,
        ),
    )
    .unwrap();
    for n in 1..=40 {
        page = click(&mut host, &page).unwrap_or_else(|e| panic!("第 {n} 次点击：{e:?}"));
        assert_eq!(page.metadata["semantics"][0]["label"], format!("{n}v{n}"));
    }
}

/// 一条宿主命令内的导航次数与脚本地址仍有上限，已卸载的文档不退还本命令的用量。
/// 字节上限见 `endpoint/frames.rs` 的单元测试，大文档在慢机器上会先触发墙钟限制。
#[test]
fn one_command_cannot_navigate_without_bound() {
    let change = |count: usize, html: &str| {
        request(&format!(
            r#"<button id=log onclick="left={count};nextFrame()">Ready</button><script>
        let left=0;
        function nextFrame(){{
          if(left--===0){{document.getElementById('log').textContent='Done';return}}
          document.getElementById('f').srcdoc={html};
        }}</script><iframe id=f onload="nextFrame()" srcdoc="<p>x</p>"></iframe>"#
        ))
    };
    let run = |count: usize, html: &str| {
        let mut host = Endpoint::interactive(Arc::new(Package::default()));
        // 载入时 left 为 0，首个 load 事件只写入 Done。
        let page = call(&mut host, change(count, html)).unwrap();
        assert_eq!(page.metadata["semantics"][0]["label"], "Done");
        click(&mut host, &page).map(|page| page.metadata["semantics"][0]["label"].clone())
    };
    assert_eq!(run(16, "'<p>'+left+'</p>'").unwrap(), "Done");
    assert!(matches!(
        run(17, "'<p>'+left+'</p>'"),
        Err(Error::Render(_))
    ));
    // 每份 17 个地址，两份合计 34 个。
    let scripts =
        "Array.from({length:17},(_,i)=>'<script src=m'+left+'_'+i+'.js></'+'script>').join('')";
    assert!(matches!(run(2, scripts), Err(Error::Render(_))));
}

/// 同时存活的上限不变：跨命令逐个追加，第 17 个仍被拒绝。
#[test]
fn live_children_stay_bounded_across_commands() {
    let mut host = Endpoint::interactive(Arc::new(Package::default()));
    let mut page = call(
        &mut host,
        request(
            r#"<button id=log onclick="document.body.append(document.createElement('iframe'));this.textContent=frames.length+1">0</button>"#,
        ),
    )
    .unwrap();
    for n in 1..=16 {
        page = click(&mut host, &page).unwrap();
        assert_eq!(page.metadata["semantics"][0]["label"], n.to_string());
    }
    assert!(matches!(click(&mut host, &page), Err(Error::Render(_))));
}

#[test]
fn frame_errors_revert_the_entire_tree() {
    let mut host = Endpoint::interactive(Arc::new(Package::default()));
    let mut req = request(
        r#"<div id=msg>Original</div><iframe srcdoc="<script>parent.document.getElementById('msg').textContent='Partial';throw Error('private')</script>"></iframe>"#,
    );
    req["op"] = json!("load_resilient");
    req["scripts"] = json!(true);
    req["report_console"] = json!(true);
    let page = call(&mut host, req).unwrap();
    assert_eq!(page.metadata["semantics"][0]["label"], "Original");
    assert_eq!(page.metadata["diagnostics"]["static_fallback"], true);
    assert_eq!(page.metadata["diagnostics"]["script_errors"], 1);
    assert!(page.metadata["diagnostics"].get("console_errors").is_none());
}

#[test]
fn scripts_in_children_require_explicit_opt_in_and_no_disk_fallback() {
    let pkg = Arc::new(Package::default());
    let mut host = Endpoint::interactive(pkg.clone());
    let mut req = request(
        r#"<div id=msg>Start</div><iframe srcdoc="<script>parent.document.getElementById('msg').textContent='Loaded'</script>"></iframe>"#,
    );
    req["frame_document"] = Value::Null;
    let plain = call(&mut host, req.clone()).unwrap();
    assert_eq!(plain.metadata["semantics"][0]["label"], "Start");
    req["frame_document"] = json!("index.html");
    let scripted = call(&mut host, req).unwrap();
    assert_eq!(scripted.metadata["semantics"][0]["label"], "Loaded");
    let failed =
        request(r#"<iframe srcdoc="<script src='file:///outside.js'></script>"></iframe>"#);
    assert!(matches!(call(&mut host, failed), Err(Error::Render(_))));
    assert!(pkg.0.lock().unwrap().iter().all(|s| s == "a.woff"));
    let old = call(
        &mut host,
        json!({"op":"frame","version":version(&scripted)}),
    )
    .unwrap();
    assert_eq!(old.png, scripted.png);
}

#[test]
fn top_level_key_counts_toward_the_recursion_limit() {
    #[derive(Default)]
    struct Recursive(Mutex<usize>);
    impl ResourceProvider for Recursive {
        fn read(&self, kind: ResourceKind, key: &str, _: u64) -> Option<Vec<u8>> {
            if kind != ResourceKind::Frame {
                return None;
            }
            assert_eq!(key, "dict/card.html");
            *self.0.lock().unwrap() += 1;
            Some(b"<iframe src='card.html#again'></iframe>".to_vec())
        }
    }
    let pkg = Arc::new(Recursive::default());
    let mut host = Endpoint::interactive(pkg.clone());
    let mut req =
        request("<iframe src='./card.html#first'></iframe><iframe src='card.html'></iframe>");
    for key in [
        "",
        "../card.html",
        "/card.html",
        "a//b",
        "file:///card.html",
        "a/../card.html",
        "card.html#fragment",
    ] {
        req["frame_document"] = json!(key);
        assert!(matches!(
            call(&mut host, req.clone()),
            Err(Error::InvalidRequest)
        ));
    }
    req["frame_document"] = json!("dict/card.html");
    call(&mut host, req).unwrap();
    assert_eq!(*pkg.0.lock().unwrap(), 2);
}

#[test]
fn same_font_crosses_the_package_boundary_once_per_tree() {
    let pkg = Arc::new(Package::default());
    let mut host = Endpoint::interactive(pkg.clone());
    let html = r#"<iframe srcdoc="<style>@font-face{font-family:A;src:url(a.woff)}body{font-family:A}</style>child"></iframe>"#;
    let req = request(&html.repeat(4));
    for n in 1..=2 {
        call(&mut host, req.clone()).unwrap();
        assert_eq!(*pkg.0.lock().unwrap(), vec!["a.woff"; n]);
    }
}

#[test]
fn activate_targets_painted_child_across_hidden_frames_and_transforms() {
    let mut host = Endpoint::interactive(Arc::new(Package::default()));
    let page=call(&mut host,request(r#"<iframe style="display:none" srcdoc="hidden"></iframe><iframe style="border:6px solid red;transform:translateX(32px)" srcdoc="<body style='margin:0'><div style='width:60px;height:35px;background:blue' onclick='parent.note()'></div></body>"></iframe><div id="msg">start</div><script>function note(){document.getElementById('msg').textContent='clicked'}</script>"#)).unwrap();
    let changed = call(
        &mut host,
        json!({"op":"activate","version":version(&page),"x":50,"y":15}),
    )
    .unwrap();
    assert!(
        changed.metadata["semantics"]
            .to_string()
            .contains("clicked"),
        "{}",
        changed.metadata["semantics"]
    );
    assert!(call(
        &mut host,
        json!({"op":"activate","version":version(&page),"x":50,"y":15})
    )
    .is_err());
}

/// #241：子视口内没有命中区域的空白处属于子文档，不得派发给父文档的 iframe 元素。
#[test]
fn blank_space_in_a_child_viewport_never_activates_the_parent() {
    for (sandbox, nested, allowed) in [
        ("", false, true),
        ("sandbox='allow-scripts allow-same-origin'", false, true),
        ("sandbox='allow-scripts'", false, false),
        ("sandbox='allow-same-origin'", false, false),
        ("", true, true),
        ("sandbox='allow-scripts'", true, false),
    ] {
        let mut host = Endpoint::interactive(Arc::new(Package::default()));
        let listen =
            "<script>document.addEventListener('click',e=>top.note('C'+e.target.tagName))</script>";
        // 内容只有 10px 高，其余子视口没有任何命中区域。
        let short = "<body style='margin:0'><div style='height:10px;background:red'></div>";
        let inner = if nested {
            format!("<body style='margin:0'><iframe style='border:0;display:block;width:70px;height:40px' srcdoc=\"{short}{listen}\"></iframe>")
        } else {
            format!("{short}{listen}")
        }
        .replace('&', "&amp;")
        .replace('"', "&quot;");
        let page = call(
            &mut host,
            request(&format!(
                r#"<iframe {sandbox} onclick="note('P')" srcdoc="{inner}"></iframe><div id=log>S</div><script>function note(s){{document.getElementById('log').textContent+=s}}</script>"#
            )),
        )
        .unwrap();
        let mut current = version(&page);
        for (y, target) in [(5, "CDIV"), (30, "CHTML")] {
            let reply = call(
                &mut host,
                json!({"op":"activate","version":current,"x":12,"y":y}),
            );
            if allowed {
                let reply = reply.unwrap();
                let want = if y == 5 { "SCDIV" } else { "SCDIVCHTML" };
                assert!(want.ends_with(target));
                assert_eq!(
                    reply.metadata["semantics"]
                        .to_string()
                        .matches(want)
                        .count(),
                    1,
                    "{sandbox} {nested} {}",
                    reply.metadata["semantics"]
                );
                current = version(&reply);
            } else {
                assert!(
                    matches!(reply, Err(Error::InvalidRequest)),
                    "{sandbox} {nested} {y}"
                );
            }
        }
        // 拒绝发生在派发之前，已发布的帧仍可用，父文档没有收到点击。
        let last = call(&mut host, json!({"op":"frame","version":current})).unwrap();
        assert!(!last.metadata["semantics"].to_string().contains('P'));
    }
}

#[test]
fn child_input_uses_live_field_and_rejects_password_and_opaque_origins() {
    for (sandbox, kind, allowed) in [
        ("", "text", true),
        ("", "password", false),
        ("sandbox='allow-scripts'", "text", false),
        ("sandbox='allow-same-origin'", "text", false),
    ] {
        let mut host = Endpoint::interactive(Arc::new(Package::default()));
        let html = format!(
            r#"<iframe {sandbox} srcdoc="<body style='margin:0'><input type='{kind}' style='width:54px;height:24px' oninput='parent.note(this.value)'></body>"></iframe><div id="msg">before</div><script>function note(s){{document.getElementById('msg').textContent=s}}</script>"#
        );
        let page = call(&mut host, request(&html)).unwrap();
        let hit = call(
            &mut host,
            json!({"op":"hit","version":version(&page),"x":12,"y":12}),
        )
        .unwrap();
        assert_eq!(hit.metadata["field"] == "text", allowed, "{sandbox} {kind}");
        let reply = call(
            &mut host,
            json!({"op":"set_value","version":version(&page),"x":12,"y":12,"value":"updated"}),
        );
        if allowed {
            let changed = reply.unwrap();
            assert!(
                changed.metadata["semantics"]
                    .to_string()
                    .contains("updated"),
                "{}",
                changed.metadata["semantics"]
            );
        } else {
            assert!(matches!(reply, Err(Error::InvalidRequest)));
        }
    }
}

#[test]
fn nested_child_receives_input_only_inside_rounded_content() {
    let mut host = Endpoint::interactive(Arc::new(Package::default()));
    let html = r#"<iframe style="border-radius:18px" srcdoc="<body style='margin:0'><iframe style='border:0;width:70px;height:40px' srcdoc='&lt;body style=margin:0&gt;&lt;div style=width:70px;height:40px;background:red onclick=parent.parent.note()&gt;&lt;/div&gt;'></iframe></body>"></iframe><div id="msg">before</div><script>function note(){document.getElementById('msg').textContent='nested'}</script>"#;
    let page = call(&mut host, request(html)).unwrap();
    let corner = call(
        &mut host,
        json!({"op":"activate","version":version(&page),"x":1,"y":1}),
    )
    .unwrap();
    assert!(!corner.metadata["semantics"].to_string().contains("nested"));
    let changed = call(
        &mut host,
        json!({"op":"activate","version":version(&corner),"x":20,"y":20}),
    )
    .unwrap();
    assert!(
        changed.metadata["semantics"].to_string().contains("nested"),
        "{}",
        changed.metadata["semantics"]
    );
}

#[test]
fn navigation_replaces_the_realm_and_cancels_previous_tasks() {
    let mut host = Endpoint::interactive(Arc::new(Package::default()));
    let page = call(&mut host, request(r#"
        <div id=log></div><script>
          function add(s){document.getElementById("log").textContent+=s}
          function change(){
            const f=document.getElementById("f");
            f.srcdoc="<body id=new><script>parent.add('B')<\/script>";
            setTimeout(()=>add(frames.length===1 && f.contentWindow===frames[0] &&
              frames[0].document.body.id==="new" ? "C" : "wrong"), 1);
          }
        </script>
        <iframe id=f srcdoc="<script>parent.add('A');setTimeout(()=>parent.add('stale'),50)</script>"></iframe>
        <script>setTimeout(change,0)</script>"#)).unwrap();
    assert_eq!(page.metadata["semantics"][0]["label"], "ABC");
}

#[test]
fn detach_and_reinsert_preserves_the_element_but_creates_a_new_document() {
    for detach in [
        "wrap.removeChild(f)",
        "wrap.textContent=''",
        "wrap.innerHTML=''",
        "document.body.removeChild(wrap);document.body.appendChild(wrap)",
    ] {
        let mut host = Endpoint::interactive(Arc::new(Package::default()));
        let source = r#"<div id=log></div><script>
            function note(v){document.getElementById('log').textContent+=v}
            function move(){
              const f = document.getElementById('frame'), wrap=document.getElementById('wrap');
              const old=f.contentWindow;
              DETACH;
              if(f.parentNode!==wrap)wrap.appendChild(f);
              setTimeout(()=>note(old!==f.contentWindow && old.frameElement===null ? "N":"wrong"), 5);
            }
          </script><div id=wrap><iframe id=frame srcdoc="<script>parent.note('L');setTimeout(()=>parent.note('T'),25)</script>"></iframe></div><script>setTimeout(move,2)</script>"#;
        let page = call(&mut host, request(&source.replace("DETACH", detach))).unwrap();
        assert_eq!(page.metadata["semantics"][0]["label"], "LLNT", "{detach}");
    }
}

#[test]
fn only_effective_source_changes_navigate_and_use_the_new_sandbox() {
    let mut host = Endpoint::interactive(Arc::new(Package::default()));
    let page = call(
        &mut host,
        request(
            r#"
        <div id=log></div><script>
          function add(s){document.getElementById("log").textContent+=s}
          function change(){
            const f=document.getElementById('f'), old=f.contentWindow;
            f.src='docs/child.html';
            f.setAttribute('sandbox','allow-same-origin');
            setTimeout(()=>{
              add(old===f.contentWindow?'A':'wrong');
              f.srcdoc=f.srcdoc;
              setTimeout(()=>add(old===f.contentWindow?'B':'wrong'),1);
            },1);
          }
        </script>
        <iframe id=f srcdoc="<script>parent.add('L')</script>"></iframe>
        <script>setTimeout(change,0)</script>"#,
        ),
    )
    .unwrap();
    assert_eq!(page.metadata["semantics"][0]["label"], "LAB");
}

/// #241：导航提交前仍是旧窗口，代理对象前后不变。旧文档的消息与定时器不得进入新文档。
#[test]
fn the_window_proxy_survives_navigation_without_leaking_old_tasks() {
    let mut host = Endpoint::interactive(Arc::new(Package::default()));
    let body = r#"<div id=log></div><script>
        const log=[];
        function note(s){log.push(s);document.getElementById('log').textContent=log.join(' ')}
        function listener(name){
          return "<body id="+name+"><script>window.name='"+name+"';addEventListener('message',e=>parent.note('"+name+":'+e.data));"+
            "parent.note('"+name+":'+[frameElement.contentWindow===window,parent.frames[0]===window,self===window,document.defaultView===window]);"+
            (name==='old'?"setTimeout(()=>parent.note('stale'),40)":"")+"<\/script>";
        }
        function change(){
          const f=document.getElementById('f'), w=f.contentWindow;
          w.postMessage('queued','*');
          f.srcdoc=listener('new');
          note('same:'+[f.contentWindow===w,frames[0]===w,frames.length,w.document.body.id]);
          f.contentWindow.postMessage('late','*');
          setTimeout(()=>{
            note('after:'+[f.contentWindow===w,frames[0]===w,w.document.body.id,w.name,w.document===f.contentDocument]);
            w.postMessage('hello','*');
          },1);
        }</script>
        <iframe id=f></iframe><script>document.getElementById('f').srcdoc=listener('old');setTimeout(change,5)</script>"#;
    let page = call(&mut host, request(body)).unwrap();
    assert_eq!(
        page.metadata["semantics"][0]["label"],
        "old:true,true,true,true same:true,true,1,old new:true,true,true,true \
         after:true,true,new,new,true new:hello"
    );
}

/// 代理跟随导航换源：转到不透明源后只剩跨源属性，转回同源后恢复，对象始终是同一个。
#[test]
fn a_stable_proxy_rechecks_the_origin_of_the_committed_document() {
    let mut host = Endpoint::interactive(Arc::new(Package::default()));
    let body = r#"<div id=log></div><script>
        const log=[];
        function note(s){log.push(s);document.getElementById('log').textContent=log.join(' ')}
        function probe(w){try{return w.document.body.id}catch(e){return e.name}}
        const f=()=>document.getElementById('f');
        let w=null, reply=null;
        addEventListener('message',e=>{reply=e;note(e.data+':'+[e.source===w,e.origin])});
        function step(n){
          if(n===0){w=f().contentWindow;note(probe(w));f().setAttribute('sandbox','allow-scripts');
            f().srcdoc="<body id=opaque><script>parent.postMessage([self===window,window.document===document,(()=>{try{return top.document&&'open'}catch(e){return e.name}})()].join('/'),'*')<\/script>";}
          if(n===1){note([f().contentWindow===w,probe(w),f().contentDocument]);f().removeAttribute('sandbox');f().srcdoc='<body id=back>';}
          if(n===2){note([f().contentWindow===w,probe(w)]);return}
          setTimeout(()=>step(n+1),5);
        }</script>
        <iframe id=f srcdoc="<body id=first>"></iframe><script>setTimeout(()=>step(0),1)</script>"#;
    let page = call(&mut host, request(body)).unwrap();
    assert_eq!(
        page.metadata["semantics"][0]["label"],
        "first true/true/SecurityError:true,null true,SecurityError, true,back"
    );
}

/// HTML §7.2.3 WindowProxy：同源的 [[Get]] / [[Set]] 传递 receiver，[[DefineOwnProperty]] 直接作用于当前
/// 窗口，可以定义不可配置的属性。跨源的定义与写入一律抛 `SecurityError`。
#[test]
fn window_proxies_honor_receivers_and_nonconfigurable_definitions() {
    let mut host = Endpoint::interactive(Arc::new(Package::default()));
    let body = r#"<div id=log></div><script>
        const out=[];
        const tried=f=>{try{return String(f())}catch(e){return e.name}};
        function probe(){
          const w=document.getElementById('same').contentWindow;
          const o=Object.create(w); o.foo=1;
          out.push([o.foo,Object.hasOwn(o,'foo'),w.foo]);
          Object.defineProperty(w,'acc',{get(){return this},set(v){this.seen=v},configurable:true});
          o.acc=7;
          out.push([o.acc===o,w.acc===w,Object.hasOwn(o,'seen'),w.seen]);
          w.bar=2; out.push([w.bar,w.eval('bar'),Reflect.set(w,'bar',3,o),o.bar,w.bar]);
          Object.defineProperty(w,'fixed',{value:4,configurable:false});
          Object.defineProperties(w,{pair:{value:5,configurable:false}});
          out.push([w.fixed,w.pair,Reflect.defineProperty(w,'more',{value:6,configurable:false}),w.more]);
          out.push([Reflect.deleteProperty(w,'fixed'),Reflect.defineProperty(w,'fixed',{value:9}),
            tried(()=>Object.defineProperty(w,'fixed',{value:9})),w.fixed]);
          out.push(w.eval("Object.defineProperty(window,'own',{value:8,configurable:false});[own,delete window.own].join()"));
          const x=document.getElementById('cross').contentWindow;
          out.push([tried(()=>Object.defineProperty(x,'a',{value:1,configurable:false})),
            tried(()=>Object.defineProperties(x,{a:{value:1}})),
            tried(()=>Reflect.defineProperty(x,'a',{value:1})),
            tried(()=>{x.a=1}),tried(()=>{Object.create(x).a=1}),tried(()=>x.a)]);
          document.getElementById('log').textContent=out.map(v=>String(v)).join(' ');
        }</script>
        <iframe id=same srcdoc="<body>"></iframe>
        <iframe id=cross sandbox="allow-scripts" srcdoc="<body>"></iframe><script>setTimeout(probe,5)</script>"#;
    let page = call(&mut host, request(body)).unwrap();
    let denied = ["SecurityError"; 6].join(",");
    assert_eq!(
        page.metadata["semantics"][0]["label"],
        format!(
            "1,true, true,true,true, 2,2,true,3,2 4,5,true,6 false,false,TypeError,4 8,false {denied}"
        )
    );
}

/// 祖先框架移除或再次导航后，脚本持有的嵌套窗口仍指向最后一份文档，持有承载文档与否结果相同。
#[test]
fn held_nested_windows_survive_an_ancestor_unloading() {
    for unload in ["f.remove()", "f.srcdoc='x'"] {
        for hold in ["f.contentDocument", "null"] {
            let mut host = Endpoint::interactive(Arc::new(Package::default()));
            let body = format!(
                r#"<button id=log onclick="turn()">S</button><script>
        let w=null,q=null;
        function show(s){{document.getElementById('log').textContent=s}}
        function turn(){{
          if(w===null){{const f=document.getElementById('f');q={hold};w=f.contentWindow.frames[0];{unload};show('R');return}}
          try{{show([w.document.body.id,w.v].join())}}catch(e){{show(e.name)}}
        }}</script>
        <iframe id=f srcdoc="<body id=cc><iframe srcdoc='<body id=gg><script>var v=5</script>'></iframe>"></iframe>"#
            );
            let mut page = call(&mut host, request(&body)).unwrap();
            for want in ["R", "gg,5", "gg,5"] {
                page = click(&mut host, &page).unwrap();
                assert_eq!(
                    page.metadata["semantics"][0]["label"], want,
                    "{unload} {hold}"
                );
            }
        }
    }
}

/// 配额按结果计：跨父文档移动子框架，总数始终为 16，不因先计入新增、后退还移除而超限。
#[test]
fn moving_a_child_between_parents_stays_within_the_live_quota() {
    let page_with = |change: &str| {
        let siblings = "<iframe></iframe>".repeat(14);
        request(&format!(
            r#"<button id=log onclick="turn()">S</button><script>
        function turn(){{{change};document.getElementById('log').textContent='Done'}}</script>
        <iframe id=f srcdoc="<iframe></iframe>"></iframe>{siblings}"#
        ))
    };
    let remove = "document.getElementById('f').contentDocument.querySelector('iframe').remove();";
    let add = "document.body.append(document.createElement('iframe'))";
    let run = |change: &str| {
        let mut host = Endpoint::interactive(Arc::new(Package::default()));
        let page = call(&mut host, page_with(change)).unwrap();
        click(&mut host, &page).map(|page| page.metadata["semantics"][0]["label"].clone())
    };
    assert_eq!(run(&format!("{remove}{add}")).unwrap(), "Done");
    // 不移除就是第 17 个，仍然拒绝。
    assert!(matches!(run(add), Err(Error::Render(_))));
}

#[test]
fn child_load_that_replaces_itself_does_not_publish_a_stale_load_event() {
    let mut host = Endpoint::interactive(Arc::new(Package::default()));
    let html = r#"<div id=log></div><script>
        function note(){document.getElementById('log').textContent+=frames[0].document.body.id}
        </script><iframe onload="note()" srcdoc="<body id=old><script>frameElement.srcdoc='<body id=next>'</script>"></iframe>"#;
    let page = call(&mut host, request(html)).unwrap();
    assert_eq!(page.metadata["semantics"][0]["label"], "next");
}

#[test]
fn blocked_navigation_detaches_the_old_window_and_does_not_repeat_loads() {
    let pkg = Arc::new(Package::default());
    let mut host = Endpoint::interactive(pkg.clone());
    let html = r#"<div id=log></div><script>
        function note(){document.getElementById('log').textContent+='L'}
        function replace(){
          const f=document.getElementById('f');
          f.src='../bad';
          setTimeout(()=>{if(!f.contentWindow && frames.length===0)note()},1);
        }</script><iframe id=f src="docs/child.html"></iframe><script>setTimeout(replace,0)</script>"#;
    let page = call(&mut host, request(html)).unwrap();
    assert_eq!(page.metadata["semantics"][0]["label"], "LL");
    assert_eq!(
        pkg.0
            .lock()
            .unwrap()
            .iter()
            .filter(|k| k.as_str() == "docs/child.html")
            .count(),
        1
    );
}

#[test]
fn child_scripts_are_scoped_to_their_document_and_share_the_page_budget() {
    #[derive(Default)]
    struct Assets(Mutex<Vec<(String, u64)>>);
    impl ResourceProvider for Assets {
        fn read(&self, kind: ResourceKind, key: &str, limit: u64) -> Option<Vec<u8>> {
            if kind == ResourceKind::Script {
                self.0.lock().unwrap().push((key.into(), limit));
            }
            match (kind, key) {
                (ResourceKind::Font, "a.woff") => {
                    Some(include_bytes!("../../fl_engine/tests/corpus/assets/ahem.woff").to_vec())
                }
                (ResourceKind::Frame, "parts/view.html") => {
                    Some(b"<script src='js/run.js'></script>".to_vec())
                }
                (ResourceKind::Script, "parts/js/run.js") => {
                    Some(b"parent.document.getElementById('log').textContent='Child'".to_vec())
                }
                (ResourceKind::Script, "js/run.js") => Some(b"void 0".to_vec()),
                _ => None,
            }
        }
    }
    let pkg = Arc::new(Assets::default());
    let mut host = Endpoint::interactive(pkg.clone());
    let page = call(
        &mut host,
        request(
            r#"<div id=log></div><script src='js/run.js'></script>
      <iframe src="parts/view.html"></iframe>
      <iframe sandbox="allow-same-origin" srcdoc="<script src='blocked.js'></script>"></iframe>"#,
        ),
    )
    .unwrap();
    assert_eq!(page.metadata["semantics"][0]["label"], "Child");
    const LIMIT: u64 = fl_engine::local_resource::MAX_DOCUMENT_BYTES;
    assert_eq!(
        pkg.0.lock().unwrap().as_slice(),
        [
            ("js/run.js".into(), LIMIT),
            ("parts/js/run.js".into(), LIMIT)
        ]
    );
    let mut req = request("<iframe src='parts/view.html'></iframe>");
    req["script_preloads"] = json!((0..32).map(|i| format!("{i}.js")).collect::<Vec<_>>());
    assert!(matches!(call(&mut host, req), Err(Error::Render(_))));
    assert_eq!(pkg.0.lock().unwrap().len(), 34);
    let old = call(&mut host, json!({"op":"frame","version":version(&page)})).unwrap();
    assert_eq!(old.png, page.png);
}

#[test]
fn document_script_bytes_include_preloads_and_children_before_decode() {
    struct Assets;
    impl ResourceProvider for Assets {
        fn read(&self, kind: ResourceKind, key: &str, limit: u64) -> Option<Vec<u8>> {
            let bytes = match (kind, key) {
                (ResourceKind::Font, "a.woff") => {
                    include_bytes!("../../fl_engine/tests/corpus/assets/ahem.woff").to_vec()
                }
                (ResourceKind::Script, "large.js") => vec![0xff; 4 * 1024 * 1024 - 1],
                (ResourceKind::Script, "empty.js") => Vec::new(),
                (ResourceKind::Script, "huge.js") => vec![0xff; 4 * 1024 * 1024 + 1],
                (ResourceKind::Script, "one.js") => vec![b' '],
                (ResourceKind::Script, "two.js") => vec![b' '; 2],
                _ => return None,
            };
            (bytes.len() as u64 <= limit).then_some(bytes)
        }
    }
    let mut host = Endpoint::interactive(Arc::new(Assets));
    let load = |script: &str| {
        let mut req = request(&format!(
            r#"<iframe srcdoc="<script src='{script}'></script>"></iframe>"#
        ));
        req["script_preloads"] = json!(["large.js", "empty.js"]);
        req
    };
    let current = call(&mut host, load("one.js")).unwrap();
    assert!(matches!(
        call(&mut host, load("two.js")),
        Err(Error::Render(_))
    ));
    let mut single = request("");
    single["script_preloads"] = json!(["huge.js"]);
    assert!(matches!(
        call(&mut host, single),
        Err(Error::InvalidRequest)
    ));
    let old = call(&mut host, json!({"op":"frame","version":version(&current)})).unwrap();
    assert_eq!(old.png, current.png);
}

fn live(host: &mut Endpoint, body: &str) -> Reply {
    let mut req = request(body);
    req["op"] = json!("load_realtime");
    call(host, req).unwrap()
}

fn tick(host: &mut Endpoint, page: &Reply, ms: u64) -> Reply {
    call(
        host,
        json!({"op":"tick","version":version(page),"elapsed_ms":ms}),
    )
    .unwrap()
}

#[test]
fn realtime_uses_one_queue_and_keeps_each_documents_time_origin() {
    let mut host = Endpoint::interactive(Arc::new(Package::default()));
    let p = live(
        &mut host,
        r#"
        <div id=log>X</div><script>
         function note(s){document.getElementById('log').textContent+=s}
         setTimeout(()=>note("P"),15);
         setTimeout(()=>document.getElementById("f").srcdoc=
           "<script>setTimeout(()=>parent.note('N'+performance.now()),8)<\/script>",20);
        </script>
        <iframe id=f srcdoc="<script>setTimeout(()=>parent.note('C'),15);
         setTimeout(()=>parent.note('stale'),23)</script>"></iframe>
        <iframe sandbox="allow-scripts" srcdoc="<script>setInterval(()=>{},1)</script>"></iframe>"#,
    );
    assert_eq!(p.metadata["semantics"][0]["label"], "X");
    assert_eq!(p.metadata["timeline"]["next_ms"], 15);
    let p = tick(&mut host, &p, 19);
    assert_eq!(p.metadata["semantics"][0]["label"], "XPC");
    assert_eq!(p.metadata["timeline"]["next_ms"], 20);
    let p = tick(&mut host, &p, 21);
    assert_eq!(p.metadata["timeline"]["next_ms"], 28);
    let p = tick(&mut host, &p, 40);
    assert_eq!(p.metadata["semantics"][0]["label"], "XPCN8");
    assert!(p.metadata["timeline"]["next_ms"].is_null());
}

#[test]
fn realtime_child_animation_wakes_host_and_runs_finished_tasks() {
    let mut host = Endpoint::interactive(Arc::new(Package::default()));
    let p = live(
        &mut host,
        r#"
        <div id=log>A</div><script>function note(s){document.getElementById('log').textContent+=s}</script>
        <iframe srcdoc="<body style='margin:0'><div style='background:green;height:40px'></div><script>
           document.querySelector('div').animate([{width:'10px'},{width:'60px'}],{duration:100,fill:'forwards'}).finished.then(()=>{
              parent.note('B');setTimeout(()=>parent.note('C'),20)
           })
        </script>"></iframe>"#,
    );
    assert_eq!(p.metadata["timeline"]["next_ms"], 1);
    let mid = tick(&mut host, &p, 50);
    assert_eq!(mid.metadata["semantics"][0]["label"], "A");
    let reference = |width| {
        call(&mut Endpoint::interactive(Arc::new(Package::default())),request(
        &format!(r#"<div>A</div><iframe srcdoc="<body style='margin:0'><div style='background:green;height:40px;width:{width}px'></div>"></iframe>"#))).unwrap().png
    };
    assert_eq!(p.png, reference(10));
    assert_eq!(mid.png, reference(35));
    assert_ne!(p.png, mid.png);
    let end = tick(&mut host, &mid, 100);
    assert_ne!(mid.png, end.png);
    assert_eq!(end.metadata["semantics"][0]["label"], "AB");
    let after = tick(&mut host, &end, 101);
    assert_eq!(after.metadata["timeline"]["next_ms"], 120);
    let p = tick(&mut host, &after, 120);
    assert_eq!(p.metadata["semantics"][0]["label"], "ABC");
    assert!(p.metadata["timeline"]["next_ms"].is_null());
}

#[test]
fn child_animation_queries_use_the_current_viewport_even_without_a_geometry_read() {
    let mut host = Endpoint::interactive(Arc::new(Package::default()));
    let frame = call(&mut host, request(r#"
      <div id=log></div><script>function add(t){document.getElementById('log').textContent+=t+'|'}</script>
      <iframe style="width:100px;height:48px;border:0"
        srcdoc="<style>div{opacity:1;transition:opacity .3s linear}
              @media(min-width:120px){div{opacity:.2;transition-duration:.45s}}
              </style><div></div>
            <script>
              const item=document.querySelector('div');
              function durations(){return item.getAnimations().map(a=>a.effect.getTiming().duration).join(',')||'none'}
              parent.add(durations());
              frameElement.style.width='140px';
              parent.add(durations());
              parent.add(getComputedStyle(item).transitionDuration);
              parent.add(durations());
            </script>"></iframe>"#)).unwrap();
    assert_eq!(
        frame.metadata["semantics"][0]["label"],
        "none|450|0.45s|450|"
    );
}

#[test]
fn child_geometry_tracks_content_box_media_and_same_task_mutations() {
    let mut host = Endpoint::interactive(Arc::new(Package::default()));
    let p = call(&mut host, request(r#"
      <div id=log></div><script>function add(t){ document.querySelector('#log').textContent+=t }</script>
      <iframe style="box-sizing:border-box;width:120px;height:60px;border:4px solid;padding:6px;transform:scale(.75)"
        srcdoc="<style>body{margin:0}div{width:50%;height:16px}</style><div></div>
          <script>
            function measure(){
              const box=document.querySelector('div');
              parent.add([innerWidth,innerHeight,box.offsetWidth,box.getBoundingClientRect().height,
                          matchMedia('(min-width: 110px)').matches,devicePixelRatio].join(',')+'|');
            }
            measure();
            frameElement.style.width='140px';
            measure();
          </script>"></iframe>"#)).unwrap();
    assert_eq!(
        p.metadata["semantics"][0]["label"],
        "100,40,50,16,false,1|120,40,60,16,true,1|"
    );
}

#[test]
fn nested_windows_receive_resize_and_media_changes_after_reflow() {
    let mut host = Endpoint::interactive(Arc::new(Package::default()));
    let p = call(&mut host, request(r#"
      <div id=log>A</div><script>function add(t){document.getElementById('log').textContent+=t}</script>
      <iframe style="width:50%" srcdoc="<style>body{margin:0}iframe{border:0;width:50%;height:30px}</style>
        <iframe srcdoc=&quot;&lt;script&gt;
          function note(){top.add('N'+innerWidth+'d'+devicePixelRatio)}
          addEventListener('resize',note);note();
        &lt;/script&gt;&quot;></iframe>
        <script>
          addEventListener('resize',()=>parent.add('R'+innerWidth));
          matchMedia('(min-width: 120px)').addEventListener('change',e=>parent.add('M'+e.matches));
        </script>"></iframe>"#)).unwrap();
    assert_eq!(p.metadata["semantics"][0]["label"], "AN53d1");
    let mut resized = view(260);
    resized["dpr"] = json!(2);
    let q = call(
        &mut host,
        json!({"op":"reflow","view":resized,"version":version(&p)}),
    )
    .unwrap();
    assert_eq!(q.metadata["semantics"][0]["label"], "AN53d1R130MtrueN65d2");
}

#[test]
fn realtime_parent_animation_resizes_child_before_snapshot() {
    let mut host = Endpoint::interactive(Arc::new(Package::default()));
    let p = live(
        &mut host,
        r#"
      <div id=log>A</div><script>function add(t){document.getElementById('log').textContent+=t}</script>
      <iframe srcdoc="<script>addEventListener('resize',()=>parent.add('R'+innerWidth))</script>"></iframe>
      <script>document.querySelector('iframe').animate([{width:'70px'},{width:'130px'}],{duration:100,fill:'forwards'})</script>"#,
    );
    let q = tick(&mut host, &p, 50);
    assert_eq!(q.metadata["semantics"][0]["label"], "AR100");
    let p = tick(&mut host, &q, 100);
    assert_eq!(p.metadata["semantics"][0]["label"], "AR100R130");
}

#[test]
fn reading_order_follows_child_viewports_without_moving_root_offsets() {
    let mut host = Endpoint::interactive(Arc::new(Package::default()));
    let page = call(&mut host,request(r#"
        <div>One</div>
        <iframe style="margin-left:10px;transform:translateX(30px);border:3px solid"
          srcdoc="<style>@font-face{font-family:A;src:url(a.woff)}body,h2{margin:0;font:10px/10px A}</style>
          <h2>Title</h2><a href='local'>Go</a><div aria-hidden='true'>Hidden</div>
          <div style='position:absolute;top:56px'>Beyond</div>"></iframe>
        <div>Two</div>"#)).unwrap();
    let entries = page.metadata["semantics"].as_array().unwrap();
    assert_eq!(
        entries
            .iter()
            .map(|e| e["label"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["One", "Title", "Go", "Two"]
    );
    assert_eq!(entries[1]["role"], "heading");
    assert_eq!(entries[1]["level"], 2);
    assert_eq!(entries[2]["role"], "link");
    assert_eq!(entries[1]["rect"]["x"], 43.0);
    assert_eq!(entries[1]["rect"]["width"], 50.0);
    assert!(entries[2]["path"]
        .as_str()
        .unwrap()
        .contains("/::document/"));
    for (key, expected) in [("Title", 0), ("Two", 1)] {
        let result = call(
            &mut host,
            json!({"op":"search","version":version(&page),"query":key}),
        )
        .unwrap();
        assert_eq!(result.metadata["matches"], expected);
    }
}

#[test]
fn semantics_clip_nested_documents_and_follow_loaded_origin() {
    let mut host = Endpoint::interactive(Arc::new(Package::default()));
    let html = r#"
        <iframe sandbox="allow-same-origin" style="margin-left:4px"
         srcdoc="<body style='margin:0'>
           <iframe style='margin-left:16px;display:block;border:0;width:100px' srcdoc=&quot;&lt;style&gt;@font-face{font-family:A;src:url(a.woff)}body{margin:0;font:10px/10px A}&lt;/style&gt;1234567890&quot;></iframe>"></iframe>
        <iframe aria-hidden=true srcdoc="<p aria-label='secret1'>A</p>"></iframe>
        <iframe id=opaque sandbox="allow-scripts" srcdoc="<p aria-label='secret2'>B</p>"></iframe>
        <iframe style="display:none" srcdoc="<p aria-label='secret3'>C</p>"></iframe>
        <script>setTimeout(()=>document.getElementById('opaque').removeAttribute('sandbox'),1)</script>"#;
    let p = call(&mut host, request(html)).unwrap();
    let entries = p.metadata["semantics"].as_array().unwrap();
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert_eq!(entries[0]["label"], "123456");
    assert_eq!(entries[0]["rect"]["x"], 20.0);
    assert_eq!(entries[0]["rect"]["width"], 54.0);
    assert_eq!(
        entries[0]["path"]
            .as_str()
            .unwrap()
            .matches("/::document/")
            .count(),
        2
    );
}

#[test]
fn reading_bounds_clip_child_against_parent_overflow_and_rounded_corners() {
    let mut host = Endpoint::interactive(Arc::new(Package::default()));
    let html = r#"
        <div style="width:36px;overflow:hidden">
          <iframe style="border-radius:20px" srcdoc="<style>@font-face{font-family:A;src:url(a.woff)}body{margin:0;font:10px/10px A}</style>
            <img alt='corner' style='position:absolute;left:0;top:0;width:2px;height:2px'>
            <div style='position:absolute;top:15px'>ABCDEFG</div>"></iframe>
        </div>"#;
    let p = call(&mut host, request(html)).unwrap();
    let entries = p.metadata["semantics"].as_array().unwrap();
    assert_eq!(entries.len(), 1, "{entries:?}");
    assert_eq!(entries[0]["label"], "ABCD");
    assert_eq!(entries[0]["rect"]["width"], 36.0);
}

#[test]
fn percent_and_fixed_frame_insets_match_script_paint_and_input() {
    for (parent, owner, expected_x) in [
        ("", "display:block", 22.),
        ("", "display:inline-block", 22.),
        ("", "display:inline", 22.),
        ("display:flex", "display:block", 22.),
        (
            "display:grid;grid-template-columns:200px",
            "display:block",
            22.,
        ),
        ("display:flex;flex-direction:column", "display:block", 22.),
        (
            "display:grid;width:208px;grid-template-columns:8px 200px",
            "grid-column:2",
            30.,
        ),
        ("position:relative", "position:absolute;left:0;top:0", 22.),
        ("", "transform:scale(.5);transform-origin:0 0", 11.),
        (
            "display:flex;writing-mode:vertical-lr;height:200px",
            "display:block",
            22.,
        ),
        (
            "display:grid;writing-mode:vertical-lr;height:200px",
            "display:block",
            22.,
        ),
        (
            "writing-mode:vertical-lr;height:200px",
            "display:block",
            22.,
        ),
    ] {
        let render = |padding: &str| {
            let mut host = Endpoint::interactive(Arc::new(Package::default()));
            let html = format!(
                r#"<div id=log></div>
                <div style="width:200px;{parent}">
                  <iframe style="{owner};box-sizing:border-box;width:180px;height:80px;padding:{padding};border:2px solid"
                    srcdoc="<style>@font-face{{font-family:A;src:url(a.woff)}}body{{margin:0;font:10px A;background:green}}</style>
                    <div onclick='parent.report(1)'>ABC</div>
                    <script>parent.document.getElementById('log').textContent=innerWidth+','+innerHeight</script>"></iframe>
                </div>
                <script>function report(i){{document.getElementById('log').textContent='hit'+i;}}</script>"#
            );
            let page = call(&mut host, request(&html)).unwrap();
            let labels = &page.metadata["semantics"];
            let case = format!("{parent} {owner} {padding}");
            assert_eq!(labels[0]["label"], "136,56", "{case}");
            let rect = &labels[1]["rect"];
            assert_eq!(rect["x"], expected_x, "{case}");
            let clicked = call(
                &mut host,
                json!({"op":"activate","version":version(&page),
                "x":expected_x + 2.,"y":rect["y"].as_f64().unwrap()+2.}),
            )
            .unwrap();
            assert_eq!(clicked.metadata["semantics"][0]["label"], "hit1", "{case}");
            page.png
        };
        assert!(render("10px 20px") == render("5% 10%"), "{parent} {owner}");
    }
}

#[test]
fn aggregate_only_console_failures_from_scripting_contexts() {
    let mut host = Endpoint::interactive(Arc::new(Package::default()));
    let mut req = request(
        r#"<p>Frame</p><script>console.warn('private');console.error('private');console.assert(true)</script>
        <iframe srcdoc="<script>console.assert(false, 'private')</script>"></iframe>"#,
    );
    req["op"] = json!("load_resilient");
    req["scripts"] = json!(true);
    let legacy = call(&mut host, req.clone()).unwrap();
    let diag = legacy.metadata["diagnostics"].as_object().unwrap();
    assert_eq!(diag.len(), 8);
    assert!(!diag.contains_key("console_errors"));
    req["report_console"] = json!(true);
    let page = call(&mut host, req.clone()).unwrap();
    assert_eq!(page.metadata["diagnostics"]["script_errors"], 0);
    assert_eq!(page.metadata["diagnostics"]["console_errors"], 2);
    assert_eq!(page.metadata["diagnostics"]["static_fallback"], false);
    assert!(!page.metadata.to_string().contains("private"));
    req["html"] = json!("<p>Other</p>");
    let clean = call(&mut host, req.clone()).unwrap();
    assert_eq!(clean.metadata["diagnostics"]["console_errors"], 0);
    req.as_object_mut().unwrap().remove("frame_document");
    req["scripts"] = json!(false);
    assert!(matches!(
        call(&mut host, req.clone()),
        Err(Error::InvalidRequest)
    ));
    req.as_object_mut().unwrap().remove("report_console");
    let inert = call(&mut host, req).unwrap();
    assert!(inert.metadata["diagnostics"]
        .get("console_errors")
        .is_none());
}
