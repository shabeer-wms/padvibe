//! The app's device list and how a remembered selection is found again. Identity is the NAME;
//! ids are positions in the name-sorted list and change whenever the list does.

use std::time::Duration;

use super::sink::DeviceInfo;

pub const SELECT_RETRIES: usize = 10;
pub const SELECT_RETRY_INTERVAL: Duration = Duration::from_millis(500);

/// Sorted by name (ignoring case), one entry per name (the first listed wins, so a device seen through two host
/// APIs appears once), ids `0..n`.
pub fn number_devices(mut raw: Vec<DeviceInfo>) -> Vec<DeviceInfo> {
    // Case-insensitive, the exact name breaking ties; stable, so the listing order holds within a name.
    raw.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.name.cmp(&b.name)));
    raw.dedup_by(|later, kept| later.name == kept.name);
    for (i, d) in raw.iter_mut().enumerate() {
        d.id = i as i64;
    }
    raw
}

/// Finds a remembered device at startup: waits for a non-empty list (up to `SELECT_RETRIES`
/// retries, `SELECT_RETRY_INTERVAL` apart), then matches by name, then by id. None: use the
/// system default.
pub fn resolve_selection(
    name: Option<&str>,
    id: Option<i64>,
    mut list: impl FnMut() -> Vec<DeviceInfo>,
    mut sleep: impl FnMut(Duration),
) -> Option<DeviceInfo> {
    if name.is_none() && id.is_none() {
        return None;
    }
    let mut devices = list();
    for _ in 0..SELECT_RETRIES {
        if !devices.is_empty() {
            break;
        }
        sleep(SELECT_RETRY_INTERVAL);
        devices = list();
    }
    let by_name = name.and_then(|n| devices.iter().find(|d| d.name == n));
    by_name.or_else(|| id.and_then(|i| devices.iter().find(|d| d.id == i))).cloned()
}
