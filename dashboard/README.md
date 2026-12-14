# Dashboard (not started)

A Next.js app on top of the control plane API: sign in, projects, deployments, logs,
environment variables, domains, usage and billing (Stripe).

Start it once the control plane has real auth (`crates/api/src/auth.rs`), because the dashboard
should use the same OAuth login as the MCP connector.
