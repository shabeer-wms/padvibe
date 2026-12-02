//! Deck playlists (`playlists`, `playlist_items`). Decks themselves are in memory; their count
//! and the auto-next settings are plain keys in `settings`.

use rusqlite::{params, Connection};
use serde::Serialize;

use super::{Result, Storage};

/// Also the snapshot's `PlaylistView` (camelCase).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Playlist {
    pub id: i64,
    pub name: String,
    pub items: Vec<PlaylistItem>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistItem {
    pub id: i64,
    pub path: String,
    pub title: String,
}

/// Idempotent; runs on every open (the tables are part of the unreleased v2 schema).
pub(super) fn ensure_tables(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS playlists (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS playlist_items (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             playlist_id INTEGER NOT NULL REFERENCES playlists (id) ON DELETE CASCADE,
             position INTEGER NOT NULL,
             path TEXT NOT NULL,
             title TEXT NOT NULL
         );",
    )
}

impl Storage {
    pub fn load_playlists(&self) -> Result<Vec<Playlist>> {
        let mut lists = self.conn.prepare("SELECT id, name FROM playlists ORDER BY id")?;
        let mut items = self.conn.prepare("SELECT id, path, title FROM playlist_items WHERE playlist_id = ? ORDER BY position, id")?;
        let heads = lists.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<(i64, String)>>>()?;
        heads
            .into_iter()
            .map(|(id, name)| {
                let items = items
                    .query_map([id], |r| Ok(PlaylistItem { id: r.get(0)?, path: r.get(1)?, title: r.get(2)? }))?
                    .collect::<rusqlite::Result<_>>()?;
                Ok(Playlist { id, name, items })
            })
            .collect()
    }

    pub fn create_playlist(&self, name: &str) -> Result<i64> {
        self.conn.execute("INSERT INTO playlists (name) VALUES (?)", [name])?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Appends `(path, title)` rows after `start` existing items; returns the new item ids.
    pub fn add_playlist_items(&self, playlist: i64, start: usize, items: &[(String, String)]) -> Result<Vec<i64>> {
        let tx = self.conn.unchecked_transaction()?;
        let mut ids = Vec::with_capacity(items.len());
        for (k, (path, title)) in items.iter().enumerate() {
            tx.execute(
                "INSERT INTO playlist_items (playlist_id, position, path, title) VALUES (?, ?, ?, ?)",
                params![playlist, (start + k) as i64, path, title],
            )?;
            ids.push(tx.last_insert_rowid());
        }
        tx.commit()?;
        Ok(ids)
    }

    pub fn remove_playlist_item(&self, item: i64) -> Result<()> {
        self.conn.execute("DELETE FROM playlist_items WHERE id = ?", [item])?;
        Ok(())
    }

    /// Rewrites positions so `items` (ids) is the playlist's order.
    pub fn set_playlist_order(&self, items: &[i64]) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        for (position, id) in items.iter().enumerate() {
            tx.execute("UPDATE playlist_items SET position = ? WHERE id = ?", params![position as i64, id])?;
        }
        Ok(tx.commit()?)
    }
}
