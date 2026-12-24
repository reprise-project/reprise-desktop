//! The choices of the display switcher (Super+P) and the Display page's "Multiple displays" combo.

/// `Only(i)` shows the desktop on display `i` (from 0, in the Display page's order) alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Projection {
    Extend,
    Duplicate,
    Only(usize),
}

impl Projection {
    /// In the order the switcher's tiles and the combo's rows list them.
    pub const ALL: [Projection; 4] = [
        Projection::Extend,
        Projection::Duplicate,
        Projection::Only(0),
        Projection::Only(1),
    ];

    /// The switcher tile's caption.
    pub fn label(self) -> String {
        match self {
            Projection::Extend => tr!("projection-extend"),
            Projection::Duplicate => tr!("projection-duplicate"),
            Projection::Only(i) => tr!("projection-only", display = (i + 1) as i64),
        }
    }

    /// The Display page combo's row.
    pub fn row(self) -> String {
        match self {
            Projection::Extend => tr!("projection-row-extend"),
            Projection::Duplicate => tr!("projection-row-duplicate"),
            Projection::Only(i) => tr!("projection-row-only", display = (i + 1) as i64),
        }
    }

    /// None for an `Only` past the second display.
    pub fn index(self) -> Option<usize> {
        Projection::ALL.iter().position(|p| *p == self)
    }

    /// Whether it can be picked with `connected` displays.
    pub fn available(self, connected: usize) -> bool {
        match self {
            Projection::Extend | Projection::Duplicate => connected >= 2,
            Projection::Only(i) => i < connected,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_four_choices_list_extend_duplicate_then_each_display() {
        let labels: Vec<String> = Projection::ALL.iter().map(|p| p.label()).collect();
        assert_eq!(labels, ["Extend", "Duplicate", "Only 1", "Only 2"]);
        assert_eq!(Projection::Only(1).row(), "Show only on 2");
        assert_eq!(Projection::Duplicate.index(), Some(1));
        assert_eq!(Projection::Only(2).index(), None);
    }

    #[test]
    fn one_display_offers_only_itself() {
        let one: Vec<bool> = Projection::ALL.iter().map(|p| p.available(1)).collect();
        assert_eq!(one, [false, false, true, false]);
        assert!(Projection::ALL.iter().all(|p| p.available(2)));
    }
}
