use crate::controls::shellview::{Field, Mode};

/// The view, sort and Hidden Items one dialog hands the next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Remembered {
    pub mode: Mode,
    pub sort: Field,
    pub ascending: bool,
    pub hidden: bool,
}

impl Default for Remembered {
    fn default() -> Remembered {
        Remembered { mode: Mode::List, sort: Field::Name, ascending: true, hidden: false }
    }
}

impl Remembered {
    /// The view and the sort by name.
    pub fn words(&self) -> [&'static str; 2] {
        [self.mode.name(), self.sort.name()]
    }

    /// [`Remembered::words`] back; a missing or unknown value keeps its default.
    pub fn read(
        [view, sort]: [Option<&str>; 2],
        ascending: Option<bool>,
        hidden: Option<bool>,
    ) -> Remembered {
        let d = Remembered::default();
        Remembered {
            mode: view.and_then(Mode::from_name).unwrap_or(d.mode),
            sort: sort.and_then(Field::named).unwrap_or(d.sort),
            ascending: ascending.unwrap_or(d.ascending),
            hidden: hidden.unwrap_or(d.hidden),
        }
    }
}
