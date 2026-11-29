use std::cell::OnceCell;

use crate::{FocusHandle, FocusId};
use collections::FxHashMap;
use smallvec::SmallVec;

#[derive(Debug, Default)]
pub(crate) struct TabStopMap {
    pub(crate) insertion_history: Vec<TabStopOperation>,
    // Cloning a stale handle refreshes its metadata. Keep the rare original
    // snapshot separately: navigation uses the argument, retained replay uses the clone.
    stale: Vec<(usize, isize, bool)>,
    order: OnceCell<Vec<usize>>,
}

#[derive(Debug, Clone)]
pub enum TabStopOperation {
    Insert(FocusHandle),
    Group(isize),
    GroupEnd,
}

impl TabStopMap {
    pub fn insert(&mut self, focus_handle: &FocusHandle) {
        self.order.take();
        let saved = focus_handle.clone();
        if (saved.tab_index, saved.tab_stop) != (focus_handle.tab_index, focus_handle.tab_stop) {
            self.stale.push((
                self.paint_index(),
                focus_handle.tab_index,
                focus_handle.tab_stop,
            ));
        }
        self.insertion_history.push(TabStopOperation::Insert(saved));
    }

    pub fn begin_group(&mut self, tab_index: isize) {
        self.insertion_history
            .push(TabStopOperation::Group(tab_index));
    }

    pub fn end_group(&mut self) {
        self.insertion_history.push(TabStopOperation::GroupEnd);
    }

    pub fn clear(&mut self) {
        self.order.take();
        self.insertion_history.clear();
        self.stale.clear();
    }

    pub fn replay(&mut self, nodes: &[TabStopOperation]) {
        self.insertion_history.reserve(nodes.len());
        for op in nodes {
            match op {
                TabStopOperation::Insert(h) => self.insert(h),
                TabStopOperation::Group(g) => self.begin_group(*g),
                TabStopOperation::GroupEnd => self.end_group(),
            }
        }
    }

    pub fn paint_index(&self) -> usize {
        self.insertion_history.len()
    }

    pub(crate) fn tab_stop_count(&self) -> usize {
        // A handle may be registered repeatedly. The most recent state wins.
        let mut states = FxHashMap::default();
        for (i, op) in self.insertion_history.iter().enumerate() {
            if let TabStopOperation::Insert(h) = op {
                states.insert(h.id, self.metadata(i, h).1);
            }
        }
        states.values().filter(|&&enabled| enabled).count()
    }

    fn order(&self) -> &[usize] {
        self.order.get_or_init(|| {
            let mut path = SmallVec::<[isize; 6]>::new();
            let mut nodes = Vec::with_capacity(self.paint_index());
            for (index, op) in self.insertion_history.iter().enumerate() {
                match op {
                    TabStopOperation::Group(group) => path.push(*group),
                    TabStopOperation::GroupEnd => {
                        path.pop();
                    }
                    TabStopOperation::Insert(h) => {
                        path.push(self.metadata(index, h).0);
                        nodes.push((path.clone(), index));
                        path.pop();
                    }
                }
            }
            nodes.sort_unstable();
            nodes.into_iter().map(|(_, index)| index).collect()
        })
    }

    fn metadata(&self, index: usize, h: &FocusHandle) -> (isize, bool) {
        self.stale
            .binary_search_by_key(&index, |s| s.0)
            .map(|pos| (self.stale[pos].1, self.stale[pos].2))
            .unwrap_or((h.tab_index, h.tab_stop))
    }

    fn handle(&self, index: usize) -> &FocusHandle {
        let TabStopOperation::Insert(h) = &self.insertion_history[index] else {
            unreachable!()
        };
        h
    }

    fn navigate(&self, id: Option<&FocusId>, backwards: bool) -> Option<FocusHandle> {
        let order = self.order();
        let focused = id.and_then(|id| {
            order
                .iter()
                .enumerate()
                .filter(|(_, i)| self.handle(**i).id == *id)
                .max_by_key(|(_, i)| **i)
                .map(|(pos, _)| pos)
        });
        let split = focused.map_or(if backwards { order.len() } else { 0 }, |pos| {
            if backwards { pos } else { pos + 1 }
        });
        let (before, after) = order.split_at(split);
        let mut cycle = after.iter().chain(before);
        if backwards {
            cycle.rfind(|&&i| self.metadata(i, self.handle(i)).1)
        } else {
            cycle.find(|&&i| self.metadata(i, self.handle(i)).1)
        }
        .map(|&i| self.handle(i).clone())
    }

    pub fn next(&self, focused_id: Option<&FocusId>) -> Option<FocusHandle> {
        self.navigate(focused_id, false)
    }
    pub fn prev(&self, focused_id: Option<&FocusId>) -> Option<FocusHandle> {
        self.navigate(focused_id, true)
    }
}

#[cfg(test)]
#[path = "tests/tab_stop.rs"]
mod tests;
