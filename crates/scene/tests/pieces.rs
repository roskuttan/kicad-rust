//! Each item is one piece of a sheet, so that it can be taken out or hidden.

use ecad_board::Board;

#[test]
fn items_follow_one_another() {
    let board = Board::parse(include_str!("everything.kicad_pcb")).unwrap();
    let scene = ecad_scene::build(&board);
    for sheet in &scene.sheets {
        let (mut bars, mut triangles) = (0, 0);
        for item in 0..scene.items.len() as u32 {
            let (b, t) = (sheet.bars_of(item), sheet.triangles_of(item));
            assert_eq!((b.start, t.start), (bars, triangles), "{item} on {:?}", sheet.surface);
            assert!(sheet.bars[b.clone()].iter().all(|bar| bar.item == item));
            let corners = &sheet.indices[t.start * 3..t.end * 3];
            assert!(corners.iter().all(|&i| sheet.vertices[i as usize].item == item));
            (bars, triangles) = (b.end, t.end);
        }
        assert_eq!((bars, triangles), (sheet.bars.len(), sheet.indices.len() / 3));
    }
}
