"""A pretend Bitbucket (Cloud and Data Center) for the tests. POST /set changes what it answers."""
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
    def do_POST(self):
        if self.path != "/set":
            n = int(self.headers.get("Content-Length") or 0)
            want = "Bearer dc" if self.path.startswith("/rest/") else CLOUD
            if self.headers.get("Authorization") != want: return self.out(401, {})
            R.setdefault("merges", []).append([self.path, self.rfile.read(n).decode()])
            r = R.get("POST " + self.path.split("?")[0], {"_code": 404})
            R.update(r.get("_then", {}))
            return self.out(r["_code"], r.get("_body", {}), r.get("_headers", {}))
        R.update(json.loads(self.rfile.read(int(self.headers["Content-Length"])))); self.out(200, {})
    def do_GET(self):
        p = self.path.split("?")[0]
        if p == "/evil": R["evil_auth"] = self.headers.get("Authorization"); return self.out(200, {"state": "OPEN"})
        if p == "/dump": return self.out(200, R)
        want = "Bearer dc" if p.startswith("/rest/") else CLOUD
        if self.headers.get("Authorization") != want: return self.out(401, {})
        r = R.get(p)
        if r is None: return self.out(404, {})
        if isinstance(r, dict) and "_code" in r: return self.out(r["_code"], {}, r.get("_headers", {}))
        self.out(200, r)
ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), H).serve_forever()
