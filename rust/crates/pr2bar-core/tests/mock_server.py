"""A pretend Bitbucket (Cloud and Data Center), GitHub and GitLab for the tests. POST /set changes what it answers."""
import json, sys, base64
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
CLOUD = "Basic " + base64.b64encode(b"me@example.com:good").decode()
R = {}
class H(BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def out(self, code, body, headers={}):
        b = json.dumps(body).encode()
        self.send_response(code)
        for k, v in headers.items(): self.send_header(k, v)
        self.send_header("Content-Length", str(len(b))); self.end_headers(); self.wfile.write(b)
    def do_PUT(self): self.do_POST()
    def graphql(self, asked):
        """GitHub answers every query at one address, so routes are named after what was asked. A list is answered one by one."""
        q, v = asked["query"], asked.get("variables", {})
        key = "GQL search" if "search(" in q else "GQL viewer" if "viewer {" in q else "GQL enqueue" if "enqueuePullRequest" in q else "GQL update" if "updatePullRequestBranch" in q else "GQL close" if "closePullRequest" in q else "GQL %s/%s/%s%s" % (v["owner"], v["name"], v["number"], " " + v["after"] if "after" in v else "")
        if key in ("GQL enqueue", "GQL update", "GQL close"): R.setdefault("merges", []).append([key, json.dumps(v)])
        if key == "GQL search": R["searched"] = v
        R["asked " + key] = R.get("asked " + key, 0) + 1
        r = R.get(key, {"data": {"repository": None}, "errors": [{"type": "NOT_FOUND", "message": "Could not resolve"}]})
        if isinstance(r, list): r = r.pop(0) if len(r) > 1 else r[0]
        R.update(r.get("_then") or {})
        self.out(r.get("_code", 200), {k: x for k, x in r.items() if k[0] != "_"} or r.get("_body", {}), r.get("_headers", {}))
    def do_POST(self):
        if self.path != "/set":
            n = int(self.headers.get("Content-Length") or 0)
            want = "Bearer dc" if self.path.startswith("/rest/") else "Bearer gl" if self.path.startswith("/api/") else "Bearer gh" if self.path == "/graphql" or self.path.startswith("/repos/") else CLOUD
            if self.headers.get("Authorization") != want: return self.out(401, {})
            if self.path == "/graphql": return self.graphql(json.loads(self.rfile.read(n)))
            if self.path == "/api/graphql":
                R["gitlab asked"] = json.loads(self.rfile.read(n))["query"]
                r = R.get("GitLab search", {"_code": 500})
                return self.out(r.get("_code", 200), {k: x for k, x in r.items() if k[0] != "_"})
            R.setdefault("merges", []).append([self.path, self.rfile.read(n).decode()])
            r = R.get("POST " + self.path.split("?")[0], {"_code": 404})
            R.update(r.get("_then") or {})
            return self.out(r["_code"], r.get("_body", {}), r.get("_headers", {}))
        R.update(json.loads(self.rfile.read(int(self.headers["Content-Length"])))); self.out(200, {})
    def do_GET(self):
        p = self.path.split("?")[0]
        if p == "/evil": R["evil_auth"] = self.headers.get("Authorization"); return self.out(200, {"state": "OPEN"})
        if p == "/dump": return self.out(200, R)
        # Atlassian's media server: a signed link, no token. Whether one came anyway is kept, to check it never does.
        if p.startswith("/media/"): R["media auth"] = self.headers.get("Authorization"); return self.out(200, R.get(p, {}))
        want = "Bearer dc" if p.startswith("/rest/") else "Bearer gl" if p.startswith("/api/") else CLOUD
        if self.headers.get("Authorization") != want: return self.out(401, {})
        if "?" in self.path: R["query " + p] = self.path.split("?", 1)[1]
        r = R.get(self.path, R.get(p))
        if r is None: return self.out(404, {})
        if isinstance(r, list) and r and isinstance(r[0], dict) and "_next" in r[0]: r = r.pop(0) if len(r) > 1 else r[0]
        if isinstance(r, dict) and "_code" in r: return self.out(r["_code"], {}, r.get("_headers", {}))
        R["got " + p] = R.get("got " + p, 0) + 1
        self.out(200, r, {"X-AUSERNAME": "me%40corp"} if p.startswith("/rest/") else {})
server = ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), H)
# Port 0 lets the system choose: the port is then printed, so that no other test can take it in between.
print(server.server_address[1], flush=True)
server.serve_forever()
