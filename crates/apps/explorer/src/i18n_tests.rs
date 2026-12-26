use reprisekit::tr;

#[test]
fn the_object_count_agrees_in_number_and_is_grouped() {
    assert_eq!(tr!("status-panels-objects", objects = 0), "0 objects");
    assert_eq!(tr!("status-panels-objects", objects = 1), "1 object");
    assert_eq!(tr!("status-panels-objects", objects = 1234), "1,234 objects");
}
