pub mod diagnostics;
pub mod http;
pub mod overlay;
pub mod timer_ws;
pub mod webhook;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;

use crate::app::Core;
use diagnostics::PortStatus;
use timer_ws::TimerSnapshot;

/// How often the timer socket and the webhook settings are refreshed from the controller.
const FEED_EVERY: Duration = Duration::from_millis(100);

/// The bound addresses; `None` where the bind failed (the reason is in the state snapshot).
#[derive(Debug, Clone, Copy)]
pub struct Ports {
    pub http: Option<SocketAddr>,
    pub timer: Option<SocketAddr>,
}

/// Binds outside the runtime (no `block_on`); the reason is what Diagnostics shows.
fn bind(addr: SocketAddr) -> Result<tokio::net::TcpListener, String> {
    let l = std::net::TcpListener::bind(addr).map_err(|e| match e.kind() {
        std::io::ErrorKind::AddrInUse => "port in use".to_string(),
        std::io::ErrorKind::PermissionDenied => "permission denied".to_string(),
        _ => e.to_string(),
    })?;
    l.set_nonblocking(true).map_err(|e| e.to_string())?;
    tokio::net::TcpListener::from_std(l).map_err(|e| e.to_string())
}

fn status(name: &str, addr: SocketAddr, r: &Result<tokio::net::TcpListener, String>) -> PortStatus {
    match r {
        Ok(_) => {
            tracing::info!(%addr, "{name} listening");
            PortStatus::Running
        }
        Err(reason) => {
            tracing::error!(%addr, %reason, "{name} unavailable");
            PortStatus::Unavailable(reason.clone())
        }
    }
}

/// Starts the HTTP API on `http`, the timer socket on `timer` and the webhook poster on a small
/// runtime that `core` owns (`Core::shutdown` stops them). A failed bind is reported as
/// `Unavailable` in the state snapshot and the rest keeps running. Call outside a tokio runtime.
pub fn start(core: Arc<Core>, http: SocketAddr, timer: SocketAddr) -> std::io::Result<Ports> {
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).thread_name("padvibe-api").enable_all().build()?;
    let ctx = rt.enter();
    let (http_l, timer_l) = (bind(http), bind(timer));
    let (http_s, timer_s) = (status("HTTP API", http, &http_l), status("timer socket", timer, &timer_l));
    let ports = Ports {
        http: http_l.as_ref().ok().and_then(|l| l.local_addr().ok()),
        timer: timer_l.as_ref().ok().and_then(|l| l.local_addr().ok()),
    };
    if core.with(|c| c.set_port_status(http_s, timer_s)).is_err() {
        return Ok(ports); // shutting down
    }

    let (timer_tx, timer_rx) = watch::channel(TimerSnapshot { remaining_seconds: 0.0, formatted: "00:00".into() });
    let (url_tx, url_rx) = watch::channel(String::new());
    let (ms_tx, ms_rx) = watch::channel(1000u64);
    if let Ok(l) = http_l {
        let router = http::router(core.clone());
        rt.spawn(async move { axum::serve(l, router).await });
    }
    if let Ok(l) = timer_l {
        rt.spawn(timer_ws::serve_timer_ws(l, timer_rx));
    }
    let state = {
        let core = core.clone();
        Arc::new(move || {
            core.with(|c| http::state_json(&c.state_snapshot(), &c.transport_snapshot(), &c.levels(), chrono::Local::now()))
                .unwrap_or_default()
        })
    };
    rt.spawn(webhook::run_webhook(url_rx, ms_rx, state));
    let feed = core.clone();
    rt.spawn(async move {
        let core = feed;
        let mut tick = tokio::time::interval(FEED_EVERY);
        loop {
            tick.tick().await;
            let Ok((t, (url, ms))) = core.with(|c| (c.transport_snapshot(), c.webhook_target())) else { return };
            timer_tx.send_replace(TimerSnapshot { remaining_seconds: t.remaining_seconds, formatted: t.formatted_remaining });
            url_tx.send_if_modified(|v| std::mem::replace(v, url.clone()) != url);
            ms_tx.send_if_modified(|v| std::mem::replace(v, ms) != ms);
        }
    });
    drop(ctx);
    core.set_api(rt);
    Ok(ports)
}
