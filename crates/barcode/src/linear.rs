//! Codes made of bars. The tables come from Zint, under the terms in `ZINT-LICENSE`.

use crate::Pattern;

/// Widths of bars and gaps by [`ALPHABET`], then the start and stop sign.
const CODE_39: [&str; 44] = [
    "111221211",
    "211211112",
    "112211112",
    "212211111",
    "111221112",
    "211221111",
    "112221111",
    "111211212",
    "211211211",
    "112211211",
    "211112112",
    "112112112",
    "212112111",
    "111122112",
    "211122111",
    "112122111",
    "111112212",
    "211112211",
    "112112211",
    "111122211",
    "211111122",
    "112111122",
    "212111121",
    "111121122",
    "211121121",
    "112121121",
    "111111222",
    "211111221",
    "112111221",
    "111121221",
    "221111112",
    "122111112",
    "222111111",
    "121121112",
    "221121111",
    "122121111",
    "121111212",
    "221111211",
    "122111211",
    "121212111",
    "121211121",
    "121112121",
    "111212121",
    "121121211",
];

/// Widths of bars and gaps by value. 103 to 105 start in set A, B or C.
const CODE_128: [&str; 106] = [
    "212222", "222122", "222221", "121223", "121322", "131222", "122213", "122312", "132212",
    "221213", "221312", "231212", "112232", "122132", "122231", "113222", "123122", "123221",
    "223211", "221132", "221231", "213212", "223112", "312131", "311222", "321122", "321221",
    "312212", "322112", "322211", "212123", "212321", "232121", "111323", "131123", "131321",
    "112313", "132113", "132311", "211313", "231113", "231311", "112133", "112331", "132131",
    "113123", "113321", "133121", "313121", "211331", "231131", "213113", "213311", "213131",
    "311123", "311321", "331121", "312113", "312311", "332111", "314111", "221411", "431111",
    "111224", "111422", "121124", "121421", "141122", "141221", "112214", "112412", "122114",
    "122411", "142112", "142211", "241211", "221114", "413111", "241112", "134111", "111242",
    "121142", "121241", "114212", "124112", "124211", "411212", "421112", "421211", "212141",
    "214121", "412121", "111143", "111341", "131141", "114113", "114311", "411113", "411311",
    "113141", "114131", "311141", "411131", "211412", "211214", "211232",
];

const ALPHABET: &str = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ-. $/+%";
const START_STOP: usize = 43;

/// Bars and gaps by turns, a bar first.
fn bars<'a>(widths: impl IntoIterator<Item = &'a str>) -> Pattern {
    let mut dark = Vec::new();
    for (i, w) in widths.into_iter().flat_map(str::bytes).enumerate() {
        dark.extend(std::iter::repeat_n(i % 2 == 0, (w - b'0') as usize));
    }
    Pattern {
        width: dark.len(),
        dark,
    }
}

pub fn code_39(text: &str) -> Option<Pattern> {
    let mut signs = vec![CODE_39[START_STOP]];
    for c in text.chars() {
        // A thin gap follows every sign.
        signs.extend(["1", CODE_39[ALPHABET.find(c.to_ascii_uppercase())?]]);
    }
    signs.extend(["1", CODE_39[START_STOP]]);
    Some(bars(signs))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Set {
    /// Pairs of digits.
    C,
    B,
    /// Capitals and control characters.
    A,
}

/// The best way to go on from some place: how many signs it takes and which set comes next.
type Step = (usize, Set);

const SHIFT: u8 = 98;

pub fn code_128(text: &str) -> Option<Pattern> {
    if !text.is_ascii() {
        return None;
    }
    let values = values(text.as_bytes());
    let sum = values
        .iter()
        .enumerate()
        .map(|(i, &v)| i.max(1) * v as usize)
        .sum::<usize>()
        % 103;
    let signs = values.iter().map(|&v| CODE_128[v as usize]);
    Some(bars(signs.chain([CODE_128[sum], "2331112"])))
}

/// The shortest row of values for `text`, start sign included.
fn values(text: &[u8]) -> Vec<u8> {
    let sets = [Set::C, Set::B, Set::A];
    let pair =
        |i: usize| text[i].is_ascii_digit() && text.get(i + 1).is_some_and(u8::is_ascii_digit);
    let shifted = |set, c: u8| (set == Set::A && c >= 96) || (set == Set::B && c < 32);
    // From the end backwards, for each set the text before may have been written in.
    let mut best: Vec<[Step; 3]> = vec![[(0, Set::B); 3]; text.len() + 1];
    for i in (0..text.len()).rev() {
        for from in sets {
            let cost = |set: Set| {
                let change = (set != from) as usize;
                match set {
                    Set::C if pair(i) => Some(change + 1 + best[i + 2][set as usize].0),
                    Set::C => None,
                    _ => Some(
                        change + 1 + shifted(set, text[i]) as usize + best[i + 1][set as usize].0,
                    ),
                }
            };
            let options = sets.iter().filter_map(|&s| Some((cost(s)?, s)));
            best[i][from as usize] = options
                .min_by_key(|&(n, _)| n)
                .expect("set B takes everything");
        }
    }
    // Any set can start, so the first change is free.
    let first = sets.map(|s| (best[0][s as usize], s));
    let (_, mut set) = *first
        .iter()
        .filter(|((_, next), s)| next == s)
        .min_by_key(|((n, _), _)| *n)
        .expect("staying in the best set is best");
    let mut out = vec![match set {
        Set::A => 103,
        Set::B => 104,
        Set::C => 105,
    }];
    let mut i = 0;
    while i < text.len() {
        let next = best[i][set as usize].1;
        if next != set {
            out.push(match next {
                Set::C => 99,
                Set::B => 100,
                Set::A => 101,
            });
            set = next;
        }
        let c = text[i];
        if set == Set::C {
            out.push((c - b'0') * 10 + text[i + 1] - b'0');
            i += 2;
            continue;
        }
        if shifted(set, c) {
            out.push(SHIFT);
        }
        out.push(if c < 32 { c + 64 } else { c - 32 });
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_128_changes_sets_where_it_saves_room() {
        assert_eq!(values(b"123456"), [105, 12, 34, 56]);
        assert_eq!(values(b"AB"), [104, 33, 34]);
        assert_eq!(values(b"AB123456"), [104, 33, 34, 99, 12, 34, 56]);
        assert_eq!(values(b"a\nb"), [104, 65, 98, 74, 66]);
    }

    #[test]
    fn widths_add_up() {
        // Eleven cells for each sign, thirteen for the last.
        assert_eq!(code_128("AB").unwrap().width, 4 * 11 + 13);
        assert_eq!(code_39("AB").unwrap().width, 4 * 12 + 3);
        assert_eq!(code_39("ab"), code_39("AB"));
    }
}
