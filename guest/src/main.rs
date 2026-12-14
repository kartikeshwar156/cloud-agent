//! Runs inside every microVM and answers `GET /health` on port 9000 (reachable from the host
//! through the tap network): uptime, memory, load, and whether the app service is active.
//!
//! Build it static so it runs on any rootfs:
//!   rustup target add x86_64-unknown-linux-musl
//!   cargo build --release -p guest --target x86_64-unknown-linux-musl
//!
//! Next steps: listen on vsock instead of TCP (no network exposure, works before networking is
//! up), stream logs, run commands for debugging, report app crashes to the host agent.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::Command;

fn main() {
    let addr = std::env::var("CA_GUEST_LISTEN").unwrap_or_else(|_| "0.0.0.0:9000".into());
    let listener = match TcpListener::bind(&addr) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("ca-guest: cannot bind {addr}: {e}");
            std::process::exit(1);
        }
    };
    eprintln!("ca-guest listening on {addr}");
    for stream in listener.incoming().flatten() {
        std::thread::spawn(move || handle(stream));
    }
}

fn handle(mut stream: TcpStream) {
    let mut buf = [0u8; 2048];
    let n = stream.read(&mut buf).unwrap_or(0);
    let request = String::from_utf8_lossy(&buf[..n]);
    let path = request.split_whitespace().nth(1).unwrap_or("/");

    let (status, body) = match path {
        "/health" => ("200 OK", health()),
        _ => ("404 Not Found", "{\"error\":\"not found\"}".to_string()),
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

fn health() -> String {
    let uptime = read_first_field("/proc/uptime").unwrap_or_else(|| "0".into());
    let load = read_first_field("/proc/loadavg").unwrap_or_else(|| "0".into());
    let mem_available_kb = std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|m| {
            m.lines()
                .find(|l| l.starts_with("MemAvailable:"))
                .and_then(|l| l.split_whitespace().nth(1).map(str::to_owned))
        })
        .unwrap_or_else(|| "0".into());
    let app_active = Command::new("systemctl")
        .args(["is-active", "--quiet", "ca-app.service"])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    format!(
        "{{\"ok\":true,\"uptime_seconds\":{uptime},\"load_1m\":{load},\"mem_available_kb\":{mem_available_kb},\"app_active\":{app_active}}}"
    )
}

fn read_first_field(path: &str) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()?
        .split_whitespace()
        .next()
        .map(str::to_owned)
}
