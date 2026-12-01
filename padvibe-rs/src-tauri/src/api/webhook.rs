use reqwest::Url;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::{interval_at, timeout, Instant, MissedTickBehavior};

const POST_TIMEOUT: Duration = Duration::from_secs(2);
const MIN_INTERVAL_MS: u64 = 100;

/// http or https with a non-empty host, nothing else. The url crate is lenient (it trims
/// whitespace and reads `http:///x` as host `x`), so those are rejected up front.
pub fn valid_webhook_url(s: &str) -> bool {
    if s.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let Some((_, rest)) = s.split_once("://") else { return false };
    if rest.starts_with(['/', '\\', '?', '#']) {
        return false;
    }
    Url::parse(s).is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some_and(|h| !h.is_empty()))
}

/// POST `state()` to the URL every `interval_ms` (min 100 ms). Empty or invalid URL means idle.
/// A change to either value restarts the timer at once. Returns when both senders are gone.
pub async fn run_webhook(
    mut url: watch::Receiver<String>,
    mut interval_ms: watch::Receiver<u64>,
    state: Arc<dyn Fn() -> serde_json::Value + Send + Sync>,
) {
    let client = reqwest::Client::new();
    loop {
        let target = url.borrow_and_update().clone();
        let every = Duration::from_millis((*interval_ms.borrow_and_update()).max(MIN_INTERVAL_MS));
        let keep_running = if valid_webhook_url(&target) {
            tokio::select! {
                _ = post_forever(&client, &target, every, &state) => false,
                changed = either_changed(&mut url, &mut interval_ms) => changed,
            }
        } else {
            either_changed(&mut url, &mut interval_ms).await
        };
        if !keep_running {
            return;
        }
    }
}

/// True when either value changed; false once both senders are dropped.
async fn either_changed(url: &mut watch::Receiver<String>, interval_ms: &mut watch::Receiver<u64>) -> bool {
    let (mut url_open, mut ms_open) = (true, true);
    while url_open || ms_open {
        tokio::select! {
            r = url.changed(), if url_open => if r.is_ok() { return true } else { url_open = false },
            r = interval_ms.changed(), if ms_open => if r.is_ok() { return true } else { ms_open = false },
        }
    }
    false
}

async fn post_forever(client: &reqwest::Client, target: &str, every: Duration, state: &Arc<dyn Fn() -> serde_json::Value + Send + Sync>) {
    // First post after one interval, like the old timer; a slow post delays the next, never bursts.
    let mut tick = interval_at(Instant::now() + every, every);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        let body = state();
        // Errors and timeouts are swallowed on purpose: no retry, next tick tries again.
        let _ = timeout(POST_TIMEOUT, client.post(target).json(&body).send()).await;
    }
}
