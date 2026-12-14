"""Standard-library-only app, so it runs on the base rootfs without pip installs."""

import json
import os
import socket
import time
from http.server import BaseHTTPRequestHandler, HTTPServer

START = time.time()
PORT = int(os.environ.get("PORT", "8000"))


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        body = json.dumps(
            {
                "message": "Hello from a cloud-agent microVM!",
                "hostname": socket.gethostname(),
                "uptime_seconds": round(time.time() - START, 1),
                # Shows whether the platform injected a database, without leaking the secret.
                "database_configured": bool(os.environ.get("DATABASE_URL")),
            }
        ).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


print(f"listening on 0.0.0.0:{PORT}", flush=True)
HTTPServer(("0.0.0.0", PORT), Handler).serve_forever()
