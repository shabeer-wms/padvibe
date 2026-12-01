use futures_util::StreamExt;
use padvibe_lib::api::diagnostics::{Diagnostics, PortStatus};
use padvibe_lib::api::overlay::overlay_html;
use padvibe_lib::api::timer_ws::{bind_timer_ws, serve_timer_ws, TimerSnapshot};
use padvibe_lib::api::webhook::{run_webhook, valid_webhook_url};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio_tungstenite::tungstenite::Message;

const LOOPBACK: &str = "127.0.0.1:0";

fn snap(secs: f64, text: &str) -> TimerSnapshot {
    TimerSnapshot { remaining_seconds: secs, formatted: text.to_string() }
}

async fn ws_server(initial: TimerSnapshot) -> (SocketAddr, watch::Sender<TimerSnapshot>) {
    let listener = bind_timer_ws(LOOPBACK.parse().unwrap()).await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (tx, rx) = watch::channel(initial);
    tokio::spawn(serve_timer_ws(listener, rx));
    (addr, tx)
}

type Client = tokio_tungstenite::WebSocketStream<TcpStream>;

async fn ws_client(addr: SocketAddr) -> Client {
    let tcp = TcpStream::connect(addr).await.unwrap();
    tokio_tungstenite::client_async(format!("ws://{addr}/"), tcp).await.unwrap().0
}

async fn next_json(c: &mut Client) -> serde_json::Value {
    match c.next().await.unwrap().unwrap() {
        Message::Text(t) => serde_json::from_str(t.as_str()).unwrap(),
        other => panic!("expected text frame, got {other:?}"),
    }
}

#[tokio::test]
async fn ws_clients_receive_json_every_500ms() {
    let (addr, tx) = ws_server(snap(90.0, "01:30")).await;
    let mut a = ws_client(addr).await;
    let mut b = ws_client(addr).await;

    // Immediate frame on connect, exact wire shape.
    let first = next_json(&mut a).await;
    assert_eq!(first, serde_json::json!({"remaining_seconds": 90.0, "formatted": "01:30"}));
    next_json(&mut b).await;

    tokio::time::pause();
    tx.send(snap(89.5, "01:30")).unwrap();
    tokio::time::advance(Duration::from_millis(500)).await;
    for c in [&mut a, &mut b] {
        let v = next_json(c).await;
        assert_eq!(v["remaining_seconds"], 89.5);
        assert_eq!(v["formatted"], "01:30");
    }
    tx.send(snap(89.0, "01:29")).unwrap();
    tokio::time::advance(Duration::from_millis(500)).await;
    assert_eq!(next_json(&mut a).await["formatted"], "01:29");
}

#[tokio::test]
async fn ws_survives_garbage_idle_and_departed_clients() {
    let (addr, _tx) = ws_server(snap(1.0, "00:01")).await;

    // Garbage instead of a WebSocket handshake, then an oversized junk line.
    let mut junk = TcpStream::connect(addr).await.unwrap();
    junk.write_all(b"\x00\xff\xfe not http at all\r\n\r\n").await.unwrap();
    let mut buf = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(2), junk.read_to_end(&mut buf)).await;
    let mut big = TcpStream::connect(addr).await.unwrap();
    let _ = big.write_all(&vec![b'A'; 1 << 20]).await;
    drop(big);

    // Handshake done, but the client never reads and one that vanishes at once.
    let _stalled = ws_client(addr).await;
    drop(ws_client(addr).await);

    // A good client is still served.
    let mut good = ws_client(addr).await;
    assert_eq!(next_json(&mut good).await["formatted"], "00:01");
}

#[tokio::test]
async fn ws_idle_connection_without_handshake_is_dropped() {
    let (addr, _tx) = ws_server(snap(1.0, "00:01")).await;
    let mut idle = TcpStream::connect(addr).await.unwrap();
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(30)).await;
    let mut buf = [0u8; 16];
    let n = tokio::time::timeout(Duration::from_secs(60), idle.read(&mut buf)).await.unwrap().unwrap_or(0);
    assert_eq!(n, 0, "server closes a connection that never handshakes");
}

#[test]
fn overlay_page_contains_ws_url_logic_and_params() {
    let h = overlay_html();
    for needle in [
        "new WebSocket(", "\"ws://\"", "location.hostname", "\"9697\"",
        "\"size\"", "\"color\"", "\"bg\"", "\"host\"", "\"port\"",
        "1500", "1.5", "15000", "d.formatted", "Courier New", "96",
    ] {
        assert!(h.contains(needle), "overlay missing {needle}");
    }
    assert!(h.starts_with("<!DOCTYPE html>"));
}

#[test]
fn overlay_page_validates_query_params_before_use() {
    let h = overlay_html();
    // Every param goes through an allow-list regex; nothing can reach HTML or script.
    for re in ["/^[0-9a-fA-F]{3,8}$/", "/^[0-9]{1,4}$/", "/^[0-9]{1,5}$/", "/^[A-Za-z0-9._-]{1,253}$/"] {
        assert!(h.contains(re), "overlay missing validation regex {re}");
    }
    for banned in ["innerHTML", "outerHTML", "document.write", "eval(", "new Function", "insertAdjacentHTML", "decodeURIComponent"] {
        assert!(!h.contains(banned), "overlay must not use {banned}");
    }
    assert!(h.contains("textContent"));
}

#[test]
fn url_validation() {
    for ok in ["http://a", "https://a/b", "http://127.0.0.1:8080/hook?x=1", "https://ünï.example/päth"] {
        assert!(valid_webhook_url(ok), "{ok} should be valid");
    }
    let long_ok = format!("http://a/{}", "x".repeat(4096));
    assert!(valid_webhook_url(&long_ok));
    for bad in [
        "", "http://", "https://", "ftp://a", "ftp://x", "javascript:alert(1)", "file:///etc/passwd",
        "http://a b/", "http:// a", "a", "//a", "http:///path", " http://a", "data:text/html,hi", "http://a\0b",
    ] {
        assert!(!valid_webhook_url(bad), "{bad:?} should be rejected");
    }
}

/// Handwritten HTTP server: records raw requests, answers with `status`, or never answers.
struct TestServer {
    addr: SocketAddr,
    requests: Arc<Mutex<Vec<String>>>,
    connections: Arc<AtomicUsize>,
}

async fn test_server(status: Option<u16>) -> TestServer {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let connections = Arc::new(AtomicUsize::new(0));
    let (reqs, conns) = (requests.clone(), connections.clone());
    tokio::spawn(async move {
        loop {
            let (mut sock, _) = listener.accept().await.unwrap();
            conns.fetch_add(1, Ordering::SeqCst);
            let reqs = reqs.clone();
            tokio::spawn(async move {
                let mut raw = Vec::new();
                let mut buf = [0u8; 4096];
                loop {
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    raw.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&raw).to_string();
                    if let Some((head, body)) = text.split_once("\r\n\r\n") {
                        let want = head
                            .lines()
                            .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap()))
                            .unwrap_or(0);
                        if body.len() >= want {
                            reqs.lock().unwrap().push(text);
                            break;
                        }
                    }
                }
                match status {
                    Some(code) => {
                        let _ = sock.write_all(format!("HTTP/1.1 {code} X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes()).await;
                    }
                    None => std::future::pending::<()>().await, // hold the socket open, never answer
                }
            });
        }
    });
    TestServer { addr, requests, connections }
}

struct Hook {
    url: watch::Sender<String>,
    interval: watch::Sender<u64>,
    calls: Arc<AtomicUsize>,
    task: tokio::task::JoinHandle<()>,
}

fn start_hook(url: &str, interval_ms: u64) -> Hook {
    let (url_tx, url_rx) = watch::channel(url.to_string());
    let (iv_tx, iv_rx) = watch::channel(interval_ms);
    let calls = Arc::new(AtomicUsize::new(0));
    let c = calls.clone();
    let state: Arc<dyn Fn() -> serde_json::Value + Send + Sync> = Arc::new(move || {
        c.fetch_add(1, Ordering::SeqCst);
        serde_json::json!({"global": {"formatted_remaining_timer": "00:42"}, "pads": []})
    });
    let task = tokio::spawn(run_webhook(url_rx, iv_rx, state));
    Hook { url: url_tx, interval: iv_tx, calls, task }
}

async fn wait_until(what: &str, mut cond: impl FnMut() -> bool) {
    for _ in 0..200 {
        if cond() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("timed out waiting for {what}");
}

#[tokio::test]
async fn webhook_posts_state_json_with_content_type_and_2s_timeout() {
    // Part 1: method, header and body.
    let srv = test_server(Some(200)).await;
    let hook = start_hook(&format!("http://{}/hook", srv.addr), 100);
    wait_until("a webhook request", || !srv.requests.lock().unwrap().is_empty()).await;
    let req = srv.requests.lock().unwrap()[0].clone();
    let lower = req.to_ascii_lowercase();
    assert!(req.starts_with("POST /hook HTTP/1.1"), "{req}");
    assert!(lower.contains("content-type: application/json"), "{req}");
    let body = req.split_once("\r\n\r\n").unwrap().1;
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(body).unwrap(),
        serde_json::json!({"global": {"formatted_remaining_timer": "00:42"}, "pads": []})
    );
    drop(hook);

    // Part 2: a server that never answers must not wedge the loop beyond the 2 s timeout.
    let dead = test_server(None).await;
    let hook = start_hook(&format!("http://{}/", dead.addr), 100);
    wait_until("first connection", || dead.connections.load(Ordering::SeqCst) >= 1).await;
    tokio::time::pause();
    tokio::time::advance(Duration::from_millis(2500)).await;
    wait_until_paused("second attempt after the 2 s timeout", || dead.connections.load(Ordering::SeqCst) >= 2).await;
    assert!(!hook.task.is_finished());
}

/// Like `wait_until`, but each step advances the paused clock slightly.
async fn wait_until_paused(what: &str, mut cond: impl FnMut() -> bool) {
    for _ in 0..200 {
        if cond() {
            return;
        }
        tokio::time::advance(Duration::from_millis(50)).await;
        tokio::task::yield_now().await;
        std::thread::sleep(Duration::from_millis(5)); // let real socket IO progress
    }
    panic!("timed out waiting for {what}");
}

#[tokio::test]
async fn webhook_errors_swallowed_and_no_retry() {
    // Connection refused.
    let closed = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let refused = closed.local_addr().unwrap();
    drop(closed);
    let hook = start_hook(&format!("http://{refused}/"), 100);
    // HTTP 500 server.
    let bad = test_server(Some(500)).await;
    let hook500 = start_hook(&format!("http://{}/", bad.addr), 100);

    tokio::time::sleep(Duration::from_millis(550)).await;
    for (name, h) in [("refused", &hook), ("500", &hook500)] {
        let n = h.calls.load(Ordering::SeqCst);
        assert!((2..=6).contains(&n), "{name}: {n} attempts in 550 ms at 100 ms/tick means one attempt per tick, no retry");
        assert!(!h.task.is_finished(), "{name}: loop must survive errors");
    }
    assert!(bad.requests.lock().unwrap().len() <= 6);
}

#[tokio::test(start_paused = true)]
async fn empty_url_disables_webhook() {
    let hook = start_hook("", 100);
    tokio::time::advance(Duration::from_secs(10)).await;
    tokio::task::yield_now().await;
    assert_eq!(hook.calls.load(Ordering::SeqCst), 0);
    hook.url.send("ftp://x".into()).unwrap();
    tokio::time::advance(Duration::from_secs(10)).await;
    tokio::task::yield_now().await;
    assert_eq!(hook.calls.load(Ordering::SeqCst), 0, "invalid url stays idle");
    hook.url.send(String::new()).unwrap();
    tokio::time::advance(Duration::from_secs(10)).await;
    tokio::task::yield_now().await;
    assert_eq!(hook.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn webhook_hostile_urls_do_not_panic_or_post() {
    let long = format!("http://127.0.0.1:1/{}", "a".repeat(4096));
    for u in [long.as_str(), "http://ünï.invalid/päth", "http://a b", "\u{202e}http://a"] {
        let hook = start_hook(u, 100);
        tokio::time::sleep(Duration::from_millis(250)).await;
        assert!(!hook.task.is_finished(), "{u:.30}");
    }
}

#[tokio::test]
async fn interval_change_restarts_timer() {
    let srv = test_server(Some(200)).await;
    let url = format!("http://{}/", srv.addr);
    let hook = start_hook(&url, 60_000);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(hook.calls.load(Ordering::SeqCst), 0, "60 s interval has not elapsed");

    hook.interval.send(100).unwrap();
    wait_until("posts after shortening the interval", || hook.calls.load(Ordering::SeqCst) >= 2).await;

    hook.interval.send(60_000).unwrap();
    tokio::time::sleep(Duration::from_millis(150)).await;
    let n = hook.calls.load(Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(hook.calls.load(Ordering::SeqCst), n, "lengthening stops the old fast timer");

    // Interval below 100 ms is clamped.
    hook.interval.send(1).unwrap();
    let start = hook.calls.load(Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(550)).await;
    let got = hook.calls.load(Ordering::SeqCst) - start;
    assert!(got <= 6, "1 ms interval must clamp to 100 ms, saw {got} posts in 550 ms");

    // URL change takes effect at once; dropping both senders ends the task.
    let other = test_server(Some(200)).await;
    hook.url.send(format!("http://{}/", other.addr)).unwrap();
    wait_until("posts to the new url", || !other.requests.lock().unwrap().is_empty()).await;
    let Hook { url, interval, task, .. } = hook;
    drop((url, interval));
    tokio::time::timeout(Duration::from_secs(3), task).await.expect("task ends").unwrap();
}

#[tokio::test]
async fn port_in_use_sets_unavailable_status_and_app_keeps_running() {
    let taken = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = taken.local_addr().unwrap();
    let diag = Diagnostics::default();
    assert_eq!(diag.timer_socket(), PortStatus::Running);

    let err = bind_timer_ws(addr).await.unwrap_err();
    assert!(err.to_string().to_lowercase().contains("in use"), "{err}");
    assert!(err.to_string().contains(&addr.port().to_string()), "{err}");
    diag.set_timer_socket(PortStatus::Unavailable(err.reason.clone()));
    diag.set_http(PortStatus::Unavailable("port in use".into()));

    assert!(matches!(diag.timer_socket(), PortStatus::Unavailable(r) if r.contains("in use")));
    assert_eq!(diag.http(), PortStatus::Unavailable("port in use".into()));
    // The rest of the app still works: counters and a different bind succeed.
    diag.inc_requests();
    diag.inc_requests();
    assert_eq!(diag.request_count(), 2);
    assert!(bind_timer_ws(LOOPBACK.parse().unwrap()).await.is_ok());
    drop(taken);
}

#[test]
fn port_status_serializes_to_ui_contract() {
    assert_eq!(serde_json::to_value(PortStatus::Running).unwrap(), serde_json::json!({"kind": "running"}));
    assert_eq!(
        serde_json::to_value(PortStatus::Unavailable("port in use".into())).unwrap(),
        serde_json::json!({"kind": "unavailable", "reason": "port in use"})
    );
}
