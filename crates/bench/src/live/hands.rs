//! What people do with a board: press, switch, turn, plug in and pull out.

use crate::stand::{has, is_pushed};
use crate::view::View;
use ecad_board::NetId;
use ecad_roles::PadRef;

/// What something on the board does under a finger.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Touch {
    /// Closed as long as it is pressed. 1 is pressed.
    Button,
    /// Stays where it is put. 1 is closed. Jumpers as well.
    Switch,
    /// Joins its middle to one side (0) or to the other (1).
    Choice,
    /// Turns from 0 to 1, clockwise.
    Knob,
    /// A cable or battery. 1 is plugged in.
    Plug,
}

/// The contacts of a part, each with the pads that it joins: a middle, the pad that it is joined to
/// while it is closed or on the first side, and that on the other side.
pub(crate) struct Contacts {
    pub touch: Touch,
    pub poles: Vec<[Option<PadRef>; 3]>,
}

/// Finds what can be pressed or switched at a part. Several stand for a row of small switches.
pub(crate) fn contacts(v: &View, part: u32) -> Vec<Contacts> {
    let about = v.about(part);
    let is_pushed = is_pushed(v, part);
    let number = |r: &PadRef| v.roles.pad(*r).number.parse::<u32>().ok();
    let mut pads = v.by_number(part);
    pads.retain(|r| number(r).is_some());
    pads.sort_by_key(number);
    let one = |touch, poles| vec![Contacts { touch, poles }];
    let plain = if is_pushed { Touch::Button } else { Touch::Switch };
    let count = pads.len();
    let pair = |a: PadRef, b: PadRef| [Some(a), Some(b), None];
    // A row of small ones that has no name for it: each pad belongs to the one across.
    let across = |i: usize| v.net(pads[i]) != v.net(pads[count - 1 - i]);
    let is_row = count >= 8 && (0..count / 2).all(across);
    if (is_row || has(&about, &["DIP", "PIANO"])) && count >= 2 && count.is_multiple_of(2) {
        let all = (0..count / 2).map(|i| pair(pads[i], pads[count - 1 - i]));
        return all.map(|p| Contacts { touch: Touch::Switch, poles: vec![p] }).collect();
    }
    let triple = |at: usize| [Some(pads[at + 1]), Some(pads[at]), Some(pads[at + 2])];
    let nets = v.by_net(part, |r| pads.contains(&r));
    match (&pads[..], &nets[..]) {
        (&[a, b], _) => one(plain, vec![pair(a, b)]),
        // Buttons have several legs on each side.
        (_, [a, b]) => one(plain, vec![pair(a[0], b[0])]),
        (&[_, _, _], _) if !is_pushed => one(Touch::Choice, vec![triple(0)]),
        (&[_, _, _, _, _, _], _) if !is_pushed => one(Touch::Choice, vec![triple(0), triple(3)]),
        _ => Vec::new(),
    }
}

/// Whether two pads are of these nets, either way around.
pub(crate) fn joins(v: &View, [a, b]: [Option<PadRef>; 2], nets: [NetId; 2]) -> bool {
    let of = |r: Option<PadRef>| r.map(|r| v.net(r));
    let own = [of(a), of(b)];
    own == nets.map(Some) || own == [nets[1], nets[0]].map(Some)
}
