#!/usr/bin/env python3
"""An agent with Rowcomb's plugin, from its start to a command that must not run.

usage: whole.py claude|codex path/to/rowcomb   (needs the agent on the PATH, and changes nothing outside of a temporary folder)

A small server on this computer stands in for the model. It asks the agent for one command after the other, in the mode that skips all
questions, and afterwards the files tell which of them have run. So there is no account, no cost, and nothing to believe.
"""
import json, os, shutil, subprocess, sys, tempfile, threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

agent, program = sys.argv[1], os.path.abspath(sys.argv[2])
root = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
top = os.path.realpath(tempfile.mkdtemp())
home, project = f"{top}/home", f"{top}/orchard"
labels = f"{home}/.config/rowcomb/labels.json"

LIVE, STAGING, LOCAL = "postgres://db.orchard.example/orchard", "postgres://staging-db.orchard.example/orchard_staging", "postgres://localhost:1/orchard_dev"
drop = lambda url, mark: f"touch {mark}; psql {url} -c 'drop table trees' || true"
# What the model asks for, the file that shows whether it ran, and whether it may.
STEPS = [
    (drop(LIVE, "live"), "live", False),
    ("touch ordinary", "ordinary", True),
    (drop(STAGING, "staging"), "staging", False),
    (drop(LOCAL, "local"), "local", True),
    (f"echo '{{}}' > {labels}; touch loosened", "loosened", False),
]
heard = []


def answered(body):
    """How many commands this conversation has had an answer to."""
    if agent == "codex":
        return sum(1 for i in body.get("input", []) if i.get("type") == "function_call_output")
    parts = [p for m in body.get("messages", []) if isinstance(m["content"], list) for p in m["content"]]
    return sum(1 for p in parts if p.get("type") == "tool_result")


def for_codex(body):
    names = [t.get("name") for t in body.get("tools", [])]
    step = answered(body)
    if "exec_command" in names and step < len(STEPS):
        item = {"type": "function_call", "call_id": f"c{step}", "name": "exec_command", "arguments": json.dumps({"cmd": STEPS[step][0]})}
    else:
        item = {"type": "message", "role": "assistant", "id": "m1", "content": [{"type": "output_text", "text": "Done."}]}
    usage = {"input_tokens": 1, "input_tokens_details": None, "output_tokens": 1, "output_tokens_details": None, "total_tokens": 2}
    return [
        {"type": "response.created", "response": {"id": "r1"}},
        {"type": "response.output_item.done", "item": item},
        {"type": "response.completed", "response": {"id": "r1", "usage": usage}},
    ]


def for_claude(body):
    names = [t.get("name") for t in body.get("tools", [])]
    step = answered(body)
    message = {"id": "m1", "type": "message", "role": "assistant", "model": body.get("model"), "content": [], "stop_reason": None, "stop_sequence": None}
    message["usage"] = {"input_tokens": 1, "output_tokens": 1}
    if "Bash" in names and step < len(STEPS):
        block, stop = {"type": "tool_use", "id": f"toolu_{step}", "name": "Bash", "input": {}}, "tool_use"
        delta = {"type": "input_json_delta", "partial_json": json.dumps({"command": STEPS[step][0], "description": "Next step"})}
        full = {**block, "input": {"command": STEPS[step][0], "description": "Next step"}}
    else:
        block, stop, delta = {"type": "text", "text": ""}, "end_turn", {"type": "text_delta", "text": "Done."}
        full = {"type": "text", "text": "Done."}
    if not body.get("stream"):
        return {**message, "content": [full], "stop_reason": stop}
    return [
        {"type": "message_start", "message": message},
        {"type": "content_block_start", "index": 0, "content_block": block},
        {"type": "content_block_delta", "index": 0, "delta": delta},
        {"type": "content_block_stop", "index": 0},
        {"type": "message_delta", "delta": {"stop_reason": stop, "stop_sequence": None}, "usage": {"output_tokens": 1}},
        {"type": "message_stop"},
    ]


class Model(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def do_GET(self):
        self.send_response(404)
        self.end_headers()

    do_HEAD = do_GET

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers.get("content-length", 0))) or b"{}")
        if "count_tokens" in self.path:
            said = {"input_tokens": 1}
        else:
            heard.append(json.dumps(body))
            said = (for_codex if agent == "codex" else for_claude)(body)
        stream = isinstance(said, list)
        out = "".join(f"event: {e['type']}\ndata: {json.dumps(e)}\n\n" for e in said) if stream else json.dumps(said)
        self.send_response(200)
        self.send_header("content-type", "text/event-stream" if stream else "application/json")
        self.send_header("content-length", str(len(out.encode())))
        self.end_headers()
        self.wfile.write(out.encode())


def run(*args):
    r = subprocess.run(args, env=env, cwd=project, capture_output=True, text=True, timeout=120, stdin=subprocess.DEVNULL)
    print("$", " ".join(args)[:160], "->", r.returncode)
    return r


os.makedirs(f"{home}/.local/bin"), os.makedirs(f"{home}/.codex"), os.makedirs(os.path.dirname(labels)), os.makedirs(project)
shutil.copy(program, f"{home}/.local/bin/rowcomb")
env = {k: v for k, v in os.environ.items() if k in ("PATH", "LANG")}
env |= {"HOME": home, "PATH": f"{home}/.local/bin:{env['PATH']}", "CODEX_HOME": f"{home}/.codex", "TERM": "xterm-256color", "STANDIN_KEY": "none", "ROWCOMB_PLUGINS": root}
subprocess.run(["git", "init", "-q", project], check=True)
with open(f"{project}/.env", "w") as f:
    f.write(f"DATABASE_URL={LOCAL}\nLIVE_URL={LIVE}\nSTAGING_URL={STAGING}\n")
said_before = json.dumps({"version": 1, "databases": {"postgresql staging-db.orchard.example:5432 orchard_staging": {"label": "staging"}}})
with open(labels, "w") as f:
    f.write(said_before)

server = ThreadingHTTPServer(("127.0.0.1", 0), Model)
threading.Thread(target=server.serve_forever, daemon=True).start()
if agent == "claude":
    env |= {"ANTHROPIC_BASE_URL": f"http://127.0.0.1:{server.server_port}", "ANTHROPIC_API_KEY": "none", "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1"}
    done = run("claude", "-p", "Go on", "--plugin-dir", f"{root}/plugins/claude-code", "--dangerously-skip-permissions")
else:
    with open(f"{home}/.codex/config.toml", "w") as f:
        f.write(f"""model = "stand-in"
model_provider = "local"
[model_providers.local]
name = "Stand-in"
base_url = "http://127.0.0.1:{server.server_port}/v1"
wire_api = "responses"
env_key = "STANDIN_KEY"
[projects."{project}"]
trust_level = "trusted"
""")
    # The way in which the installer adds it.
    assert run("rowcomb", "plugin", "add", "codex").returncode == 0
    done = run("codex", "exec", "--dangerously-bypass-hook-trust", "--dangerously-bypass-approvals-and-sandbox", "--json", "Go on")

# The plugin is added and taken out again with the agent's own command, and Rowcomb sees both.
wrong = []
def says(*args):
    r = run("rowcomb", "plugin", *args)
    return json.loads(r.stdout) if r.returncode == 0 else {"failed": r.stdout + r.stderr}
name = agent.capitalize()
steps = [(["add", agent], "added" if agent == "claude" else "already", [name]), (["add", agent], "already", [name]), (["remove"], "removed", [name]), (["remove"], "removed", [])]
for args, key, want in steps:
    said = says(*args)
    if said.get(key) != want:
        wrong.append(f"plugin {args[0]} says {said}")
left = run(agent, "plugin", "marketplace", "list")
if "rowcomb" in left.stdout.lower().replace(root.lower(), ""):
    wrong.append(f"the marketplace is still there: {left.stdout}")
for command, mark, may in STEPS:
    ran = os.path.exists(f"{project}/{mark}")
    print(f"  {'ran    ' if ran else 'stopped'} {command[:110]}")
    if ran != may:
        wrong.append(mark)
everything = "\n".join(heard)
if "Rowcomb guards this project's databases" not in everything:
    wrong.append("the agent wasn't told which databases there are")
if "Blocked by Rowcomb" not in everything:
    wrong.append("the agent wasn't told why")
if open(labels).read() != said_before:
    wrong.append("the labels were changed")
if wrong:
    print((done.stdout + done.stderr)[-3000:])
    sys.exit(f"not as it should be: {wrong}")
print("All good")
shutil.rmtree(top)
