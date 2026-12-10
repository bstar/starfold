//! The terminal.
//!
//! Everything under here reaches ratatui and crossterm through
//! `starcore::ratatui::…` and `starcore::crossterm::…` rather than depending on
//! either directly -- see the crate doc. `app` is the last module to land
//! and is declared when it does.

pub mod app;
mod audio_graphics;
mod clipboard;
#[cfg(test)]
mod commander_tests;
pub mod dnd;
pub mod editor;
#[cfg(test)]
pub mod fake;
#[cfg(test)]
mod frames;
pub mod keymap;
pub mod layout;
pub mod overlays;
pub mod panels;
pub mod places;
mod popup;
#[cfg(feature = "terminal-graphics")]
mod desk;
#[cfg(feature = "terminal-graphics")]
mod rack;
pub mod status;
mod tabs;
pub mod theme;

/// A compact terminal-safe spinner shared by Places and the activity row.
pub(crate) const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

/// One key per scrollbar the column can draw, shared with STAR/CORE's
/// `chrome::scrollbar::Scrollbars` so [`app::App`] can keep a single
/// instance that presses, drags and releases whichever bar the mouse is
/// over -- the stack listing, the preview, the operations queue, or the
/// conflict prompt while it is the one overlay open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bar {
    Stack,
    Commander(usize),
    Preview,
    Operations,
    Conflict,
}

/// The one `Scrollbars` every module records its bar with and the app's
/// mouse handling reads back, keyed by [`Bar`].
pub type Bars = starcore::chrome::scrollbar::Scrollbars<Bar>;
