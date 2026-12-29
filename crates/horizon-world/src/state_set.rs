//! horizon-nspire: a set of block states as sorted id ranges. A block's
//! states have consecutive ids, so a tag's states (often thousands) are a
//! few ranges: the bound block tags went from 5 MB of `BTreeSet` nodes to
//! a few KB. Same API as the `BTreeSet<BlockStateId>` it replaces, except
//! that iteration yields the ids by value.
use crate::registry::BlockStateId;

#[derive(Clone, Default, PartialEq, Eq, Hash)]
pub struct StateSet {
    /// Half-open `[start, end)` ranges, sorted, disjoint, never adjacent.
    ranges: Vec<(u32, u32)>,
}

impl std::fmt::Debug for StateSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_set().entries(self.iter()).finish()
    }
}

impl StateSet {
    pub const fn new() -> Self {
        Self { ranges: Vec::new() }
    }
    /// The range holding `id`, or where one starting at `id` would go.
    fn find(&self, id: u32) -> Result<usize, usize> {
        self.ranges.binary_search_by(|&(s, e)| {
            if e <= id {
                std::cmp::Ordering::Less
            } else if s > id {
                std::cmp::Ordering::Greater
            } else {
                std::cmp::Ordering::Equal
            }
        })
    }
    pub fn contains(&self, id: &BlockStateId) -> bool {
        self.find(id.0).is_ok()
    }
    pub fn insert(&mut self, id: BlockStateId) -> bool {
        let id = id.0;
        // the usual case: ids in increasing order
        if let Some(last) = self.ranges.last_mut() {
            if last.1 == id {
                last.1 += 1;
                return true;
            }
            if last.1 < id {
                self.ranges.push((id, id + 1));
                return true;
            }
        } else {
            self.ranges.push((id, id + 1));
            return true;
        }
        let i = match self.find(id) {
            Ok(_) => return false,
            Err(i) => i,
        };
        let joins_prev = i > 0 && self.ranges[i - 1].1 == id;
        let joins_next = i < self.ranges.len() && self.ranges[i].0 == id + 1;
        match (joins_prev, joins_next) {
            (true, true) => {
                self.ranges[i - 1].1 = self.ranges[i].1;
                self.ranges.remove(i);
            }
            (true, false) => self.ranges[i - 1].1 += 1,
            (false, true) => self.ranges[i].0 = id,
            (false, false) => self.ranges.insert(i, (id, id + 1)),
        }
        true
    }
    pub fn remove(&mut self, id: &BlockStateId) -> bool {
        let id = id.0;
        let Ok(i) = self.find(id) else {
            return false;
        };
        let (s, e) = self.ranges[i];
        if s == id && e == id + 1 {
            self.ranges.remove(i);
        } else if s == id {
            self.ranges[i].0 += 1;
        } else if e == id + 1 {
            self.ranges[i].1 -= 1;
        } else {
            self.ranges[i].1 = id;
            self.ranges.insert(i + 1, (id + 1, e));
        }
        true
    }
    pub fn len(&self) -> usize {
        self.ranges.iter().map(|&(s, e)| (e - s) as usize).sum()
    }
    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }
    pub fn clear(&mut self) {
        self.ranges.clear();
    }
    pub fn first(&self) -> Option<BlockStateId> {
        self.ranges.first().map(|&(s, _)| BlockStateId(s))
    }
    pub fn last(&self) -> Option<BlockStateId> {
        self.ranges.last().map(|&(_, e)| BlockStateId(e - 1))
    }
    pub fn iter(&self) -> Iter<'_> {
        Iter { ranges: self.ranges.iter(), at: 0, end: 0 }
    }
    pub fn is_subset(&self, other: &StateSet) -> bool {
        self.ranges.iter().all(|&(s, e)| matches!(other.find(s), Ok(i) if other.ranges[i].1 >= e))
    }
    pub fn is_disjoint(&self, other: &StateSet) -> bool {
        !self.iter().any(|id| other.contains(&id))
    }
    pub fn retain(&mut self, mut keep: impl FnMut(&BlockStateId) -> bool) {
        let kept: StateSet = self.iter().filter(|id| keep(id)).collect();
        *self = kept;
    }
    pub fn append(&mut self, other: &mut StateSet) {
        self.extend(other.iter());
        other.clear();
    }
    pub fn shrink_to_fit(&mut self) {
        self.ranges.shrink_to_fit();
    }
}

pub struct Iter<'a> {
    ranges: std::slice::Iter<'a, (u32, u32)>,
    at: u32,
    end: u32,
}
impl Iter<'_> {
    /// The ids already come by value: `set.iter().copied()` as with a `BTreeSet`.
    pub fn copied(self) -> Self {
        self
    }
}
impl Iterator for Iter<'_> {
    type Item = BlockStateId;
    fn next(&mut self) -> Option<BlockStateId> {
        if self.at == self.end {
            let &(s, e) = self.ranges.next()?;
            self.at = s;
            self.end = e;
        }
        self.at += 1;
        Some(BlockStateId(self.at - 1))
    }
}

impl<'a> IntoIterator for &'a StateSet {
    type Item = BlockStateId;
    type IntoIter = Iter<'a>;
    fn into_iter(self) -> Iter<'a> {
        self.iter()
    }
}
impl IntoIterator for StateSet {
    type Item = BlockStateId;
    type IntoIter = std::vec::IntoIter<BlockStateId>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter().collect::<Vec<_>>().into_iter()
    }
}
impl FromIterator<BlockStateId> for StateSet {
    fn from_iter<I: IntoIterator<Item = BlockStateId>>(iter: I) -> Self {
        let mut set = StateSet::new();
        set.extend(iter);
        set.shrink_to_fit();
        set
    }
}
impl<'a> FromIterator<&'a BlockStateId> for StateSet {
    fn from_iter<I: IntoIterator<Item = &'a BlockStateId>>(iter: I) -> Self {
        iter.into_iter().copied().collect()
    }
}
impl Extend<BlockStateId> for StateSet {
    fn extend<I: IntoIterator<Item = BlockStateId>>(&mut self, iter: I) {
        for id in iter {
            self.insert(id);
        }
    }
}
impl<'a> Extend<&'a BlockStateId> for StateSet {
    fn extend<I: IntoIterator<Item = &'a BlockStateId>>(&mut self, iter: I) {
        self.extend(iter.into_iter().copied())
    }
}
impl<const N: usize> From<[BlockStateId; N]> for StateSet {
    fn from(ids: [BlockStateId; N]) -> Self {
        ids.into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ranges_merge_and_split() {
        let mut s = StateSet::new();
        for i in [5, 1, 3, 2, 4, 9, 7, 8, 6] {
            assert!(s.insert(BlockStateId(i)));
        }
        assert_eq!(s.ranges, vec![(1, 10)]);
        assert!(!s.insert(BlockStateId(4)));
        assert!(s.remove(&BlockStateId(5)));
        assert_eq!(s.ranges, vec![(1, 5), (6, 10)]);
        assert_eq!(s.len(), 8);
        assert!(!s.contains(&BlockStateId(5)) && s.contains(&BlockStateId(9)));
        assert_eq!(s.iter().map(|i| i.0).collect::<Vec<_>>(), [1, 2, 3, 4, 6, 7, 8, 9]);
    }
}
