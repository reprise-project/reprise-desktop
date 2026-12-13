//! The Sound page's event list and Play: what the picked theme plays for each event.

use crate::SettingsApp;
use crate::pages;
use crate::registry::Page;
use repriseapp::Reply;
use repriseaudio::sounds::{EventSounds, FALLBACK_THEME, Sound};

/// Plays a sound by name from a theme; [`repriseaudio::sounds::play`] outside tests.
pub(crate) type Player = fn(Sound, String);

impl SettingsApp {
    /// What each event plays from the picked theme (not yet applied). A theme that is not
    /// installed plays what the fallback theme plays, as [`repriseaudio::sounds::resolve`] does.
    fn picked_event_sounds(&self) -> Option<&EventSounds> {
        (self.sound_events.get(&self.want.sound_theme))
            .or_else(|| self.sound_events.get(FALLBACK_THEME))
    }

    /// Grey the events the picked theme plays nothing for, and Play with them.
    pub(crate) fn show_sound_events(&mut self) {
        let have = self.picked_event_sounds().copied();
        pages::show_sound_events(&mut self.sheet.pages[Page::Sound.index()], have.as_ref());
    }

    /// Play the selected event's sound from the picked theme, whether or not desktop events
    /// sound.
    pub(crate) fn play_sound_event(&mut self) -> Reply {
        let name = pages::selected_sound_event(&self.sheet.pages[Page::Sound.index()])
            .and_then(|e| self.picked_event_sounds()?[e as usize]);
        if let Some(name) = name {
            (self.sound_player)(Sound::Name(name.into()), self.want.sound_theme.clone());
        }
        Reply::none()
    }
}
