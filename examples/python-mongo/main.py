import os

from fastapi import FastAPI
from pymongo import MongoClient

app = FastAPI()
# The database name is part of the URL.
db = MongoClient(os.environ["MONGODB_URI"], serverSelectionTimeoutMS=5000).get_default_database()


@app.get("/")
def root():
    """Counts visits in the project's FerretDB VM (MongoDB protocol)."""
    db.visits.insert_one({"path": "/"})
    newest = db.visits.find_one(sort=[("_id", -1)])
    return {"visits": db.visits.count_documents({}), "database": db.name, "newest": str(newest["_id"])}
