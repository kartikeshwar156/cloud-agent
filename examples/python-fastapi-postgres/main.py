"""FastAPI + psycopg2: needs a build step (pip install) before it can start.

The platform gives it DATABASE_URL: its own PostgreSQL VM (Phase 2), or the shared server in
shared mode. The endpoints exist to check that the data is really kept:

    GET  /                 the database's version
    POST /notes?text=...   adds a row
    GET  /notes            lists the rows (they survive redeploys and restarts)
    GET  /vector           pgvector: stores three vectors and finds the nearest one
"""

import os

import psycopg2
from fastapi import FastAPI, HTTPException

app = FastAPI()


@app.get("/")
def index():
    return {"message": "Hello from FastAPI in a cloud-agent microVM", "database": check_database()}


@app.post("/notes")
def add_note(text: str):
    with connect() as conn, conn.cursor() as cur:
        cur.execute("create table if not exists notes (id serial primary key, text text not null, at timestamptz default now())")
        cur.execute("insert into notes (text) values (%s) returning id", (text,))
        return {"id": cur.fetchone()[0], "text": text}


@app.get("/notes")
def list_notes():
    with connect() as conn, conn.cursor() as cur:
        cur.execute("create table if not exists notes (id serial primary key, text text not null, at timestamptz default now())")
        cur.execute("select id, text, at from notes order by id")
        return [{"id": i, "text": t, "at": a.isoformat()} for i, t, a in cur.fetchall()]


@app.get("/vector")
def vector():
    with connect() as conn, conn.cursor() as cur:
        cur.execute("select extversion from pg_extension where extname = 'vector'")
        row = cur.fetchone()
        if row is None:
            raise HTTPException(500, "the vector extension is not installed in this database")
        cur.execute("create temporary table items (name text, embedding vector(3))")
        cur.execute("insert into items values ('a', '[1,0,0]'), ('b', '[0,1,0]'), ('c', '[0.9,0.1,0]')")
        cur.execute("select name from items order by embedding <-> '[1,0.05,0]' limit 2")
        return {"pgvector": row[0], "nearest_to_[1,0.05,0]": [r[0] for r in cur.fetchall()]}


def connect():
    url = os.environ.get("DATABASE_URL")
    if not url:
        raise HTTPException(503, "DATABASE_URL is not set")
    return psycopg2.connect(url, connect_timeout=3)


def check_database():
    if not os.environ.get("DATABASE_URL"):
        return "not configured (DATABASE_URL is not set)"
    try:
        with connect() as conn, conn.cursor() as cur:
            cur.execute("select version()")
            return cur.fetchone()[0]
    except Exception as e:  # shown to the caller: this is a demo
        return f"error: {e}"
