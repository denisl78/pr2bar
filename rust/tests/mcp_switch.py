"""Acts as an agent: talks to `pr2bar --mcp` over pipes while its program is updated underneath it.

The MCP server should switch itself to the updated program between two requests: same process, same pipes,
same session. Linux only. Make two builds that report different versions, then run:

    python3 rust/tests/mcp_switch.py <build A> <build B>

For example, A from `cargo build`, and B from the same code with `version` in rust/Cargo.toml set to 9.9.9-test,
built with CARGO_TARGET_DIR=/tmp/b.
"""
import json, os, shutil, subprocess, sys, tempfile
builds = {"A": sys.argv[1], "B": sys.argv[2]}
base = tempfile.mkdtemp(prefix="pr2bar-switch-"); prog = f"{base}/bin/pr2bar"; home = f"{base}/home"
shutil.rmtree(f"{base}/bin", ignore_errors=True); shutil.rmtree(home, ignore_errors=True); os.makedirs(f"{base}/bin")
def install(version):  # the way dpkg does it: a new file renamed over the old one
    shutil.copy(builds[version], prog + ".new"); os.chmod(prog + ".new", 0o755); os.replace(prog + ".new", prog)
install("A")
env = dict(os.environ, PR2BAR_HOME=home, CLAUDE_CODE_SESSION_ID="4721a313-bd20-426e-b9c5-24ebcb598a52")
server = subprocess.Popen([prog, "--mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, env=env, text=True, bufsize=1)
pid = server.pid; ids = iter(range(1, 100))
def send(*requests):  # several at once, in one write, to test requests already waiting
    out = []
    for method, params in requests:
        out.append(json.dumps({"jsonrpc": "2.0", "id": next(ids), "method": method, "params": params}))
    server.stdin.write("\n".join(out) + "\n"); server.stdin.flush()
    return [json.loads(server.stdout.readline()) for _ in requests]
version = lambda: send(("initialize", {}))[0]["result"]["serverInfo"]["version"]
tool = lambda name, args: json.loads(send(("tools/call", {"name": name, "arguments": args}))[0]["result"]["content"][0]["text"])
exe = lambda: os.readlink(f"/proc/{pid}/exe")
check = lambda ok, what: print(("  ok    " if ok else "  FAIL  ") + what) or ok
results = []

print("1. Started as A")
first = version()
print(f"  ..    answers as {first} (pid {pid})")
added = tool("add_prs", {"links": ["https://github.com/acme/web/pull/7"]})
results.append(check(added["added"] == 1, "adds a pull request"))

print("2. Updated to B underneath it")
install("B")
results.append(check(exe().endswith("(deleted)"), f"its program now shows as deleted: {exe()}"))
listed = tool("list_prs", {})
results.append(check(listed["groups"][0]["prs"][0]["url"].endswith("/pull/7"), "the next request is answered"))
results.append(check(server.poll() is None and exe() == prog, f"same process {pid}, now running {exe()}"))
second = version()
results.append(check(second != first, f"and answers as the new version, {second}"))
results.append(check(listed["groups"][0]["prs"][0].get("session_linked") == "this session", "the session it belongs to is kept"))

print("3. Updated back to A, with two requests sent at once")
install("A")
both = send(("tools/call", {"name": "list_prs", "arguments": {}}), ("initialize", {}))
results.append(check([r["id"] for r in both] == [5, 6] and all("result" in r for r in both), "both requests are answered, in order"))
results.append(check(both[1]["result"]["serverInfo"]["version"] == first, "it switched once nothing else was waiting"))
results.append(check(server.poll() is None and not exe().endswith("(deleted)"), f"still process {pid}"))

print("4. The agent closes the connection")
server.stdin.close(); server.wait(timeout=5)
results.append(check(server.returncode == 0, "the server ends cleanly"))
shutil.rmtree(base, ignore_errors=True)
print(f"\n{sum(results)} of {len(results)} passed")
sys.exit(0 if all(results) else 1)
