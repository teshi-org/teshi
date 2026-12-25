//! End-to-end checks on a private daemon, synthetic projects and a fake ACP child.
use reqwest::blocking::Client;
use serde_json::{Value, json};
use std::{
    fs,
    process::Command,
    time::{Duration, Instant},
};
use teshi_agent_daemon::load_manifest;

struct Fixture(tempfile::TempDir);
impl Fixture {
    fn command(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_teshi"));
        let root = self.0.path();
        cmd.current_dir(root)
            .env("TESHI_AGENT_DAEMON_DIR", root.join("daemon"))
            .env("TESHI_SESSION_DIR", root.join("sessions"))
            .env("TESHI_APP_DATA_DIR", root.join("app"))
            .env("TESHI_WORKSPACES_DIR", root.join("workspaces"))
            .env("TESHI_NO_CHAT_TITLES", "1")
            .env(
                "TESHI_ACP_PROGRAM",
                if cfg!(windows) { "python" } else { "python3" },
            )
            .env(
                "TESHI_ACP_ARGS_JSON",
                json!([root.join("fixture.py")]).to_string(),
            )
            .env("TESHI_ACP_PERMISSION_POLICY", "manual");
        cmd
    }
    fn run(&self, args: &[&str]) -> String {
        let result = self.command().args(args).output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        String::from_utf8(result.stdout).unwrap().trim().to_owned()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.command().args(["daemon", "stop"]).output();
    }
}

fn wait(mut condition: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(15);
    while !condition() {
        assert!(Instant::now() < end, "timed out waiting for daemon");
        std::thread::sleep(Duration::from_millis(70));
    }
}

#[test]
fn personal_assistant_two_projects_steer_approval_media_and_channel() {
    let f = Fixture(tempfile::tempdir().unwrap());
    let root = f.0.path();
    fs::write(root.join("fixture.py"),r#"
import json,sys,os
def send(**kw):
    print(json.dumps(dict(jsonrpc="2.0",**kw)),flush=True)
def chunk(**kw):
    send(method="session/update",params=dict(sessionId="test",update=dict(sessionUpdate="agent_message_chunk",content=kw)))
def complete(id):
    send(id=id,result=dict(stopReason="end_turn"))
for line in sys.stdin:
    m=json.loads(line)
    method=m.get("method")
    i=m.get("id")
    if method=="initialize": send(id=i,result=dict(protocolVersion=1,agentCapabilities=dict(promptCapabilities=dict(image=True))))
    elif method=="session/new":
        project=os.path.basename(m["params"]["cwd"])
        send(id=i,result=dict(sessionId="test"))
    elif method=="session/cancel": send(id=pending,result=dict(stopReason="cancelled"))
    elif method=="session/prompt":
        prompt=m["params"]["prompt"][0]["text"]
        pending=i
        if "wait-for-steer" in prompt: chunk(type="text",text="in progress")
        elif "need-approval" in prompt:
            send(id=91,method="session/request_permission",params=dict(sessionId="test",options=[dict(optionId="ok",name="Allow once",kind="allow_once")]))
        else:
            chunk(type="text",text=project+" "+prompt)
            chunk(type="image",mimeType="image/png",data="iVBORw0KGgpyZXN0")
            complete(i)
    elif i==91 and "result" in m:
        chunk(type="text",text="permission "+m["result"]["outcome"]["outcome"])
        complete(pending)
"#).unwrap();
    let memory = root.join("sessions/memory");
    fs::create_dir_all(&memory).unwrap();
    let mut index = String::new();
    for alias in ["alpha", "beta"] {
        fs::create_dir(root.join(alias)).unwrap();
        index.push_str(&format!(
            "- {}\n",
            json!({"alias":alias,"path":root.join(alias)})
        ));
    }
    fs::write(memory.join("projects.md"), index).unwrap();
    let status: Value = serde_json::from_str(&f.run(&["agent", "status", "--json"])).unwrap();
    assert!(status["sessions"].as_array().unwrap().is_empty());
    let manifest = load_manifest(&root.join("daemon")).unwrap();
    let host = format!("http://127.0.0.1:{}", manifest.port);
    let url = format!("{host}/api/v1/agent");
    let http = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(8))
        .build()
        .unwrap();
    let api = |body: Value| -> Value {
        let resp = http
            .post(&url)
            .bearer_auth(&manifest.token)
            .json(&body)
            .send()
            .unwrap();
        let code = resp.status();
        let value: Value = resp.json().unwrap();
        assert!(code.is_success(), "{code} {value}");
        value
    };
    let history = |name: &str| api(json!({"op":"history","session":name}));
    assert_eq!(
        api(json!({"op":"send","text":"which one?"}))["session_id"],
        "coordinator"
    );
    f.run(&["agent", "send", "--text", "@alpha wait-for-steer"]);
    wait(|| history("alpha")["partial_response"] == "in progress");
    let steer_reply = api(json!({"op":"send","text":"@alpha adjust","mode":"steer"}));
    assert_eq!(steer_reply["interrupted"], true);
    assert_eq!(steer_reply["queued"], false);
    wait(|| {
        history("alpha")["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["role"] == "assistant" && m["content"].as_str().unwrap().contains("adjust"))
    });
    let alpha_messages = history("alpha")["messages"].as_array().unwrap().clone();
    assert!(
        alpha_messages
            .iter()
            .any(|m| m["role"] == "assistant" && m["content"] == "in progress"),
        "partial output must be preserved as assistant history: {alpha_messages:?}"
    );
    assert!(
        alpha_messages
            .iter()
            .any(|m| m["role"] == "user" && m["content"] == "adjust"),
        "steer prompt must be stored as clean user text without synthetic wrapper: {alpha_messages:?}"
    );
    let batch = api(json!({"op":"events","since":0}));
    let event = batch["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["kind"] == "TurnCompleted")
        .unwrap();
    let image = event["image_ids"][0].as_str().unwrap();
    let media = format!("{host}/api/v1/media/chat-images/{image}");
    assert_eq!(http.get(&media).send().unwrap().status(), 401);
    let image_bytes = http
        .get(&media)
        .bearer_auth(&manifest.token)
        .send()
        .unwrap()
        .bytes()
        .unwrap();
    assert!(image_bytes.starts_with(b"\x89PNG"));
    assert_eq!(
        api(json!({"op":"events","since":batch["seq"]}))["events"],
        json!([])
    );
    assert_eq!(api(json!({"op":"events","epoch":"old"}))["gap"], true);
    let channel = api(json!({"op":"channel"}));
    let remote = channel["token"].as_str().unwrap();
    assert_eq!(
        http.get(&media)
            .bearer_auth(remote)
            .send()
            .unwrap()
            .status(),
        401
    );
    let mobile = |body: Value| {
        http.post(&url)
            .bearer_auth(remote)
            .json(&body)
            .send()
            .unwrap()
    };
    for op in ["web", "history", "channel"] {
        assert_eq!(mobile(json!({"op":op})).status(), 403);
    }
    let events = mobile(json!({"op":"events"})).text().unwrap();
    assert!(!events.contains("in progress") && !events.contains(image));
    api(json!({"op":"send","text":"please ask beta need-approval"}));
    wait(|| api(json!({"op":"status"}))["approvals"][0]["id"] == 1);
    assert_eq!(
        mobile(json!({"op":"approve","id":1,"allow":true})).status(),
        403
    );
    f.run(&["agent", "approve", "1", "--allow"]);
    wait(|| history("beta").to_string().contains("permission selected"));
    assert!(!history("beta").to_string().contains("in progress"));
    let message = json!({"op":"send","session":"alpha","text":"repeat-once","request_id":"first"});
    for _ in 0..2 {
        assert!(mobile(message.clone()).status().is_success())
    }
    wait(|| {
        history("alpha")["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["role"] == "user" && m["content"] == "repeat-once")
            .count()
            == 1
    });
    // Remote channel: queue a follow-up while a turn is running, then fast-track it with send_queued_now.
    assert!(
        mobile(json!({"op":"send","session":"alpha","text":"wait-for-steer","request_id":"run-for-now"}))
            .status()
            .is_success()
    );
    wait(|| history("alpha")["partial_response"] == "in progress");
    let queued_resp = mobile(
        json!({"op":"send","session":"alpha","mode":"queue","text":"fast-track-remote","request_id":"queue-for-now"}),
    );
    assert!(queued_resp.status().is_success());
    let queued_body: Value = queued_resp.json().unwrap();
    assert_eq!(queued_body["queued"], true);
    let now_resp =
        mobile(json!({"op":"send_queued_now","session":"alpha","request_id":"send-now"}));
    assert!(now_resp.status().is_success());
    let now_body: Value = now_resp.json().unwrap();
    assert_eq!(now_body["sent"], true);
    assert_eq!(now_body["interrupted"], true);
    wait(|| {
        history("alpha")["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| {
                m["role"] == "assistant"
                    && m["content"].as_str().unwrap().contains("fast-track-remote")
            })
    });
    let dist = root.join("dist");
    fs::create_dir(&dist).unwrap();
    for file in ["index.html", "assistant.js"] {
        fs::write(dist.join(file), "test").unwrap()
    }
    let launch = api(json!({"op":"web","dist":dist}));
    let ticket = launch["url"]
        .as_str()
        .unwrap()
        .split_once("#ticket=")
        .unwrap()
        .1;
    let login = || {
        http.post(format!("{url}/login"))
            .json(&json!({"ticket":ticket}))
            .send()
            .unwrap()
    };
    let response = login();
    let browser: Value = response.json().unwrap();
    let token = browser["token"].as_str().unwrap();
    assert_eq!(login().status(), 401);
    assert!(
        http.get(&media)
            .bearer_auth(token)
            .send()
            .unwrap()
            .status()
            .is_success()
    );
    assert_eq!(
        http.post(&url)
            .bearer_auth(token)
            .header("origin", "http://untrusted.example")
            .json(&json!({"op":"status"}))
            .send()
            .unwrap()
            .status(),
        401
    );
    assert!(memory.join("profile.md").exists());
    wait(|| {
        fs::read_dir(memory.join("episodes"))
            .unwrap()
            .next()
            .is_some()
    });
    assert!(
        !f.run(&["agent", "events", "--once", "--jsonl"])
            .contains("StreamDelta")
    );
}

#[test]
fn diagnostics_identify_acp_startup_image_rejection_and_steer_without_reply() {
    let fixture = Fixture(tempfile::tempdir().unwrap());
    let root = fixture.0.path();
    fs::write(root.join("fixture.py"), r#"
import json
import pathlib
import sys
import time

def send(**payload):
    print(json.dumps(dict(jsonrpc="2.0", **payload)), flush=True)

for line in sys.stdin:
    msg = json.loads(line)
    method = msg.get("method")
    req = msg.get("id")
    if method == "initialize":
        if pathlib.Path("exit-at-initialize").exists():
            print("fatal startup failed TOKEN=diagnostics-secret-marker", file=sys.stderr, flush=True)
            sys.exit(37)
        send(id=req, result=dict(protocolVersion=1, agentCapabilities=dict(promptCapabilities=dict(image=False))))
    elif method == "session/new":
        send(id=req, result=dict(sessionId="diagnostics-session"))
    elif method == "session/cancel":
        send(id=pending, result=dict(stopReason="cancelled"))
    elif method == "session/prompt":
        pending = req
        text = msg["params"]["prompt"][0]["text"]
        if "private-active-marker" in text and "private-steer-marker" not in text:
            send(method="session/update", params=dict(sessionId="diagnostics-session",
                update=dict(sessionUpdate="agent_message_chunk",
                            content=dict(type="text", text="private-response-marker"))))
        else:
            if "private-steer-marker" in text:
                # Model a completed turn with no output, past the one-second retry window.
                time.sleep(1.2)
            send(id=req, result=dict(stopReason="end_turn"))
"#).unwrap();
    let memory = root.join("sessions/memory");
    fs::create_dir_all(&memory).unwrap();
    for name in ["broken", "image", "working"] {
        fs::create_dir(root.join(name)).unwrap();
    }
    fs::write(root.join("broken/exit-at-initialize"), "").unwrap();
    fs::write(
        memory.join("projects.md"),
        format!(
            "- {}\n- {}\n- {}\n",
            json!({"alias":"broken","path":root.join("broken")}),
            json!({"alias":"image","path":root.join("image")}),
            json!({"alias":"working","path":root.join("working")}),
        ),
    )
    .unwrap();
    fixture.run(&["agent", "status", "--json"]);
    let manifest = load_manifest(&root.join("daemon")).unwrap();
    let api = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(8))
        .build()
        .unwrap();
    let post = |request: Value| -> Value {
        api.post(format!("http://127.0.0.1:{}/api/v1/agent", manifest.port))
            .bearer_auth(&manifest.token)
            .json(&request)
            .send()
            .unwrap()
            .json()
            .unwrap()
    };
    let send = |request: Value| {
        let reply = post(request);
        reply["operation_id"]
            .as_str()
            .unwrap_or_else(|| panic!("{reply}"))
            .to_owned()
    };
    let diagnostics = |operation: &str| -> Vec<Value> {
        let result = fixture.run(&["diagnostics", "show", operation, "--json"]);
        for secret in [
            "diagnostics-secret-marker",
            "private-active-marker",
            "private-response-marker",
            "private-steer-marker",
        ] {
            assert!(!result.contains(secret), "diagnostics retained content");
        }
        serde_json::from_str(&result).unwrap()
    };

    let broken = send(json!({"op":"send","text":"@broken diagnose"}));
    wait(|| {
        diagnostics(&broken)
            .iter()
            .any(|event| event["stage"] == "turn_failed")
    });
    let events = diagnostics(&broken);
    assert!(
        events
            .iter()
            .any(|event| event["rpc_method"] == "initialize"
                && event["rpc_id"] == 1
                && event["error_code"] == "process_exited")
    );
    assert!(events.iter().any(|event| {
        event["exit_code"] == 37
            && event["build_version"].is_string()
            && event["stderr_tail"]
                .to_string()
                .contains("fatal startup failed")
    }));

    let attachment = "0000000000001234";
    let image = send(json!({"op":"send","text":"@image inspect attached file",
        "images":[{"media_type":"image/png","data_base64":"iVBORw0KGgpyZXN0","source":"paste","attachment_id":attachment}]}));
    wait(|| {
        diagnostics(&image)
            .iter()
            .any(|event| event["error_code"] == "capability_unsupported")
    });
    let events = diagnostics(attachment);
    assert!(
        events
            .iter()
            .any(|event| event["source"] == "paste" && event["attachment_id"] == attachment)
    );
    assert!(
        events
            .iter()
            .any(|event| event["error_code"] == "capability_unsupported")
    );

    let old = send(json!({"op":"send","text":"@working private-active-marker"}));
    wait(|| {
        diagnostics(&old)
            .iter()
            .any(|event| event["stage"] == "first_output")
    });
    let steer = send(json!({"op":"send","text":"@working private-steer-marker","mode":"steer"}));
    wait(|| {
        diagnostics(&steer).iter().any(|event| {
            event["operation_id"] == steer
                && event["stage"] == "completed"
                && event["outcome"] == "no_output"
        })
    });
    let events = diagnostics(&steer);
    assert!(
        events
            .iter()
            .any(|event| event["stage"] == "cancel_ack" && event["stop_reason"] == "cancelled")
    );
    assert!(
        events
            .iter()
            .any(|event| event["operation_id"] == old && event["stage"] == "first_output")
    );
    assert!(
        !events
            .iter()
            .any(|event| event["operation_id"] == steer && event["stage"] == "first_output")
    );
    assert!(
        events
            .iter()
            .any(|event| event["operation_id"] == steer && event["stage"] == "dispatched_to_acp")
    );
}
