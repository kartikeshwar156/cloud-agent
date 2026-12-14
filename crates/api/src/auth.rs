//! Platform authentication (who may call the control plane).
//!
//! Today: an optional shared bearer token (`CA_API_TOKEN`).
//!
//! Next: a real OAuth 2.1 authorization server, because remote MCP connectors in Claude and
//! ChatGPT log in through OAuth (authorization code + PKCE, dynamic client registration).
//!   - users sign in with GitHub/Google (or email magic link)
//!   - /.well-known/oauth-authorization-server metadata, /authorize, /token, /register
//!   - access tokens scoped to a user/team, checked here instead of the shared token
//!
//! Build it on Zitadel or Ory Hydra rather than writing the token logic yourself.

use axum::extract::{Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::Next;
use axum::response::Response;

use crate::AppState;

pub async fn require_token(
    State(st): State<AppState>,
    req: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    let Some(expected) = st.cfg.api_token.as_deref() else {
        return Ok(next.run(req).await);
    };
    let presented = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    match presented {
        Some(token) if constant_time_eq(token.as_bytes(), expected.as_bytes()) => {
            Ok(next.run(req).await)
        }
        _ => Err(StatusCode::UNAUTHORIZED),
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}
