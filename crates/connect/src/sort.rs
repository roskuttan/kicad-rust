//! Sorts as the C++ library that KiCad is built with, so that ties come out in the same order.

/// Shorter lists are sorted in one go.
const SHORT: usize = 16;

/// `std::sort` of the GNU library. It leaves the order of equal things to chance, but always to
/// the same one.
pub(crate) fn sort_as_kicad<T: Copy>(list: &mut [T], less: impl Fn(&T, &T) -> bool) {
    if list.len() > SHORT {
        divide(list, 2 * list.len().ilog2(), &less);
    }
    // Insertion keeps the order of what is equal.
    for i in 1..list.len() {
        let new = list[i];
        let at = list[..i].iter().rposition(|o| !less(&new, o)).map_or(0, |p| p + 1);
        list.copy_within(at..i, at + 1);
        list[at] = new;
    }
}

fn divide<T: Copy>(mut list: &mut [T], mut depth: u32, less: &impl Fn(&T, &T) -> bool) {
    while list.len() > SHORT {
        if depth == 0 {
            return sort_heap(list, less);
        }
        depth -= 1;
        let cut = split(list, less);
        let (low, high) = std::mem::take(&mut list).split_at_mut(cut);
        divide(high, depth, less);
        list = low;
    }
}

/// Puts what is less than a middle value first, and says where the rest begins.
fn split<T: Copy>(list: &mut [T], less: &impl Fn(&T, &T) -> bool) -> usize {
    let (a, b, c) = (1, list.len() / 2, list.len() - 1);
    let is_less = |i: usize, j: usize| less(&list[i], &list[j]);
    let middle = match (is_less(a, b), is_less(b, c), is_less(a, c)) {
        (true, true, _) | (false, false, false) => b,
        (true, false, true) | (false, true, false) => c,
        _ => a,
    };
    list.swap(0, middle);
    let pivot = list[0];
    let (mut low, mut high) = (1, list.len());
    loop {
        while less(&list[low], &pivot) {
            low += 1;
        }
        high -= 1;
        while less(&pivot, &list[high]) {
            high -= 1;
        }
        if low >= high {
            return low;
        }
        list.swap(low, high);
        low += 1;
    }
}

fn sort_heap<T: Copy>(list: &mut [T], less: &impl Fn(&T, &T) -> bool) {
    for i in (0..list.len() / 2).rev() {
        sink(list, i, list[i], less);
    }
    for end in (1..list.len()).rev() {
        let value = list[end];
        list[end] = list[0];
        sink(&mut list[..end], 0, value, less);
    }
}

/// Fills the hole at `top` with the larger ones below it, then lets `value` rise from the bottom.
fn sink<T: Copy>(heap: &mut [T], top: usize, value: T, less: &impl Fn(&T, &T) -> bool) {
    let mut hole = top;
    while 2 * hole + 1 < heap.len() {
        let (left, right) = (2 * hole + 1, 2 * hole + 2);
        let next = if right < heap.len() && !less(&heap[right], &heap[left]) { right } else { left };
        heap[hole] = heap[next];
        hole = next;
    }
    while hole > top && less(&heap[(hole - 1) / 2], &value) {
        heap[hole] = heap[(hole - 1) / 2];
        hole = (hole - 1) / 2;
    }
    heap[hole] = value;
}

#[cfg(test)]
mod tests {
    use super::*;
    /// How many things of how many kinds, and what the order is with the GNU library: that of
    /// `std::sort`, and that of a heap.
    const KNOWN: [(u32, u32, u32, u32); 15] = [
        (5, 1, 31810, 2890690),
        (5, 3, 986110, 2890750),
        (5, 50, 1967260, 1967260),
        (16, 1, 3838341128, 3791002470),
        (16, 3, 3856010624, 1650984498),
        (16, 50, 2388452124, 2388452124),
        (17, 1, 1498360072, 3862864092),
        (17, 3, 32138694, 370101756),
        (17, 50, 2566570796, 2566570796),
        (100, 1, 4083244630, 3720764288),
        (100, 3, 633371910, 2197739766),
        (100, 50, 1202246534, 821376264),
        (1000, 1, 397426572, 443968920),
        (1000, 3, 1777557238, 3618186370),
        (1000, 50, 2054766588, 191648098),
    ];

    #[test]
    fn ties_come_out_as_in_the_gnu_library() {
        for (count, kinds, sorted, heap) in KNOWN {
            let mut x = 1u32;
            let mut list: Vec<(u32, u32)> = Vec::new();
            for i in 0..count {
                x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                list.push(((x >> 16) % kinds, i));
            }
            let order = |l: &[(u32, u32)]| l.iter().fold(0u32, |h, p| h.wrapping_mul(31).wrapping_add(p.1));
            let less = |a: &(u32, u32), b: &(u32, u32)| a.0 < b.0;
            let mut other = list.clone();
            sort_as_kicad(&mut list, less);
            assert!(list.is_sorted_by_key(|p| p.0));
            assert_eq!(order(&list), sorted, "{count} of {kinds} kinds");
            sort_heap(&mut other, &less);
            assert_eq!(order(&other), heap, "{count} of {kinds} kinds in a heap");
        }
    }
}
