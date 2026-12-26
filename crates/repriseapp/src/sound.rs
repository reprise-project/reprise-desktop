//! Event sounds a program plays (`[sounds] events`), one per burst of an event.

pub use repriseaudio::sounds::Event;

pub fn event(event: Event) {
    #[cfg(test)]
    ASKED.with_borrow_mut(|a| a.push(event));
    let sounds = &repriseconf::current().sounds;
    if sounds.events {
        repriseaudio::sounds::play_event(event, sounds.theme.clone());
    }
}

#[cfg(test)]
thread_local! {
    /// Each event this thread asked [`event`] for.
    pub(crate) static ASKED: std::cell::RefCell<Vec<Event>> = const { std::cell::RefCell::new(Vec::new()) };
}
