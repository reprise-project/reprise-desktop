use crate::SettingsApp;
use crate::pages;
use crate::registry::Page;
use repriseapp::Reply;
use repriseaudio::sounds::{EventSounds, FALLBACK_THEME, Sound};

pub(crate) type Player = fn(Sound, String);

impl SettingsApp {
    /// From the picked theme, applied or not. One that is not installed plays what the fallback
    /// theme plays, as [`repriseaudio::sounds::resolve`] does.
    fn picked_event_sounds(&self) -> Option<&EventSounds> {
        (self.sound_events.get(&self.want.sound_theme))
            .or_else(|| self.sound_events.get(FALLBACK_THEME))
    }

    pub(crate) fn show_sound_events(&mut self) {
        let have = self.picked_event_sounds().copied();
        pages::show_sound_events(&mut self.sheet.pages[Page::Sound.index()], have.as_ref());
    }

    /// Plays whether or not desktop events sound.
    pub(crate) fn play_sound_event(&mut self) -> Reply {
        let name = pages::selected_sound_event(&self.sheet.pages[Page::Sound.index()])
            .and_then(|e| self.picked_event_sounds()?[e as usize]);
        if let Some(name) = name {
            (self.sound_player)(Sound::Name(name.into()), self.want.sound_theme.clone());
        }
        Reply::none()
    }
}
