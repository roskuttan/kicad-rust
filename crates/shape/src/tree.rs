use ecad_geom::Rect;

const FANOUT: usize = 16;

/// Finds the boxes that touch another box. It is built once, from all of them.
#[derive(Clone, Debug, Default)]
pub struct Tree {
    items: Vec<u32>,
    /// Bounds of the items first, then of each group of 16, up to a single level of 16 or less.
    levels: Vec<Vec<Rect>>,
}

impl Tree {
    pub fn new(boxes: &[Rect]) -> Tree {
        let mut items: Vec<u32> = (0..boxes.len() as u32).collect();
        // Columns of about as many groups as there are columns, each sorted from top to bottom.
        let groups = boxes.len().div_ceil(FANOUT);
        let column = (groups as f64).sqrt().ceil().max(1.0) as usize * FANOUT;
        let middle = |a: i32, b: i32| a as i64 + b as i64;
        items.sort_by_cached_key(|&i| {
            let b = &boxes[i as usize];
            middle(b.min.x, b.max.x)
        });
        for column in items.chunks_mut(column) {
            column.sort_by_cached_key(|&i| {
                let b = &boxes[i as usize];
                middle(b.min.y, b.max.y)
            });
        }
        let mut levels = vec![items.iter().map(|&i| boxes[i as usize]).collect::<Vec<_>>()];
        while let Some(below) = levels.last()
            && below.len() > FANOUT
        {
            let groups = below.chunks(FANOUT);
            let groups = groups.map(|g| g.iter().copied().fold(Rect::EMPTY, Rect::union));
            levels.push(groups.collect());
        }
        Tree { items, levels }
    }

    /// Calls `f` with the number of each box that touches `near`, in no particular order, until
    /// it returns false.
    pub fn visit(&self, near: &Rect, mut f: impl FnMut(usize) -> bool) {
        if !self.levels.is_empty() {
            self.search(self.levels.len() - 1, 0, near, &mut f);
        }
    }

    /// The numbers of the boxes that touch `near`, in rising order.
    pub fn find(&self, near: &Rect) -> Vec<usize> {
        let mut found = Vec::new();
        self.visit(near, |i| {
            found.push(i);
            true
        });
        found.sort_unstable();
        found
    }

    fn search(
        &self,
        level: usize,
        group: usize,
        near: &Rect,
        f: &mut impl FnMut(usize) -> bool,
    ) -> bool {
        let first = group * FANOUT;
        let boxes = self.levels[level].iter().skip(first).take(FANOUT);
        boxes.enumerate().filter(|(_, b)| b.touches(near)).all(|(i, _)| match level {
            0 => f(self.items[first + i] as usize),
            _ => self.search(level - 1, first + i, near, f),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_geom::pt;

    #[test]
    fn finds_what_a_full_search_finds() {
        let boxes: Vec<Rect> = (0..5000)
            .map(|i| {
                let at = pt(i * 7919 % 10_007, i * 104_729 % 9973);
                Rect { min: at, max: at + pt(i % 90, i % 70) }
            })
            .collect();
        let tree = Tree::new(&boxes);
        for i in 0..50 {
            let at = pt(i * 199, i * 173);
            let near = Rect { min: at, max: at + pt(300, 500) };
            let all: Vec<usize> = (0..boxes.len()).filter(|&i| boxes[i].touches(&near)).collect();
            assert_eq!(tree.find(&near), all);
        }
        assert!(Tree::new(&[]).find(&Rect { min: pt(0, 0), max: pt(9, 9) }).is_empty());
    }
}
