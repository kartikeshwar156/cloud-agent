"""Photo app: the files are in the project's bucket, only their names are in Postgres.

In the browser, photos go straight to the bucket and back with signed links; they never pass
through this app. /put and /get show the other way: the app reads and writes the bucket itself.
"""
import os
import uuid

import boto3
import psycopg2
from botocore.config import Config
from botocore.exceptions import ClientError
from fastapi import FastAPI, HTTPException
from fastapi.responses import HTMLResponse
from pydantic import BaseModel

app = FastAPI()
BUCKET = os.environ["S3_BUCKET"]
# Links need the newer signature (v4) and no extra checksum the browser would have to send.
CONFIG = Config(signature_version="s3v4", request_checksum_calculation="when_required")
# The key, the region and the address come from AWS_* variables that boto3 reads by itself.
s3 = boto3.client("s3", config=CONFIG)
# The address is part of a link's signature, so links are made with the one browsers can reach.
public_s3 = boto3.client("s3", endpoint_url=os.environ["S3_PUBLIC_ENDPOINT"], config=CONFIG)


def query(sql, args=(), fetch=False):
    conn = psycopg2.connect(os.environ["DATABASE_URL"], connect_timeout=5)
    try:
        with conn, conn.cursor() as cur:
            cur.execute("CREATE TABLE IF NOT EXISTS photos (key TEXT PRIMARY KEY, name TEXT, added TIMESTAMPTZ DEFAULT now())")
            cur.execute(sql, args)
            return cur.fetchall() if fetch else None
    finally:
        conn.close()


def link(method, key):
    """A link that works for 10 minutes and for this one file."""
    return public_s3.generate_presigned_url(method, Params={"Bucket": BUCKET, "Key": key}, ExpiresIn=600)


def save(key, name):
    query("INSERT INTO photos (key, name) VALUES (%s, %s) ON CONFLICT (key) DO UPDATE SET name = EXCLUDED.name", (key, name))


class Photo(BaseModel):
    name: str
    key: str = ""


@app.post("/uploads")
def start_upload(photo: Photo):
    key = f"photos/{uuid.uuid4().hex}"
    return {"key": key, "url": link("put_object", key)}


@app.post("/photos")
def finish_upload(photo: Photo):
    try:
        s3.head_object(Bucket=BUCKET, Key=photo.key)
    except ClientError:
        raise HTTPException(400, "this file was not uploaded")
    save(photo.key, photo.name)
    return {"saved": photo.name}


@app.get("/photos")
def photos():
    rows = query("SELECT key, name FROM photos ORDER BY added", fetch=True)
    return [{"name": name, "url": link("get_object", key)} for key, name in rows]


@app.get("/put")
def put(name: str, text: str = "", mb: int = 0):
    """Through the app: /put?name=a.txt&text=hello, or &mb=60 for a big file."""
    body = os.urandom(mb << 20) if mb else text.encode()
    try:
        s3.put_object(Bucket=BUCKET, Key=f"files/{name}", Body=body)
    except ClientError as e:
        return {"refused": e.response["Error"]["Message"]}
    save(f"files/{name}", name)
    return {"stored": name, "bytes": len(body)}


@app.get("/get")
def get(name: str):
    return {"text": s3.get_object(Bucket=BUCKET, Key=f"files/{name}")["Body"].read().decode()}


@app.get("/links")
def links(name: str):
    return {"upload": link("put_object", f"files/{name}"), "download": link("get_object", f"files/{name}")}


@app.get("/other")
def other(bucket: str):
    """Tries another project's bucket with this project's key."""
    try:
        s3.list_objects_v2(Bucket=bucket)
        return {"result": "OPEN"}
    except ClientError as e:
        return {"result": "refused", "code": e.response["Error"]["Code"]}


@app.get("/", response_class=HTMLResponse)
def page():
    return """<!doctype html>
<html lang="en">
<meta charset="utf-8">
<meta name="viewport" content="width=device-width">
<title>Photos</title>
<style>
  body { font: 16px system-ui; max-width: 50rem; margin: 2rem auto; padding: 0 1rem }
  #list { display: grid; grid-template-columns: repeat(auto-fill, minmax(12rem, 1fr)); gap: 1rem; margin-top: 1rem }
  img { width: 100%; height: 10rem; object-fit: cover; border-radius: .5rem; background: #8882 }
</style>
<h1>Photos</h1>
<input type="file" id="file" accept="image/*" aria-label="Choose a photo">
<p id="status" role="status"></p>
<div id="list"></div>
<script>
const $ = id => document.getElementById(id);
const post = (path, body) => fetch(path, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body) });

async function show() {
  const photos = (await (await fetch("photos")).json()).filter(p => /\\.(png|jpe?g|gif|webp|svg|avif)$/i.test(p.name));
  $("list").replaceChildren(...photos.map(p => Object.assign(new Image(), { src: p.url, alt: p.name })));
}

$("file").onchange = async () => {
  const file = $("file").files[0];
  if (!file) return;
  $("status").textContent = "Uploading " + file.name + "...";
  try {
    const { key, url } = await (await post("uploads", { name: file.name })).json();
    const sent = await fetch(url, { method: "PUT", body: file });   // straight to the bucket
    if (!sent.ok) throw new Error("the storage answered " + sent.status);
    const saved = await post("photos", { name: file.name, key });
    if (!saved.ok) throw new Error("the app answered " + saved.status);
    $("status").textContent = "Uploaded " + file.name;
    await show();
  } catch (e) {
    $("status").textContent = "Upload failed: " + e.message;
  }
};
show();
</script>
</html>"""
