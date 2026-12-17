"""FastAPI + psycopg2: needs a build step (pip install) before it can start."""

import os

import psycopg2
from fastapi import FastAPI

app = FastAPI()


@app.get("/")
def index():
    return {"message": "Hello from FastAPI in a cloud-agent microVM", "database": check_database()}


def check_database():
    url = os.environ.get("DATABASE_URL")
    if not url:
        return "not configured (set CA_POSTGRES_ADMIN_URL on the control plane)"
    try:
        with psycopg2.connect(url, connect_timeout=3) as conn, conn.cursor() as cur:
            cur.execute("select version()")
            return cur.fetchone()[0]
    except Exception as e:  # shown to the caller: this is a demo
        return f"error: {e}"
