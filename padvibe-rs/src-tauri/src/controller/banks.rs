//! Banks (tabs): add, rename, delete.

use super::pads::clean_name;
use super::*;

impl Controller {
    /// A new bank of 20 empty pads, shown at once.
    pub fn add_bank(&mut self, name: String) -> CtlResult {
        let name = clean_name(name)?;
        let g = PadGroup { id: self.new_id(), name, pads: (1..=20).map(Pad::empty).collect() };
        self.groups.push(g);
        let i = self.groups.len() - 1;
        self.save_group(i);
        self.switch_tab(i)
    }

    /// The next bank (stopping audio, as a tab switch does); false at the last bank (no wrap).
    pub fn next_bank(&mut self) -> bool {
        self.active + 1 < self.groups.len() && self.switch_tab(self.active + 1).is_ok()
    }

    /// The previous bank; false at the first bank (no wrap).
    pub fn prev_bank(&mut self) -> bool {
        self.active > 0 && self.switch_tab(self.active - 1).is_ok()
    }

    pub fn rename_bank(&mut self, i: usize, name: String) -> CtlResult {
        self.groups.get(i).ok_or(CtlError::InvalidIndex)?;
        self.groups[i].name = clean_name(name)?;
        self.save_group(i);
        self.dirty = true;
        Ok(())
    }

    /// Removes bank `i` and frees the library copies only it used. The last bank stays.
    /// Deleting the shown bank shows the next one (stopping audio, as a tab switch does).
    pub fn delete_bank(&mut self, i: usize) -> CtlResult {
        if self.groups.len() == 1 {
            return Err(CtlError::LastBank);
        }
        if i >= self.groups.len() {
            return Err(CtlError::InvalidIndex);
        }
        let g = self.groups.remove(i);
        self.saved("a bank", self.storage.delete_group(&g.id));
        // Later banks move up: their stored positions must follow, or a later save reorders them.
        for b in i..self.groups.len() {
            self.save_group(b);
        }
        let shift = |b: usize, p: usize| match b.cmp(&i) {
            std::cmp::Ordering::Less => Some((b, p)),
            std::cmp::Ordering::Equal => None,
            std::cmp::Ordering::Greater => Some((b - 1, p)),
        };
        reindex(&mut self.volume_saves, shift);
        reindex(&mut self.pending_outputs, shift);
        if self.active == i {
            let next = i.min(self.groups.len() - 1);
            self.switch_tab(next).expect("the next bank exists");
        } else if self.active > i {
            self.active -= 1;
        }
        for path in g.pads.iter().filter_map(|p| p.path.as_deref()) {
            self.release(path);
        }
        self.dirty = true;
        Ok(())
    }
}
