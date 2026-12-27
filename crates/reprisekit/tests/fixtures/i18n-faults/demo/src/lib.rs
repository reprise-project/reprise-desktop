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

pub fn rename(typed: &str) -> Form {
    log::warn!("Cannot read the list.");
    let title = if typed.is_empty() { "Rename" } else { "Rename Again" };
    let rows = [Item::label("days_l", 40, "days"), row("find_l", "Fi&nd:"), row("ok", "OK")];
    said(format!("Cannot rename {typed}."));
    said(format!("{typed} is a folder."));
    Form::new(title, rows, "Type a new name.")
}

pub fn denied(said: &str) -> bool {
    said == "Permission denied."
}

#[cfg(test)]
mod tests {
    const TITLE: &str = "Rename";
}

#[cfg(test)]
mod harness;
mod speed_test;
