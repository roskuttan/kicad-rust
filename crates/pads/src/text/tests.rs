use super::is_board;

#[test]
fn boards_are_known_by_their_first_line() {
    assert!(is_board(b"!PADS-POWERPCB-V9.5-MILS! DESIGN DATABASE ASCII FILE 1.0"));
    assert!(is_board(b"\xef\xbb\xbf\r\n!PADS-LAYOUT-V10.0-METRIC!"));
    assert!(!is_board(b"!PADS-LOGIC-V9.5! DESIGN EXPORT FILE"));
    assert!(!is_board(b"*PADS-LIBRARY-PCB-DECALS-V9*"));
}
