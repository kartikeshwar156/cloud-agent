"""Shows the size of its VM, and can use up all its memory (to test --memory and the warning)."""

import json
import os
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

hog = []


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path == "/eat":
            while True:  # until Linux kills this process
                hog.append(b"x" * 10_000_000)
        mem_mb = int(open("/proc/meminfo").readline().split()[1]) // 1024
        body = json.dumps({"memory_mb": mem_mb, "cpus": os.cpu_count()}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(body)


ThreadingHTTPServer(("0.0.0.0", int(os.environ.get("PORT", "8000"))), Handler).serve_forever()
