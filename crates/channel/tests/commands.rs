//! Commands that go past four memories to resistors at the end, on the boards of the example `commands`.

#[allow(dead_code)]
#[path = "../examples/commands.rs"]
mod commands;

use commands::{Case, board, worst};
use ecad_advice::Advisor;
use ecad_board::Board;
use ecad_rules::{NoShapes, Rules};

const DDR3: &str = "MT41K256M16";
const DDR4: &str = "MT40A512M16";

/// `gap` in heights above the plane, `branch` in millimetres.
fn case(chip: &'static str, gap: f64, branch: f64) -> Case {
    Case { chip, height: 0.1, width: 0.17, gap: 0.1 * gap, is_inner: false, branch, is_pack: false }
}

fn height(case: &Case) -> f64 {
    worst(&board(case)).unwrap().0
}

fn advisor(board: &Board) -> Advisor {
    Advisor::new(board, &Rules::load(board, &NoShapes))
}

#[test]
fn neighbours_shut_the_eyes_of_ddr4_unless_they_are_two_heights_away() {
    let needed = 0.18;
    assert!(height(&case(DDR4, 0.75, 0.0)) < needed);
    assert!(height(&case(DDR4, 2.0, 0.0)) > 2.0 * needed);
}

#[test]
fn only_long_branches_do_harm() {
    let straight = height(&case(DDR4, 2.0, 0.0));
    assert!(height(&case(DDR4, 2.0, 12.0)) > 0.9 * straight);
    assert!(height(&case(DDR4, 2.0, 50.0)) < 0.18);
    // At the edges of the older ones, there is still something left of it.
    let left = height(&case(DDR3, 2.0, 50.0)) / height(&case(DDR3, 2.0, 0.0));
    assert!((0.3..0.7).contains(&left), "{left}");
}

#[test]
fn resistors_in_one_case_end_the_lines_too() {
    let single = height(&case(DDR3, 2.0, 0.0));
    let packed = height(&Case { is_pack: true, ..case(DDR3, 2.0, 0.0) });
    assert!((packed / single - 1.0).abs() < 0.05, "{packed} and {single}");
}

#[test]
fn the_order_ends_at_the_resistors() {
    for is_pack in [false, true] {
        let board = board(&Case { is_pack, ..case(DDR3, 2.0, 25.0) });
        let advisor = advisor(&board);
        let chains = &advisor.intent.chains;
        assert_eq!(chains.len(), 7);
        for chain in chains {
            let way: Vec<&str> = chain.pads().map(|r| &*advisor.roles.part(r).reference).collect();
            // It leaves the controller, which lies between the first two chips, for the one on its own.
            assert_eq!(way[..5], ["U9", "U1", "U2", "U3", "U4"]);
            assert!(way[5].starts_with('R'));
        }
    }
}

#[test]
fn a_tip_tells_of_branches_that_do_harm() {
    let tip = |branch| {
        let board = board(&case(DDR3, 2.0, branch));
        advisor(&board).tracks(&board).into_iter().find(|t| t.key == "memory-branch")
    };
    assert!(tip(12.0).is_none());
    let tip = tip(25.0).unwrap();
    assert!(tip.says.contains("7 of 7 lines have") && tip.says.contains("to U1, 25 mm"), "{}", tip.says);
    assert_eq!(tip.marks.len(), 7);
}
