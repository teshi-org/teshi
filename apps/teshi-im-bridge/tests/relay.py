"""A fake IM and local channel. No connection to a real account or daemon."""
import json
import subprocess
import sys
import tempfile
import threading
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path


def write(path, obj):
    path.write_text(json.dumps(obj), encoding="utf-8")


def read(path):
    return json.loads(path.read_text(encoding="utf-8"))


def adapter(root):
    data = json.load(sys.stdin.buffer)
    assert data["thread"] == "direct" and "token" not in data
    if sys.argv[1] == "pull":
        if data["cursor"] is None:
            print(json.dumps({"cursor": "head", "messages": []}))
        else:
            print(json.dumps(read(root / "in")))
    else:
        assert data["recipient"] == "self"
        with (root / "out").open("a", encoding="utf-8") as output:
            print(json.dumps(data), file=output)
        if (root / "fail").exists():
            sys.exit(1)


if sys.argv[1] in ("pull", "send"):
    adapter(Path(sys.argv[2]))
    sys.exit()

calls = []
epoch = "A"
events = []
approvals = []


class Daemon(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        assert self.path == "/api/v1/agent"
        assert self.headers["Authorization"] == "Bearer scoped"
        req = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        calls.append(req)
        body = {"epoch": epoch, "seq": len(events)}
        if req["op"] == "status":
            body["projects"] = ["pay"]
            body["sessions"] = [
                {"id": "s_old", "alias": "pay", "status": "idle", "queued_count": 0, "settled": True},
                {"id": "s1", "alias": "pay", "status": "running", "queued_count": 0, "settled": False, "approval_mode": "Manual"},
            ]
            body["approvals"] = approvals
        elif req["op"] == "events":
            body["gap"] = req["epoch"] != epoch
            body["events"] = events if body["gap"] else events[req["since"]:]
        elif req["op"] == "queue":
            body["queues"] = [{"session_id": "s1", "alias": "pay", "count": 1, "items": ["queued task"]}]
        elif req["op"] == "history":
            body["messages"] = [{"role": "assistant", "content": "Recent result"}]
            body["partial_response"] = ""
        else:
            assert req["epoch"] == epoch and len(req["request_id"]) == 64
            body["text"] = "Accepted."
        raw = json.dumps(body).encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(raw)))
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(raw)


def entry(key, text, sender="self", thread="direct", direction="inbound"):
    return dict(message_id=key, sender=sender, thread=thread, direction=direction, text=text)


def actions():
    return [c for c in calls if c["op"] not in ("status", "events", "queue", "history")]


with tempfile.TemporaryDirectory() as folder, HTTPServer(("127.0.0.1", 0), Daemon) as server:
    root = Path(folder)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    write(root / "channel", {"port": server.server_port, "token": "scoped"})

    def argv(method):
        return [sys.executable, "-I", str(Path(__file__).resolve()), method, folder]

    write(root / "config", dict(
        channel=str(root / "channel"), state=str(root / "state"),
        owner="self", thread="direct", pull=argv("pull"), send=argv("send"),
    ))

    def poll(*entries, fail=False):
        write(root / "in", {"cursor": "next", "messages": list(entries)})
        result = subprocess.run([sys.argv[1], "--config", root / "config", "--once"],
                                capture_output=True, timeout=60)
        assert (result.returncode != 0) == fail, result.stderr

    def out():
        return [json.loads(s) for s in (root / "out").read_text(encoding="utf-8").splitlines()]

    poll()
    assert read(root / "state")["cursor"] == "head"
    events.append(dict(seq=1, kind="approval_requested", id=1, text="[pay] #1 File edit · src/lib.rs"))
    approvals.append(dict(id=1, session_id="s1", description="Review change"))
    task = 'Show $PATH && "check"; -- %(a)s\nnext line'
    poll(entry("bad", "/ok 1", sender="unknown"), entry("group", task, thread="group"),
         entry("echo", task, direction="outbound"), entry("1", "/status"), entry("2", "/use PAY"),
         entry("3", task), entry("3", "duplicate"), entry("4", "/ok 1"))
    assert len(actions()) == 2 and actions()[0]["text"] == task
    assert actions()[0]["session"] == "s1"
    assert actions()[1]["op"] == "approve" and actions()[1]["allow"] is True
    assert out()[0]["text"].startswith("Approval #1: [pay] File edit · src/lib.rs")
    assert "#1 File edit" not in out()[0]["text"]
    assert "[Manual]" not in out()[1]["text"]
    assert len(out()) == 5
    poll(entry("3", task), entry("5", "/steer test"), entry("5b", "/now"),
         entry("5c", "/help"), entry("5d", "/queue"), entry("5e", "/history 5"),
         entry("5f", "/pop"), entry("5g", "/clear"),
         entry("6", "/stop pay"), entry("7", "/use auto"), entry("7b", "/now pay"),
         entry("8", "next"))
    assert len(actions()) == 9 and actions()[2]["mode"] == "steer"
    assert actions()[3]["op"] == "send_queued_now" and actions()[3]["session"] == "s1"
    assert actions()[4]["op"] == "pop_queue" and actions()[4]["session"] == "s1"
    assert actions()[5]["op"] == "clear_queue" and actions()[5]["session"] == "s1"
    assert actions()[6]["op"] == "stop" and actions()[6]["session"] == "pay"
    assert actions()[7]["op"] == "send_queued_now" and actions()[7]["session"] == "pay"
    assert "session" not in actions()[8]
    sent_texts = [item["text"] for item in out()]
    assert any("Commands:" in text for text in sent_texts)
    assert any("pay (1 queued):" in text and "1. queued task" in text for text in sent_texts)
    assert any("[assistant] Recent result" in text for text in sent_texts)

    # The adapter might fail after sending. The retry carries the same delivery ID.
    events.append(dict(seq=2, kind="turn_completed", text="Done"))
    (root / "fail").touch()
    poll(fail=True)
    assert read(root / "state")["seq"] == 1
    (root / "fail").unlink()
    poll()
    assert out()[-1] == out()[-2] and out()[-1]["text"] == "Done"

    # Retrying the IM reply does not replay a daemon mutation.
    (root / "fail").touch()
    poll(entry("9", "one attempt"), fail=True)
    (root / "fail").unlink()
    poll(entry("9", "one attempt"))
    assert out()[-1] == out()[-2] and len(actions()) == 10

    # Reused daemon decision number receives a new mobile ID without leaking stale `#1`.
    epoch = "B"
    events.pop()
    poll(entry("10", "/ok 1"), entry("11", "/no 2"))
    assert len(actions()) == 11 and actions()[-1]["allow"] is False
    assert actions()[-1]["epoch"] == "B" and actions()[-1]["id"] == 1
    assert any(
        item["text"].startswith("Approval #2: [pay] File edit · src/lib.rs")
        and "#1" not in item["text"]
        for item in out()
    )
    assert "scoped" not in (root / "state").read_text(encoding="utf-8")
    server.shutdown()
