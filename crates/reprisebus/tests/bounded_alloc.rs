use reprisebus::bounded::{Dict, Value, decode};
use std::collections::HashMap;
use zbus::{Message, Variant};

#[path = "../../reprisefs/tests/alloc/counting.rs"]
mod counting;
use counting::{Counting, peak_of};

#[global_allocator]
static ALLOC: Counting = Counting;

/// A 2 MiB `ay` next to a number decodes in under 64 KiB; one `Variant` per byte would be ~80 MiB.
#[test]
fn a_large_byte_array_is_skipped_without_allocating_for_it() {
    let bytes = vec![7u8; 2 << 20];
    let body = (
        "application://mail.desktop",
        HashMap::from([("junk", Variant::from(&bytes[..])), ("progress", Variant::from(0.5f64))]),
    );
    let msg = Message::signal("/a", "org.example.A", "Update").build(&body).unwrap();
    let (peak, (_, props)) = peak_of(|| decode::<(String, Dict)>(&msg).unwrap());
    assert!(peak < 64 << 10, "decoding allocated {peak} bytes");
    assert_eq!(props.get("progress").and_then(Value::float), Some(0.5));
    assert_eq!(props.get("junk"), Some(&Value::Other));
}
