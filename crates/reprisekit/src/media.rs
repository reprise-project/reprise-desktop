//! A media player's track and transport buttons.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaGlyph {
    Previous,
    Play,
    Pause,
    Next,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NowPlaying {
    pub title: String,
    /// Empty when the player names none.
    pub artist: String,
    pub playing: bool,
    pub can_previous: bool,
    pub can_next: bool,
    pub can_play: bool,
    pub can_pause: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Transport {
    Previous,
    PlayPause,
    Next,
}

impl Transport {
    pub const ALL: [Transport; 3] = [Transport::Previous, Transport::PlayPause, Transport::Next];
}

impl NowPlaying {
    /// Play / Pause goes by what the button would do now.
    pub fn can(&self, t: Transport) -> bool {
        match t {
            Transport::Previous => self.can_previous,
            Transport::Next => self.can_next,
            Transport::PlayPause if self.playing => self.can_pause,
            Transport::PlayPause => self.can_play,
        }
    }

    pub fn glyph(&self, t: Transport) -> (MediaGlyph, String) {
        match t {
            Transport::Previous => (MediaGlyph::Previous, tr!("media-previous")),
            Transport::Next => (MediaGlyph::Next, tr!("media-next")),
            Transport::PlayPause if self.playing => (MediaGlyph::Pause, tr!("media-pause")),
            Transport::PlayPause => (MediaGlyph::Play, tr!("media-play")),
        }
    }
}
