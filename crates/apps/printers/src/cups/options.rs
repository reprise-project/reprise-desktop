//! A queue's media, sides, color and quality settings.

use super::*;

pub use repriseapp::print::cups::options_of;
pub use reprisekit::controls::printprefs::{Options, Setting, media_label};

pub fn options(c: &Client, name: &str) -> Result<Options> {
    let req = Request::new(GET_PRINTER_ATTRIBUTES)
        .op_attr("printer-uri", Value::uri(&printer_uri(name)))
        .requested(&repriseapp::print::cups::OPTION_ATTRS);
    let r = c.call("/", req)?;
    Ok(r.first(PRINTER).map(options_of).unwrap_or_default())
}
