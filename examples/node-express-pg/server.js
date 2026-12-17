// Express + pg: needs a build step (npm install) before it can start.
const express = require("express");
const { Client } = require("pg");

const app = express();
const port = Number(process.env.PORT || 3000);

app.get("/", async (_req, res) => {
  res.json({ message: "Hello from Express in a cloud-agent microVM", database: await checkDatabase() });
});

async function checkDatabase() {
  if (!process.env.DATABASE_URL) return "not configured (set CA_POSTGRES_ADMIN_URL on the control plane)";
  const client = new Client({ connectionString: process.env.DATABASE_URL, connectionTimeoutMillis: 3000 });
  try {
    await client.connect();
    const { rows } = await client.query("select version()");
    return rows[0].version;
  } catch (e) {
    return `error: ${e.message}`;
  } finally {
    await client.end().catch(() => {});
  }
}

app.listen(port, "0.0.0.0", () => console.log(`listening on 0.0.0.0:${port}`));
