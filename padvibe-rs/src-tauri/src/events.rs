//! Controller events to the webview. `state`, `transport` and `levels` are latest-value only: a
//! `Coalescer` sits between the producer and a pump thread that calls `app.emit`, so a slow
//! webview drops frames instead of backing up the tick (or the engine behind it). `notice` and
//! `midi_learned` are one-shot and go straight out.

use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter as _, Runtime};

use crate::controller::{BroadcastView, DecksView, LearnTarget};
use crate::snapshot::{Emitter, LevelsSnapshot, StateSnapshot, TransportSnapshot};

/// One slot holding the newest value. `push` never waits on the consumer.
pub struct Coalescer<T> {
    slot: Mutex<Option<T>>,
    ready: Condvar,
}

impl<T> Default for Coalescer<T> {
    fn default() -> Self {
        Coalescer { slot: Mutex::new(None), ready: Condvar::new() }
    }
}

impl<T> Coalescer<T> {
    /// Replaces any value not taken yet.
    pub fn push(&self, v: T) {
        *self.slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(v);
        self.ready.notify_one();
    }

    pub fn take(&self) -> Option<T> {
        self.slot.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    /// The newest value, waiting up to `timeout` for one.
    pub fn wait_take(&self, timeout: Duration) -> Option<T> {
        let slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        let (mut slot, _) = self.ready.wait_timeout_while(slot, timeout, |s| s.is_none()).unwrap_or_else(|e| e.into_inner());
        slot.take()
    }
}

/// At most one `ready` per `every`, by the caller's clock.
pub struct Throttle {
    every: Duration,
    last: Option<Instant>,
}

impl Throttle {
    pub fn new(every: Duration) -> Self {
        Throttle { every, last: None }
    }

    pub fn ready(&mut self, now: Instant) -> bool {
        if self.last.is_some_and(|t| now.saturating_duration_since(t) < self.every) {
            return false;
        }
        self.last = Some(now);
        true
    }
}

pub const LEVELS_EVERY: Duration = Duration::from_nanos(1_000_000_000 / 30);

/// What the pump thread sends; each kind is coalesced on its own.
#[derive(Default)]
pub struct Outbox {
    pub state: Coalescer<StateSnapshot>,
    pub transport: Coalescer<TransportSnapshot>,
    pub levels: Coalescer<LevelsSnapshot>,
    pub decks: Coalescer<DecksView>,
    pub broadcast: Coalescer<BroadcastView>,
    /// Woken by any push so the pump does not poll.
    wake: Coalescer<()>,
}

impl Outbox {
    fn poke(&self) {
        self.wake.push(());
    }

    pub fn push_levels(&self, l: LevelsSnapshot) {
        self.levels.push(l);
        self.poke();
    }

    /// Waits up to `timeout` for anything, then hands over whatever is pending.
    pub fn drain(&self, timeout: Duration, mut f: impl FnMut(Pending)) {
        self.wake.wait_take(timeout);
        if let Some(s) = self.state.take() {
            f(Pending::State(s));
        }
        if let Some(t) = self.transport.take() {
            f(Pending::Transport(t));
        }
        if let Some(l) = self.levels.take() {
            f(Pending::Levels(l));
        }
        if let Some(d) = self.decks.take() {
            f(Pending::Decks(d));
        }
        if let Some(b) = self.broadcast.take() {
            f(Pending::Broadcast(b));
        }
    }
}

pub enum Pending {
    State(StateSnapshot),
    Transport(TransportSnapshot),
    Levels(LevelsSnapshot),
    Decks(DecksView),
    Broadcast(BroadcastView),
}

/// Payload of `midi_learned` and argument of `start_learn` (`LearnTarget` in `types.ts`).
#[derive(Serialize, serde::Deserialize, Clone, Debug, PartialEq)]
pub struct LearnTargetArg {
    pub target: String,
    pub id: usize,
}

impl LearnTargetArg {
    pub fn to_target(&self) -> Result<LearnTarget, String> {
        match self.target.as_str() {
            "pad" => Ok(LearnTarget::Pad(self.id)),
            "fader" => Ok(LearnTarget::Fader(self.id)),
            other => Err(format!("Unknown learn target: {other}")),
        }
    }
}

pub fn learned(target: LearnTarget) -> LearnTargetArg {
    match target {
        LearnTarget::Pad(i) => LearnTargetArg { target: "pad".into(), id: i },
        LearnTarget::Fader(i) => LearnTargetArg { target: "fader".into(), id: i },
    }
}

/// The controller's `Emitter` in the app.
pub struct TauriEmitter {
    pub app: AppHandle,
    pub outbox: std::sync::Arc<Outbox>,
}

impl Emitter for TauriEmitter {
    fn state(&self, s: &StateSnapshot) {
        self.outbox.state.push(s.clone());
        self.outbox.poke();
    }
    fn transport(&self, t: &TransportSnapshot) {
        self.outbox.transport.push(t.clone());
        self.outbox.poke();
    }
    fn levels(&self, l: &LevelsSnapshot) {
        self.outbox.push_levels(*l);
    }
    fn notice(&self, message: &str) {
        emit_to_all(&self.app, "notice", message);
    }
    fn midi_learned(&self, target: LearnTarget, _trigger: i64) {
        // The UI's `MidiLearned` is the learn target (index), not the Trigger ID it got.
        emit_to_all(&self.app, "midi_learned", learned(target));
    }
    fn decks(&self, d: &DecksView) {
        self.outbox.decks.push(d.clone());
        self.outbox.poke();
    }
    fn broadcast(&self, b: &BroadcastView) {
        self.outbox.broadcast.push(b.clone());
        self.outbox.poke();
    }
}

pub fn emit_to_all<R: Runtime, S: Serialize + Clone>(app: &AppHandle<R>, event: &str, payload: S) {
    if let Err(e) = app.emit(event, payload) {
        tracing::warn!(event, error = %e, "emit failed");
    }
}

/// Sends what the outbox holds until `stop` is set.
pub fn pump(app: AppHandle, outbox: std::sync::Arc<Outbox>, stop: std::sync::Arc<std::sync::atomic::AtomicBool>) {
    use std::sync::atomic::Ordering;
    while !stop.load(Ordering::Relaxed) {
        outbox.drain(Duration::from_millis(100), |p| match p {
            Pending::State(s) => {
                crate::hotkeys::sync(&app, &s);
                emit_to_all(&app, "state", s)
            }
            Pending::Transport(t) => emit_to_all(&app, "transport", t),
            Pending::Levels(l) => emit_to_all(&app, "levels", l),
            Pending::Decks(d) => emit_to_all(&app, "deckState", d),
            Pending::Broadcast(b) => emit_to_all(&app, "broadcast", b),
        });
    }
}
