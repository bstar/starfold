//! A directory keeps its complete logical order, but only a window of formatted rows.
use super::{build_row, panels, row_mark, Selection};
use crate::fold::{listing::Listing, stack::Frame, State};
use panels::stack::{Mark, Row};
use std::sync::Arc;

#[derive(Debug)]
struct Stamp {
    listing: Arc<Listing>,
    order: Arc<[usize]>,
    membership: Arc<()>,
    minute: u64,
}

#[derive(Debug, Default)]
pub struct Snapshot {
    /// Changes on replacement or reorder, even when the same labels remain visible.
    pub(super) listing_revision: u64,
    stamp: Option<Stamp>,
    first: usize,
    pub(super) cached: Vec<Row>,
    pub(super) marked: usize,
    #[cfg(test)]
    pub(super) formatted: usize,
    #[cfg(test)]
    pub(super) recounts: usize,
}

impl Snapshot {
    pub(super) fn path(&self, index: usize) -> Option<&std::path::Path> {
        let stamp = self.stamp.as_ref()?;
        Some(&stamp.listing.entries.get(*stamp.order.get(index)?)?.path)
    }

    pub(super) fn same_listing(&self, listing: Option<&Arc<Listing>>) -> bool {
        self.stamp
            .as_ref()
            .zip(listing)
            .is_some_and(|(s, l)| Arc::ptr_eq(&s.listing, l))
    }

    #[cfg(test)]
    pub(crate) fn position(&self, name: &str) -> Option<usize> {
        match &self.stamp {
            Some(stamp) => stamp
                .order
                .iter()
                .position(|&i| stamp.listing.entries[i].display == name),
            None => self
                .cached
                .iter()
                .position(|row| row.name.trim_end_matches('/') == name),
        }
    }

    pub fn len(&self) -> usize {
        self.stamp
            .as_ref()
            .map_or(self.cached.len(), |s| s.order.len())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub(super) fn window(&self) -> panels::stack::Window<'_> {
        panels::stack::Window {
            first: self.first,
            cached: &self.cached,
            total: self.len(),
            marked: self.marked,
        }
    }

    // Search results carry excerpts and have their own lifetime and limit.
    pub(super) fn search(cached: Vec<Row>) -> Self {
        Self {
            marked: cached.iter().filter(|r| r.mark == Mark::Marked).count(),
            cached,
            ..Self::default()
        }
    }

    fn reuse_count(&self, stamp: &Stamp, selection: &Selection) -> Option<usize> {
        if Arc::ptr_eq(&stamp.membership, selection.membership()) {
            return Some(self.marked);
        }
        // The usual Space/click edit is inside the old window. Never infer
        // membership from a basename, the new cursor, or the global total.
        if let Some(path) = selection.toggle_since(&stamp.membership) {
            let cached = &stamp.order[self.first..self.first + self.cached.len()];
            if cached
                .iter()
                .any(|&i| stamp.listing.entries[i].path == path)
            {
                return Some(if selection.is_marked(path) {
                    self.marked + 1
                } else {
                    self.marked - 1
                });
            }
        }
        None
    }

    pub(super) fn refresh(
        mut self,
        state: &State,
        frame: &Frame,
        selection: &Selection,
        height: usize,
        tz: &jiff::tz::TimeZone,
        now: std::time::SystemTime,
    ) -> Self {
        let Some(listing) = state.listing_of(&frame.dir) else {
            return Self::default();
        };
        let minute = now
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
            / 60;
        let same = self
            .stamp
            .as_ref()
            .filter(|s| Arc::ptr_eq(&s.listing, listing) && Arc::ptr_eq(&s.order, &frame.rows));
        if same.is_none() {
            use std::sync::atomic::{AtomicU64, Ordering};
            static NEXT: AtomicU64 = AtomicU64::new(1);
            self.listing_revision = NEXT.fetch_add(1, Ordering::Relaxed);
        }
        self.marked = if selection.is_empty() {
            0
        } else if let Some(count) = same.and_then(|s| self.reuse_count(s, selection)) {
            count
        } else {
            #[cfg(test)]
            {
                self.recounts += 1;
            }
            frame
                .rows
                .iter()
                .filter(|&&i| selection.is_marked(&listing.entries[i].path))
                .count()
        };
        // The cursor can be at either edge after clamping, including during
        // scrollbar drags. Keep one viewport either side, independent of origin.
        let first = frame.cursor.saturating_sub(height);
        let end = frame.rows.len().min(frame.cursor + height + 1);
        let old_end = self.first + self.cached.len();
        let reuse = same.is_some_and(|s| s.minute == minute);
        if !reuse || end <= self.first || first >= old_end {
            self.cached.clear();
        } else {
            self.cached.truncate(end - self.first);
            self.cached.drain(..first.saturating_sub(self.first));
        }
        // A very tall window (or the end of a search) must not pin its allocation.
        if self.cached.capacity() > 4 * (end - first).max(16) {
            self.cached.shrink_to(end - first);
        }
        let entry = |row: usize| &listing.entries[frame.rows[row]];
        // Keep the overlap in order. Append missing predecessors, rotate them
        // to the front once, then append missing successors.
        let kept = self.cached.len();
        let prefix = if kept > 0 {
            self.first.saturating_sub(first)
        } else {
            0
        };
        let build = |i| build_row(entry(i), selection, tz, now);
        self.cached.extend((first..first + prefix).map(build));
        self.cached.rotate_right(prefix);
        self.cached.extend((first + kept + prefix..end).map(build));
        #[cfg(test)]
        {
            self.formatted += self.cached.len() - kept;
        }
        if !same.is_some_and(|s| Arc::ptr_eq(&s.membership, selection.membership())) {
            for (i, row) in self.cached.iter_mut().enumerate().skip(prefix).take(kept) {
                row.mark = row_mark(entry(first + i), selection);
            }
        }
        self.first = first;
        self.stamp = Some(Stamp {
            listing: listing.clone(),
            order: frame.rows.clone(),
            membership: selection.membership().clone(),
            minute,
        });
        self
    }
}
