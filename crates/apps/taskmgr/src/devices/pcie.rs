//! A PCI device's PCIe link as sysfs gives it: generation and lane count, now and at most.

use std::path::Path;

use super::read_trim;

/// A link's generation and lane count.
pub type Link = (u8, u32);

/// The PCIe generation running at `speed`, as `current_link_speed` writes it: "16.0 GT/s PCIe".
pub fn generation(speed: &str) -> Option<u8> {
    let gts: f64 = speed.split_whitespace().next()?.parse().ok()?;
    [2.5, 5.0, 8.0, 16.0, 32.0, 64.0]
        .iter()
        .position(|g| (gts - g).abs() < 0.1)
        .map(|i| i as u8 + 1)
}

/// PCI device `dev`'s link now.
pub fn current(dev: &Path) -> Option<Link> {
    read(dev, "current")
}

/// The most PCI device `dev`'s link supports.
pub fn max(dev: &Path) -> Option<Link> {
    read(dev, "max")
}

fn read(dev: &Path, which: &str) -> Option<Link> {
    let width = read_trim(&dev.join(format!("{which}_link_width")))?
        .parse::<u32>()
        .ok()?;
    let generation = generation(&read_trim(&dev.join(format!("{which}_link_speed")))?)?;
    (width > 0).then_some((generation, width))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_speed_names_its_generation() {
        assert_eq!(generation("2.5 GT/s PCIe"), Some(1));
        assert_eq!(generation("16.0 GT/s PCIe"), Some(4));
        assert_eq!(generation("Unknown"), None);
    }
}
