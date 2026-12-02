use futures_util::{SinkExt, StreamExt};
use serde::Serialize;
use std::fmt;
use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{watch, Semaphore};
use tokio::time::{interval, timeout, MissedTickBehavior};
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::Message;

const PUSH_EVERY: Duration = Duration::from_millis(500);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const SEND_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_CLIENTS: usize = 256;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TimerSnapshot {
    pub remaining_seconds: f64,
    pub formatted: String,
}

/// Why the timer socket could not bind; `reason` is shown in Settings -> Diagnostics.
#[derive(Debug, Clone)]
pub struct BindError {
    pub addr: SocketAddr,
    pub reason: String,
}

impl fmt::Display for BindError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "cannot bind {}: {}", self.addr, self.reason)
    }
}

impl std::error::Error for BindError {}

pub async fn bind_timer_ws(addr: SocketAddr) -> Result<TcpListener, BindError> {
    TcpListener::bind(addr).await.map_err(|e| BindError {
        addr,
        reason: match e.kind() {
            io::ErrorKind::AddrInUse => "port in use".to_string(),
            io::ErrorKind::PermissionDenied => "permission denied".to_string(),
            _ => e.to_string(),
        },
    })
}

/// Accept loop. Every client gets the current snapshot at once and then every 500 ms.
pub async fn serve_timer_ws(listener: TcpListener, timer: watch::Receiver<TimerSnapshot>) -> io::Result<()> {
    let slots = Arc::new(Semaphore::new(MAX_CLIENTS));
    loop {
        let (stream, _) = match listener.accept().await {
            Ok(c) => c,
            // Per-connection failures (reset before accept, fd pressure) must not kill the server.
            Err(e) if matches!(e.kind(), io::ErrorKind::ConnectionAborted | io::ErrorKind::ConnectionReset | io::ErrorKind::Interrupted) => continue,
            Err(e) if e.raw_os_error().is_some() => {
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
            Err(e) => return Err(e),
        };
        let Ok(permit) = slots.clone().try_acquire_owned() else { continue }; // over the cap: drop
        let timer = timer.clone();
        tokio::spawn(async move {
            let _permit = permit;
            client(stream, timer).await;
        });
    }
}

async fn client(stream: TcpStream, timer: watch::Receiver<TimerSnapshot>) {
    // Clients only listen; tiny limits make a hostile sender cheap to refuse.
    let cfg = WebSocketConfig::default().max_message_size(Some(4096)).max_frame_size(Some(4096));
    let accepted = timeout(HANDSHAKE_TIMEOUT, tokio_tungstenite::accept_async_with_config(stream, Some(cfg))).await;
    let Ok(Ok(ws)) = accepted else { return };
    let (mut tx, mut rx) = ws.split();
    let mut tick = interval(PUSH_EVERY);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = tick.tick() => {
                let Ok(json) = serde_json::to_string(&*timer.borrow()) else { return };
                if !matches!(timeout(SEND_TIMEOUT, tx.send(Message::text(json))).await, Ok(Ok(()))) {
                    return; // gone, or not reading
                }
            }
            incoming = rx.next() => match incoming {
                // Pings are answered by the library on the next write; anything else is ignored.
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => return,
                Some(Ok(_)) => {}
            },
        }
    }
}
