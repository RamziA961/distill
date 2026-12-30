//! Finds which things belong together, from pairs that do.

/// Things joined into groups. Each group is identified by one of its members.
pub(crate) struct Groups(Vec<usize>);

impl Groups {
    /// Puts each of `count` things in a group of its own.
    pub fn new(count: usize) -> Self {
        Self((0..count).collect())
    }

    /// The member that identifies the group of `index`.
    pub fn root(&mut self, mut index: usize) -> usize {
        while self.0[index] != index {
            // Point halfway up the chain, so that the next search is shorter.
            self.0[index] = self.0[self.0[index]];
            index = self.0[index];
        }
        index
    }

    /// Joins the groups of `a` and `b`, and returns whether they were separate.
    pub fn join(&mut self, a: usize, b: usize) -> bool {
        let (a, b) = (self.root(a), self.root(b));
        self.0[a.max(b)] = a.min(b);
        a != b
    }
}
