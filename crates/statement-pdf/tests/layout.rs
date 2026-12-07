use std::path::Path;

#[test]
fn column_and_row_order_follow_coordinates_not_drawing_order() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/columns.pdf");
    assert_eq!(
        statement_pdf::read_text(path).unwrap(),
        "first    12.50\nsecond\n"
    );
}
