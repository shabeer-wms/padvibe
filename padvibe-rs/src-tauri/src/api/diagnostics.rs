use serde::ser::{Serialize, SerializeStruct, Serializer};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

/// Matches `PortStatus` in `ui/src/lib/types.ts`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PortStatus {
    Running,
    Unavailable(String),
}

// Hand-written: serde cannot internally tag a tuple variant.
impl Serialize for PortStatus {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            PortStatus::Running => {
                let mut st = s.serialize_struct("PortStatus", 1)?;
                st.serialize_field("kind", "running")?;
                st.end()
            }
            PortStatus::Unavailable(reason) => {
                let mut st = s.serialize_struct("PortStatus", 2)?;
                st.serialize_field("kind", "unavailable")?;
                st.serialize_field("reason", reason)?;
                st.end()
            }
        }
    }
}

/// Listener health and request counter, shared as `Arc<Diagnostics>`.
/// Both ports start as `Running`; a failed bind flips them to `Unavailable`.
#[derive(Debug)]
pub struct Diagnostics {
    http: Mutex<PortStatus>,
    timer_socket: Mutex<PortStatus>,
    requests: AtomicU64,
}

impl Default for Diagnostics {
    fn default() -> Self {
        Self { http: Mutex::new(PortStatus::Running), timer_socket: Mutex::new(PortStatus::Running), requests: AtomicU64::new(0) }
    }
}

impl Diagnostics {
    pub fn set_http(&self, s: PortStatus) {
        *self.http.lock().unwrap_or_else(|e| e.into_inner()) = s;
    }
    pub fn set_timer_socket(&self, s: PortStatus) {
        *self.timer_socket.lock().unwrap_or_else(|e| e.into_inner()) = s;
    }
    pub fn http(&self) -> PortStatus {
        self.http.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    pub fn timer_socket(&self) -> PortStatus {
        self.timer_socket.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    pub fn inc_requests(&self) {
        self.requests.fetch_add(1, Ordering::Relaxed);
    }
    pub fn request_count(&self) -> u64 {
        self.requests.load(Ordering::Relaxed)
    }
}
