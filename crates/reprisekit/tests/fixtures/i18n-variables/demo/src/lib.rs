reprisekit::strings!("demo");

pub fn title() -> String {
    tr!("window-title", name = "a")
}

pub fn size() -> String {
    tr!("size", kb = 1)
}

pub fn moved() -> String {
    tr!("moved", count = said("in, place = )", [1]).len())
}

pub fn misspelt() -> String {
    tr!("size", kib = 1)
}
