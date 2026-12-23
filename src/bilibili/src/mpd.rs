//! Minimal loopback HTTP server that serves locally-generated DASH MPD
//! manifests to the in-app player (ExoPlayer fetches `http://127.0.0.1:<port>/d/<key>`).
//!
//! Bilibili.tv returns DASH streams as separate video + audio m4s files, and
//! ZeroStream's ABI only exchanges URLs — so the extension wraps the pair into
//! an on-demand-profile MPD document and serves it over loopback. The app's
//! manifest already permits cleartext traffic (usesCleartextTraffic="true"),
//! and the per-source headers (Referer/User-Agent) pass through to the CDN
//! segment requests untouched.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

struct State {
    port: u16,
    store: Mutex<VecDeque<(String, String)>>,
}

static STATE: OnceLock<State> = OnceLock::new();
static COUNTER: AtomicU64 = AtomicU64::new(1);

fn fnv1a(data: &str) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in data.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

/// Stores [xml] and returns a loopback URL that serves it.
/// Returns None if the loopback server cannot be started.
pub fn serve(xml: String) -> Option<String> {
    if STATE.get().is_none() {
        let listener = TcpListener::bind("127.0.0.1:0").ok()?;
        let port = listener.local_addr().ok()?.port();
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                match conn {
                    Ok(c) => handle(c),
                    Err(_) => continue,
                }
            }
        });
        let _ = STATE.set(State {
            port,
            store: Mutex::new(VecDeque::new()),
        });
    }

    let state = STATE.get()?;
    let key = format!(
        "{:x}{:x}",
        COUNTER.fetch_add(1, Ordering::Relaxed),
        fnv1a(&xml)
    );
    if let Ok(mut q) = state.store.lock() {
        q.push_back((key.clone(), xml));
        while q.len() > 64 {
            q.pop_front();
        }
    }
    Some(format!("http://127.0.0.1:{}/d/{}", state.port, key))
}

fn handle(mut conn: TcpStream) {
    let _ = conn.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = conn.set_write_timeout(Some(Duration::from_secs(5)));

    let mut buf = [0u8; 2048];
    let mut req = Vec::with_capacity(2048);
    loop {
        match conn.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                req.extend_from_slice(&buf[..n]);
                if req.windows(4).any(|w| w == b"\r\n\r\n") || req.len() > 4096 {
                    break;
                }
            }
            Err(_) => return,
        }
    }

    let text = String::from_utf8_lossy(&req);
    let path = text.split(' ').nth(1).unwrap_or("");
    let key = path.strip_prefix("/d/").unwrap_or("");

    let body = STATE
        .get()
        .and_then(|st| st.store.lock().ok())
        .and_then(|q| {
            q.iter()
                .rev()
                .find(|(k, _)| k == key)
                .map(|(_, xml)| xml.clone())
        });

    let resp = match body {
        Some(xml) => format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/dash+xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            xml.len(),
            xml
        ),
        None => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            .to_string(),
    };
    let _ = conn.write_all(resp.as_bytes());
    let _ = conn.flush();
}
