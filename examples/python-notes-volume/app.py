"""A notes app that keeps its data in a SQLite file on the app volume.

    ca create notes examples/python-notes-volume
    ca volume notes add /data
    ca deploy notes

GET /            all notes
GET /add?text=x  add one
"""

import json
import os
import sqlite3
from http.server import BaseHTTPRequestHandler, HTTPServer
from urllib.parse import parse_qs, urlparse

DATA = os.environ.get("DATA_DIR", "/data")


def query(sql, *args):
    with sqlite3.connect(os.path.join(DATA, "notes.db")) as db:
        db.execute("CREATE TABLE IF NOT EXISTS notes (id INTEGER PRIMARY KEY, text TEXT)")
        return db.execute(sql, args).fetchall()


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        url = urlparse(self.path)
        if url.path == "/add":
            query("INSERT INTO notes (text) VALUES (?)", parse_qs(url.query).get("text", ["?"])[0])
        body = json.dumps(
            {
                "notes": [text for (text,) in query("SELECT text FROM notes ORDER BY id")],
                "on_volume": os.path.ismount(DATA),
            }
        ).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(body)


if __name__ == "__main__":
    os.makedirs(DATA, exist_ok=True)  # without a volume, this is on the VM's own disk
    HTTPServer(("0.0.0.0", int(os.environ.get("PORT", "8000"))), Handler).serve_forever()
