// Native browser input for IME, clipboard, drag/drop and keyboard navigation.
// Conversation, state bar, session drawer, approvals and previews are GPUI.
const SESSION_KEY = "teshi.assistant.bearer";
function diagnosticId() {
  return Array.from(crypto.getRandomValues(new Uint8Array(8)), byte =>
    byte.toString(16).padStart(2, "0")).join("");
}
async function request(path, options = {}) {
  const token = sessionStorage.getItem(SESSION_KEY);
  const headers = new Headers(options.headers);
  if (token && path !== "/api/v1/agent/login") headers.set("Authorization", "Bearer " + token);
  const response = await fetch(path, {
    ...options, headers, credentials: "omit", redirect: "error",
    mode: "same-origin", signal: AbortSignal.timeout(30000),
  });
  if (response.status === 401) {
    sessionStorage.removeItem(SESSION_KEY);
    throw Error("登录已过期，请从 Teshi 重新打开助手。");
  }
  return response;
}

async function post(body, path = "/api/v1/agent") {
  const response = await request(path, {
    method: "POST", headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
  const data = await response.json().catch(() => null);
  if (!response.ok || data?.error)
    throw Error((data?.error || data?.message || "请求失败 HTTP " + response.status)
      + (data?.operation_id ? " · 诊断 ID " + data.operation_id : ""));
  return data;
}

export async function authenticate(ticket) {
  document.title = "Teshi · 个人助手";
  document.documentElement.lang = "zh-CN";
  if (ticket) {
    const {token} = await post({ticket}, "/api/v1/agent/login");
    if (!token) throw Error("无法建立助手会话。");
    sessionStorage.setItem(SESSION_KEY, token);
  } else await post({op:"status"});
}

function readImage(file, metadata) {
  return new Promise((resolve,reject) => {
    const reader = new FileReader();
    reader.onerror = () => reject(Error("无法读取图片"));
    reader.onload = () => resolve({...metadata,media_type:file.type,data_base64:reader.result.split(",")[1]});
    reader.readAsDataURL(file);
  });
}

function composer() {
  const form=document.createElement("form");
  form.id="compose";
  form.innerHTML=`
  <style>
    #compose { position:fixed; inset:auto 0 0; z-index:3; background:#f6f8f6; height:146px; color:#1a3433;
      padding:0 12px 16px; font:14px/1.4 system-ui,sans-serif; }
    #compose .box { background:white; border:1px solid #bfd0c9; border-radius:16px; padding:10px;
      position:relative; width:min(740px,100%); margin:auto; box-shadow:0 4px 18px #1539320b; }
    #compose .box:focus-within { border-color:#398578; }
    #compose textarea { outline:0; border:0; font:16px/1.45 system-ui,sans-serif; display:block;
      resize:none; width:100%; height:66px; color:#1a3433; padding:2px 6px; }
    #compose footer {display:flex; align-items:center; gap:6px; margin-top:6px;}
    #compose button,#compose select {font:inherit; cursor:pointer; background:#edf3ef; border:none;
      border-radius:8px; padding:7px 9px; color:#26544e;}
    #compose button:hover { background:#dff1e9; }
    #compose .send { background:#006858; color:white; padding:7px 18px; }
    #compose .send:hover {background:#004a40}
    #compose :disabled {opacity:.5;cursor:wait}
    #compose output { flex:1; min-width:0; color:#a73c31; font-size:12px; overflow:auto; max-height:36px; }
    #compose aside { position:absolute; bottom:100%; left:0; max-height:180px; overflow:auto;
      border-radius:12px; background:white; padding:8px; box-shadow:0 6px 24px #15393226; }
    #compose aside button {display:block; width:100%; margin:2px; text-align:left;}
    #compose .files { display:flex; gap:4px; position:absolute; bottom:100%; right:0; }
    #compose .files button {max-width:22vw; overflow:hidden; text-overflow:ellipsis; white-space:nowrap;}
    #compose .files button::before {content:"× "; color:#a73c31}
    @media(max-width:460px) { #compose output:not(:empty) { position:absolute; bottom:100%; background:white; padding:4px; } #compose .send { margin-left:auto; } }
  </style>
  <div class="box">
    <div class="files"></div>
    <aside hidden aria-label="项目补全"></aside>
    <textarea aria-label="消息" placeholder="发送消息，@ 选择项目，Shift + Enter 换行"></textarea>
    <footer>
      <input type="file" hidden multiple accept="image/png,image/jpeg,image/webp,image/gif">
      <button type="button" class="upload">＋ 图片</button>
      <output role="status"></output>
      <select aria-label="执行方式"><option value="queue">排队追问</option><option value="steer">立即插话</option></select>
      <button type="submit" class="send">发送</button>
    </footer>
  </div>`;
  document.body.append(form);
  return form;
}

export async function launch(run,ready,error) {
  const font = await request("./cjk.ttf").then(r=>r.ok ? r.arrayBuffer() : null).catch(()=>null);
  const loadImage = async id => {
    const response = await request("/api/v1/media/chat-images/" + encodeURIComponent(id));
    if (!response.ok) throw Error("图片不可用");
    return response.arrayBuffer();
  };
  let focus=null, generation=0, refreshing=false, dirty=true, update, busy=false;
  let sessions=[], aliases=[], files=[], lastState, epoch, lastRefresh=0;
  let form,input,choices,output,mode;
  const drafts=new Map();
  const captureMetadata=new WeakMap();
  const errors=e=>{ output.textContent=e.message||String(e); };
  function paint(state) {
    const revision=generation;
    const value=JSON.stringify(state);
    function attempt() {
      if (revision===generation && !update(value)) requestAnimationFrame(attempt);
    }
    attempt();
  }
  async function refresh() {
    if (refreshing) { dirty=true; return; }
    refreshing=true;
    const revision=generation, force=dirty;
    dirty=false;
    try {
      const status=await post({op:"status"});
      const signature=JSON.stringify(status);
      const focused=status.sessions?.find(s=>s.id===focus);
      if (focused?.status==="error" && focused.diagnostic_operation_id && !busy)
        output.textContent="任务失败 · 诊断 ID "+focused.diagnostic_operation_id;
      // Some timeline additions do not increment the delivery event sequence.
      if (!force && signature===lastState && focused?.status!=="running" && performance.now()-lastRefresh<6000) return;
      const history=await post({op:"history",session:focus});
      if (revision!==generation) return;
      sessions=status.sessions||[];
      aliases=Array.from(new Set([...(status.projects||[]),...sessions.map(s=>s.alias)].filter(Boolean)));
      paint({...status,...history,focus,online:true});
      lastState=signature;
      lastRefresh=performance.now();
      epoch=status.epoch;
    } catch(e) {
      if(revision!==generation) return;
      paint({sessions,focus,online:false});
      errors(e);
      lastState=undefined;
    } finally {
      refreshing=false;
      if (dirty) queueMicrotask(refresh);
    }
  }
  function invalidate() { dirty=true; refresh(); }
  function changeFocus(session) {
    if (busy) return;
    drafts.set(focus,{text:input.value,files});
    focus=session;
    generation++;
    input.value=drafts.get(focus)?.text||"";
    files=drafts.get(focus)?.files||[];
    renderFiles();
    input.placeholder=focus ? "发送至 " + (sessions.find(s=>s.id===focus)?.title||focus) : "发送消息，@ 选择项目，Shift + Enter 换行";
    choices.hidden=true;
    mode.value="queue";
    output.textContent="";
    paint({sessions,focus,online:true});
    invalidate();
    input.focus();
  }
  async function action(raw) {
    const body=JSON.parse(raw);
    if(body.op==="focus") return changeFocus(body.session);
    try {
      await post({...body,epoch});
      output.textContent="";
      invalidate();
    } catch(e) { errors(e); }
  }
  function renderFiles() {
    const tray=form.querySelector(".files");
    tray.replaceChildren();
    files.forEach((file,index)=>{
      const btn=document.createElement("button");
      btn.type="button";
      btn.textContent=file.name;
      btn.title="移除 "+file.name;
      btn.onclick=()=>{ if(!busy){files.splice(index,1);renderFiles();} };
      tray.append(btn);
    });
  }
  function attach(values, source) {
    if(busy) return;
    const incoming=Array.from(values);
    if(incoming.some(f=>!["image/jpeg","image/png","image/webp","image/gif"].includes(f.type))) {
      output.textContent="仅支持 PNG、JPEG、WebP 和 GIF"; return;
    }
    const next=files.concat(incoming);
    if(next.length>4 || next.reduce((n,f)=>n+f.size,0)>10*1024*1024) {
      output.textContent="最多 4 张，共 10 MiB"; return;
    }
    for (const file of incoming) captureMetadata.set(file, {source,attachment_id:diagnosticId()});
    files=next;
    output.textContent="";
    renderFiles();
  }
  function suggest() {
    choices.replaceChildren();
    const match=input.value.slice(0,input.selectionStart).match(/(?:^|\s)@([^\s@]*)$/u);
    if(match && !focus) {
      const end=input.selectionStart;
      for(const name of aliases.filter(n=>n.toLowerCase().startsWith(match[1].toLowerCase())).slice(0,8)) {
        const btn=document.createElement("button");
        btn.type="button";
        btn.textContent="@"+name;
        btn.onclick=()=>{
          input.setRangeText(name+" ",end-match[1].length,end,"end");
          input.focus();
          choices.hidden=true;
        };
        choices.append(btn);
      }
    }
    choices.hidden=!choices.childElementCount;
  }
  function mount(callback) {
    update=callback;
    form=composer();
    input=form.querySelector("textarea");
    output=form.querySelector("output");
    choices=form.querySelector("aside");
    mode=form.querySelector("select");
    const picker=form.querySelector("input");
    form.querySelector(".upload").onclick=()=>picker.click();
    picker.onchange=()=>{attach(picker.files,"picker");picker.value="";};
    input.addEventListener("input",suggest);
    input.onpaste=e=>{
      if (e.clipboardData.files.length) {e.preventDefault();attach(e.clipboardData.files,"paste");}
    };
    window.addEventListener("dragover",e=>e.preventDefault(),true);
    window.addEventListener("drop",e=>{e.preventDefault();e.stopPropagation();attach(e.dataTransfer.files,"drop");},true);
    input.onkeydown=e=>{
      if (e.isComposing || e.keyCode===229) return;
      if(e.key==="Escape") choices.hidden=true;
      if(e.key==="Enter" && !e.shiftKey) {
        e.preventDefault();
        if(!choices.hidden) choices.firstElementChild.click();
        else form.requestSubmit();
      }
    };
    form.onsubmit=async e=>{
      e.preventDefault();
      if(busy || !(input.value.trim()||files.length)) return;
      busy=true;
      output.textContent="";
      for (const el of form.elements) el.disabled=true;
      const operation_id=diagnosticId();
      try {
        const images=await Promise.all(files.map(async file=>{
          const metadata=captureMetadata.get(file);
          try {
            return await readImage(file,metadata);
          } catch(e) {
            await post({op:"image_read_failed",operation_id,...metadata}).catch(()=>{});
            throw e;
          }
        }));
        const reply=await post({op:"send",operation_id,session:focus,text:input.value,mode:mode.value,images,epoch});
        if (reply.operation_id) output.textContent="诊断 ID "+reply.operation_id;
        input.value="";
        files=[];
        renderFiles();
        mode.value="queue";
        choices.hidden=true;
        invalidate();
      } catch(e) {
        const message=e.message||String(e);
        errors(Error(message.includes(operation_id) ? message : message+" · 诊断 ID "+operation_id));
      }
      finally {
        busy=false;
        for(const el of form.elements) el.disabled=false;
        input.focus();
      }
    };
    ready();
    input.focus();
    refresh();
    setInterval(()=>{ if(!document.hidden&&!refreshing) refresh(); },950);
    document.addEventListener("visibilitychange",()=>{if(!document.hidden)invalidate();});
  }
  // Wait until GPUI has released the window borrow before focusing the IME.
  run(callback=>queueMicrotask(()=>mount(callback)),error,
    raw=>queueMicrotask(()=>action(raw)),loadImage,new Uint8Array(font||0));
}
