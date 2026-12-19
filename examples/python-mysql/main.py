import os
from urllib.parse import urlparse

import pymysql
from fastapi import FastAPI

app = FastAPI()


def connect():
    # MYSQL_URL is always MySQL; DATABASE_URL is Postgres if the project has both.
    url = urlparse(os.environ["MYSQL_URL"])
    return pymysql.connect(
        host=url.hostname,
        port=url.port,
        user=url.username,
        password=url.password,
        database=url.path[1:],
        autocommit=True,
        connect_timeout=5,
    )


@app.get("/")
def root():
    """Counts visits in the project's MySQL VM; the count survives redeploys."""
    with connect() as conn, conn.cursor() as cur:
        cur.execute("CREATE TABLE IF NOT EXISTS visits (id INT AUTO_INCREMENT PRIMARY KEY)")
        cur.execute("INSERT INTO visits () VALUES ()")
        cur.execute("SELECT COUNT(*), VERSION() FROM visits")
        visits, version = cur.fetchone()
    return {"visits": visits, "mysql": version}
