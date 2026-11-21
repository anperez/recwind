//! Edit model: a list of clips (the ranges that are kept) over a source file.
//!
//! No UI dependencies, so it can be tested on its own.

/// Shortest clip allowed, in seconds.
pub const MIN_CLIP: f64 = 0.2;

#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub start: f64,
    pub end: f64,
    /// Empty means the default name ("Clip N", provided by the UI).
    pub name: String,
}

impl Clip {
    pub fn new(start: f64, end: f64) -> Self {
        Clip { start, end, name: String::new() }
    }
    pub fn len(&self) -> f64 {
        self.end - self.start
    }
}

pub struct EditList {
    pub duration: f64,
    pub clips: Vec<Clip>,
    undo: Vec<Vec<Clip>>,
    redo: Vec<Vec<Clip>>,
    pending: Option<Vec<Clip>>,
}

impl EditList {
    pub fn new(duration: f64) -> Self {
        EditList {
            duration,
            clips: vec![Clip::new(0.0, duration)],
            undo: vec![],
            redo: vec![],
            pending: None,
        }
    }

    // ---- undo / redo
    fn push(&mut self) {
        self.undo.push(self.clips.clone());
        self.redo.clear();
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        match self.undo.pop() {
            Some(prev) => {
                self.redo.push(std::mem::replace(&mut self.clips, prev));
                true
            }
            None => false,
        }
    }

    pub fn redo(&mut self) -> bool {
        match self.redo.pop() {
            Some(next) => {
                self.undo.push(std::mem::replace(&mut self.clips, next));
                true
            }
            None => false,
        }
    }

    // ---- queries
    pub fn total(&self) -> f64 {
        self.clips.iter().map(Clip::len).sum()
    }

    pub fn clip_index_at(&self, t: f64) -> Option<usize> {
        for (i, c) in self.clips.iter().enumerate() {
            if c.start <= t && t < c.end {
                return Some(i);
            }
        }
        match self.clips.last() {
            Some(last) if t == last.end => Some(self.clips.len() - 1),
            _ => None,
        }
    }

    pub fn next_start_after(&self, t: f64) -> Option<f64> {
        self.clips.iter().map(|c| c.start).find(|&s| s > t)
    }

    // ---- operations
    pub fn split(&mut self, t: f64) -> bool {
        let Some(i) = self.clip_index_at(t) else { return false };
        let c = self.clips[i].clone();
        if t - c.start < MIN_CLIP || c.end - t < MIN_CLIP {
            return false;
        }
        self.push();
        // the name stays with the first half
        let first = Clip { start: c.start, end: t, name: c.name };
        let second = Clip::new(t, c.end);
        self.clips.splice(i..=i, [first, second]);
        true
    }

    pub fn delete(&mut self, i: usize) -> bool {
        if self.clips.len() <= 1 || i >= self.clips.len() {
            return false;
        }
        self.push();
        self.clips.remove(i);
        true
    }

    pub fn keep_only(&mut self, i: usize) -> bool {
        if self.clips.len() <= 1 || i >= self.clips.len() {
            return false;
        }
        self.push();
        let keep = self.clips[i].clone();
        self.clips = vec![keep];
        true
    }

    pub fn rename(&mut self, i: usize, name: &str) -> bool {
        let name = name.trim();
        if i >= self.clips.len() || self.clips[i].name == name {
            return false;
        }
        self.push();
        self.clips[i].name = name.to_string();
        true
    }

    // ---- dragging an edge: begin_edit() on press, set_* while moving, end_edit() on release
    pub fn begin_edit(&mut self) {
        self.pending = Some(self.clips.clone());
    }

    /// Returns true if something really changed (and so an undo step was recorded).
    pub fn end_edit(&mut self) -> bool {
        match self.pending.take() {
            Some(p) if p != self.clips => {
                self.undo.push(p);
                self.redo.clear();
                true
            }
            _ => false,
        }
    }

    pub fn set_start(&mut self, i: usize, t: f64) -> f64 {
        let lo = if i > 0 { self.clips[i - 1].end } else { 0.0 };
        let c = &mut self.clips[i];
        c.start = t.min(c.end - MIN_CLIP).max(lo);
        c.start
    }

    pub fn set_end(&mut self, i: usize, t: f64) -> f64 {
        let hi = if i + 1 < self.clips.len() { self.clips[i + 1].start } else { self.duration };
        let c = &mut self.clips[i];
        c.end = t.max(c.start + MIN_CLIP).min(hi);
        c.end
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ranges(e: &EditList) -> Vec<(f64, f64)> {
        e.clips.iter().map(|c| (c.start, c.end)).collect()
    }

    #[test]
    fn split_delete_undo_redo() {
        let mut e = EditList::new(100.0);
        assert_eq!(e.total(), 100.0);
        assert!(!e.split(0.1) && !e.split(99.9)); // too close to the edge
        assert!(e.split(30.0) && e.split(60.0));
        assert_eq!(ranges(&e), [(0.0, 30.0), (30.0, 60.0), (60.0, 100.0)]);
        assert_eq!(e.clip_index_at(45.0), Some(1));
        assert_eq!(e.clip_index_at(100.0), Some(2));
        assert!(e.delete(1));
        assert_eq!(e.clip_index_at(45.0), None);
        assert_eq!(e.next_start_after(45.0), Some(60.0));
        assert_eq!(e.next_start_after(70.0), None);
        assert_eq!(e.total(), 70.0);
        assert!(e.undo() && e.clips.len() == 3 && e.redo() && e.clips.len() == 2);
        assert!(e.undo() && e.undo() && e.undo() && e.clips.len() == 1 && !e.undo());
    }

    #[test]
    fn dragging_edges_is_limited_by_neighbours() {
        let mut e = EditList::new(100.0);
        e.split(50.0);
        e.begin_edit();
        assert_eq!(e.set_end(0, 80.0), 50.0); // cannot go past the start of the next one
        assert_eq!(e.set_start(1, 10.0), 50.0); // nor back past the end of the previous one
        assert_eq!(e.set_start(0, -5.0), 0.0);
        assert_eq!(e.set_end(1, 150.0), 100.0);
        assert!(!e.end_edit()); // no real change: does not pollute the history
        e.delete(0);
        assert_eq!(e.clips[0].start, 50.0);
        e.begin_edit();
        e.set_start(0, 20.0); // after deleting, it can extend
        assert_eq!(e.clips[0].start, 20.0);
        assert!(e.end_edit() && e.undo() && e.clips[0].start == 50.0);
        assert!(!e.delete(0)); // never ends up with no clips
        let mut e = EditList::new(10.0);
        e.begin_edit();
        assert_eq!(e.set_end(0, 0.0), 0.2); // minimum length
    }

    #[test]
    fn names_survive_split_undo_and_drag() {
        let mut e = EditList::new(100.0);
        assert!(e.rename(0, "  Wedding  ") && e.clips[0].name == "Wedding");
        assert!(!e.rename(0, "Wedding")); // no change
        e.split(50.0);
        assert_eq!(e.clips.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Wedding", ""]);
        e.rename(1, "Beach");
        e.delete(0);
        assert!(e.undo());
        assert_eq!(e.clips.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Wedding", "Beach"]);
        e.begin_edit();
        e.set_end(0, 40.0);
        assert!(e.end_edit() && e.clips[0].name == "Wedding");
        assert!(e.undo() && e.clips[0].name == "Wedding" && e.clips[0].end == 50.0);
        assert!(e.rename(0, "") && e.clips[0].name.is_empty()); // clearing goes back to the default
    }
}
