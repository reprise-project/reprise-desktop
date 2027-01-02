//! Reprise's widget toolkit. Everything draws into a CPU [`raster::Canvas`] that the host (the
//! compositor or a Wayland client) puts on screen; nothing here knows of a display server. The root
//! modules are shared by every interface. [`classic`], [`blue`] and [`glass`] hold what only one of
//! them draws, [`look`] picks which one paints, [`controls`] holds the look-neutral controls and
//! [`interfaces`] builds each interface's theme. `tests/layers.rs` enforces who may use whom.

// Counts as a use for cargo's unused_dependencies lint.
use reprisekit_pins as _;

#[cfg(test)]
mod testink;
#[cfg(test)]
reprisexdg::test_session!();

// First, so every module after it can call `tr!`.
#[macro_use]
pub mod i18n;

pub use reprisexdg::names;

pub mod access;
pub mod anim;
pub mod art;
pub mod backdrop;
pub mod blue;
pub mod boxdraw;
pub mod calc;
pub mod chordkey;
pub mod classic;
pub mod clock;
pub mod colorfilter;
pub mod completion;
pub mod compose;
pub mod controls;
pub mod copyart;
pub mod cues;
pub mod cursortheme;
pub mod elide;
pub mod emoji;
pub mod flip;
pub mod fluid;
pub mod flyout;
mod fontcache;
mod fontfallback;
pub mod frame;
pub mod fuzzy;
pub mod glass;
pub mod glob;
pub mod gridstep;
pub mod history;
pub mod icon;
pub mod icontheme;
pub mod imeclient;
pub mod interface;
pub mod interfaces;
pub mod ioerr;
mod kept;
pub mod keycap;
pub mod keys;
pub mod locate;
pub mod logon;
pub mod look;
pub mod media;
pub mod metrics;
pub mod names;
pub mod netmeter;
mod oklab;
pub mod overview;
pub mod paint;
pub mod perfart;
pub mod person;
pub mod pieart;
#[doc(hidden)]
pub mod pins;
pub mod pointer;
pub mod powerpanel;
pub mod projection;
pub mod projector;
pub mod raster;
pub mod room;
pub mod saver;
pub mod schemes;
pub mod security;
pub mod selection;
pub mod shape;
pub mod snaplayouts;
pub mod startpanel;
pub mod style;
pub mod switcher;
pub mod taskbar;
pub mod taskbarfocus;
pub mod taskpreview;
pub mod text;
pub mod textedit;
mod textlog;
pub mod theme;
mod themecache;
pub mod toolkit;
pub mod toolplace;
pub mod trackbar;
pub mod trayart;
pub mod trayflyout;
pub mod trayset;
pub mod units;
pub mod wallpaper;
pub mod wallpapers;
pub mod water;
