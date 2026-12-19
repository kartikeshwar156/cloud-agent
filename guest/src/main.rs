//! Runs inside every microVM and answers on port 9000 (reachable from the host through the tap
//! network):
//!
//!   GET /health                 uptime, memory, load, whether `ca-app` is active and how often
//!                               systemd restarted it, how many processes the kernel killed
//!                               because the VM ran out of memory
//!   GET /ready?check=tcp:PORT   200 if something accepts connections on 127.0.0.1:PORT, else 503
//!   GET /ready?check=file:PATH  200 if PATH (under /run/) exists, else 503; a database VM's
//!                               start script creates /run/ca-ready once it accepts clients
//!   GET /sync                   writes cached file data to the disks; the host agent asks for
//!                               this just before it copies a volume for a backup
//!
//! The host agent's readiness probe connects to the app from the host; when that fails it asks
//! `/ready` here, to tell "not started yet" from "listening on 127.0.0.1 only".
//!
//! Build it static so it runs on any rootfs:
//!   rustup target add x86_64-unknown-linux-musl
//!   cargo build --release -p guest --target x86_64-unknown-linux-musl
//!
//! Next steps: listen on vsock instead of TCP (no network exposure, works before networking is
//! up), stream logs, run commands for debugging, report app crashes to the host agent.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::process::Command;
use std::time::Duration;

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

    let (route, query) = path.split_once('?').unwrap_or((path, ""));
    let (status, body) = match route {
        "/health" => ("200 OK", health()),
        "/ready" => ready(query),
        "/sync" => {
            let ok = Command::new("sync").status().map(|s| s.success()).unwrap_or(false);
            (if ok { "200 OK" } else { "500 Internal Server Error" }, format!("{{\"ok\":{ok}}}"))
        }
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
    let app_restarts = Command::new("systemctl")
        .args(["show", "ca-app.service", "--property=NRestarts", "--value"])
        .output()
        .ok()
        .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<u32>().ok())
        .map_or("null".to_string(), |n| n.to_string());
    let oom_kills = std::fs::read_to_string("/proc/vmstat")
        .ok()
        .and_then(|s| oom_kills(&s))
        .map_or("null".to_string(), |n| n.to_string());
    format!(
        "{{\"ok\":true,\"uptime_seconds\":{uptime},\"load_1m\":{load},\"mem_available_kb\":{mem_available_kb},\"app_active\":{app_active},\"app_restarts\":{app_restarts},\"oom_kills\":{oom_kills}}}"
    )
}

/// The kernel's count since boot, from `/proc/vmstat`.
fn oom_kills(vmstat: &str) -> Option<u64> {
    vmstat.lines().find_map(|l| l.strip_prefix("oom_kill ")).and_then(|n| n.trim().parse().ok())
}

/// `check=tcp:PORT`: can we connect to the app from inside the VM?
/// `check=file:PATH`: has the service's start script marked it ready?
fn ready(query: &str) -> (&'static str, String) {
    if let Some(path) = parse_file_check(query) {
        let exists = std::path::Path::new(&path).exists();
        let body = format!("{{\"ready\":{exists},\"check\":\"file:{}\"}}", json_escape(&path));
        return (if exists { "200 OK" } else { "503 Service Unavailable" }, body);
    }
    let Some(port) = parse_tcp_check(query) else {
        return ("400 Bad Request", "{\"error\":\"use ?check=tcp:PORT or ?check=file:/run/NAME\"}".to_string());
    };
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    match TcpStream::connect_timeout(&addr, Duration::from_secs(1)) {
        Ok(_) => ("200 OK", format!("{{\"ready\":true,\"check\":\"tcp:{port}\"}}")),
        Err(e) => (
            "503 Service Unavailable",
            format!("{{\"ready\":false,\"check\":\"tcp:{port}\",\"detail\":\"{}\"}}", json_escape(&e.to_string())),
        ),
    }
}

fn parse_tcp_check(query: &str) -> Option<u16> {
    query
        .split('&')
        .find_map(|kv| kv.strip_prefix("check="))
        .and_then(|c| c.strip_prefix("tcp:").or_else(|| c.strip_prefix("tcp%3A")))
        .and_then(|p| p.parse().ok())
        .filter(|p| *p > 0)
}

/// Only files under `/run/`: markers, not a way to probe the VM's disk.
fn parse_file_check(query: &str) -> Option<String> {
    let value = query.split('&').find_map(|kv| kv.strip_prefix("check="))?;
    let path = value.strip_prefix("file:").or_else(|| value.strip_prefix("file%3A"))?;
    let path = path.replace("%2F", "/").replace("%2f", "/");
    let safe = path.starts_with("/run/") && !path.contains("..") && path.len() > "/run/".len();
    safe.then_some(path)
}

fn json_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn read_first_field(path: &str) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()?
        .split_whitespace()
        .next()
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tcp_checks_are_parsed() {
        assert_eq!(parse_tcp_check("check=tcp:8000"), Some(8000));
        assert_eq!(parse_tcp_check("x=1&check=tcp%3A3000"), Some(3000));
        assert_eq!(parse_tcp_check("check=tcp:0"), None);
        assert_eq!(parse_tcp_check("check=pg"), None);
        assert_eq!(parse_tcp_check(""), None);
    }

    #[test]
    fn oom_kills_are_read_from_vmstat() {
        assert_eq!(oom_kills("pgfault 7\noom_kill 2\noom_kill_x 9\n"), Some(2));
        assert_eq!(oom_kills("pgfault 7\n"), None);
    }

    #[test]
    fn file_checks_are_limited_to_run() {
        assert_eq!(parse_file_check("check=file:/run/ca-ready").as_deref(), Some("/run/ca-ready"));
        assert_eq!(parse_file_check("check=file%3A%2Frun%2Fca-ready").as_deref(), Some("/run/ca-ready"));
        assert_eq!(parse_file_check("check=file:/etc/shadow"), None);
        assert_eq!(parse_file_check("check=file:/run/../etc/shadow"), None);
        assert_eq!(parse_file_check("check=file:/run/"), None);
        assert_eq!(parse_file_check("check=tcp:80"), None);

        let (status, body) = ready("check=file:/run/ca-test-does-not-exist");
        assert_eq!(status, "503 Service Unavailable");
        assert!(body.contains("\"ready\":false"), "{body}");
    }

    #[test]
    fn ready_reports_a_listener() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (status, body) = ready(&format!("check=tcp:{port}"));
        assert_eq!(status, "200 OK", "{body}");
        drop(listener);
        let (status, body) = ready(&format!("check=tcp:{port}"));
        assert_eq!(status, "503 Service Unavailable");
        assert!(body.contains("\"ready\":false"), "{body}");
    }
}
