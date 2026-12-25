/// Sorts things into groups by what belongs together.
#[derive(Clone, Debug)]
pub struct Groups {
    leaders: Vec<u32>,
}

impl Groups {
    /// Everything in a group of its own.
    pub fn new(count: usize) -> Groups {
        Groups { leaders: (0..count as u32).collect() }
    }

    /// The smallest member of a thing's group.
    pub fn of(&mut self, i: usize) -> usize {
        let mut i = i as u32;
        while self.leaders[i as usize] != i {
            let next = self.leaders[self.leaders[i as usize] as usize];
            self.leaders[i as usize] = next;
            i = next;
        }
        i as usize
    }

    pub fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.of(a), self.of(b));
        self.leaders[a.max(b)] = a.min(b) as u32;
    }

    /// The members of all groups, each in rising order, by their first members.
    pub fn all(mut self) -> Vec<Vec<usize>> {
        let mut groups: Vec<Vec<usize>> = vec![Vec::new(); self.leaders.len()];
        (0..self.leaders.len()).for_each(|i| groups[self.of(i)].push(i));
        groups.retain(|g| !g.is_empty());
        groups
    }
}
