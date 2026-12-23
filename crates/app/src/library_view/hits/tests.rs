use super::{PARTS_LISTED, Strip, strip};

#[test]
fn a_strip_fills_one_row_and_keeps_a_cell_for_the_rest_until_it_is_opened() {
    assert_eq!(strip(0, 5, false), Strip { shown: 0, rows: 0 });
    assert_eq!(strip(5, 5, false), Strip { shown: 5, rows: 1 });
    assert_eq!(strip(6, 5, false), Strip { shown: 4, rows: 1 });
    assert_eq!(strip(6, 5, true), Strip { shown: 6, rows: 2 });
    assert_eq!(strip(3, 1, false), Strip { shown: 1, rows: 2 }, "a narrow window still shows one picture");
    assert_eq!(strip(433, 5, true), Strip { shown: PARTS_LISTED, rows: 41 });
}
