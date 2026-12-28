//! The window: the loop, and everything that holds state between frames.
//!
//! Synchronous, like STAR/CORD's: draw, poll for a frame's worth of time,
//! act, repeat. The fold core is on its own two threads and this never sees
//! a future; it drains events once a frame and reads the truth out of
//! [`crate::fold::state::State`] behind a read lock it drops before drawing.
//!
//! ## The order of a frame
//!
//! 1. [`App::tick`]: drain events, fold a fresh [`Note`] and a conflict
//!    overlay into place, then [`App::refresh`] if the version moved;
//! 2. [`LayoutState::regions`] once, kept in `layout.last`;
//! 3. [`App::draw`];
//! 4. poll, and dispatch whatever arrived.
//!
//! ## Key dispatch, outermost first
//!
//! overlay → the `/` filter's text entry → a `g` waiting for its second key
//! → the focused module's own bindings → the global table. See
//! `ui/keymap.rs`'s module doc, which this mirrors exactly -- the state that
//! decides which layer a key lands in (is an overlay open, is the filter
//! being typed, was `g` just pressed) lives here, in [`App`]; every function
//! in `keymap.rs` itself is a pure function of one key.
//!
//! ## One read lock
//!
//! [`App::refresh`] is the only place [`crate::fold::handle::Handle::state`]
//! is held for longer than it takes to clone a handful of small values out
//! of it: everything a frame draws is copied into [`ViewData`] while the
//! guard is up, and the guard is dropped before anything else happens. A
//! worker takes the write lock to fold its own result in, and a read guard
//! held across a draw or a channel send would stall it.
//!
//! ## Graphics before the terminal
//!
//! [`Graphics::probe_if_tty`] writes a capability query and reads the answer
//! off stdin, which only works before raw mode is on -- see
//! `starcore::term::init`'s own doc and `docs/graphics.md`. So it happens in
//! [`App::run`], before [`starcore::term::init`], never inside [`App::new`].

mod dnd;
mod editing;
mod file_actions;
#[cfg(feature = "terminal-graphics")]
mod graphical;
mod picker;
mod preview_extensions;
mod rows;
mod workspace;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use starcore::chrome::header;
use starcore::crossterm::event::{
    self, Event as TermEvent, KeyCode, KeyEvent, KeyEventKind, MouseButton, MouseEvent,
    MouseEventKind,
};
use starcore::crossterm::SynchronizedUpdate;
use starcore::graphics::{Graphics, ImageId, Mode};
use starcore::image::RgbaImage;
use starcore::input::TextInput;
use starcore::mouse::ClickTracker;
use starcore::ratatui::buffer::Buffer;
use starcore::ratatui::layout::Rect;
use starcore::ratatui::style::{Modifier, Style};
use starcore::ratatui::widgets::Widget as _;
use starcore::ratatui_image::Image;
use starcore::term::{self, Tui};

use super::dnd as wire_dnd;
use super::editor::Editor;
use super::keymap::{self, Action};
use super::layout::{self, pane_rect, LayoutState, Regions};
use super::overlays::confirm::Confirm;
use super::overlays::{conflict, trash_warning, Answer, Overlay, Overlays, Pending};
use super::panels::{self, ModuleId};
use super::status;
use super::theme::{self, Theme};
use super::{Bar, Bars};
use crate::audio_embed::{self, Client as AudioClient, Presentation};
use crate::config::{AudioButtons, Config, Scale};
use crate::fold::entry::{Entry, EntryKind};
use crate::fold::handle::{Command, Event, Handle, NoteLevel};
use crate::fold::ops::{DeleteHow, Op, OpId, OpKind, OpStatus};
use crate::fold::preview::Preview;
use crate::fold::selection::Selection;
use crate::fold::sort::SortOrder;
use crate::fold::stack::FrameId;
use crate::session;

#[cfg(test)]
mod audio_tests;

/// One frame. Thirty per second is the same ceiling STAR/CORD settled on.
pub const FRAME: Duration = Duration::from_millis(33);

/// How many events one frame will take before it draws anyway. Events carry
/// no state (see `fold/handle.rs`'s module doc), so whatever is left in the
/// channel is still true next frame.
pub const DRAIN_CAP: usize = 500;

/// Everything one frame draws, copied out of [`crate::fold::state::State`]
/// when [`crate::fold::state::State::version`] moves -- see the module doc's
/// note on the one read lock.
#[derive(Debug)]
pub struct ViewData {
    /// Parents only, root first -- the active level is [`Self::rows`], not
    /// one of these.
    pub crumbs: Vec<panels::stack::Crumb>,
    /// `"starwire/ ── 14 files · 3 dirs · 84.2 MB"`.
    pub rule: String,
    pub rows: rows::Snapshot,
    pub cursor: usize,
    /// The path the cursor sits on, for `o`, `r` and for following the
    /// preview -- the stack panel's own `Row` carries no path, only a name.
    pub cursor_path: Option<PathBuf>,
    pub search_active: bool,
    pub search_running: bool,
    pub loading: bool,
    pub error: Option<String>,
    pub truncated: bool,
    /// The active frame's filter text, empty when there is none.
    pub filter: String,
    /// `Selection::summary()`.
    pub marked: String,
    pub dir_stats: Option<(usize, usize, u64)>,
    pub space: Option<(u64, u64)>,
    /// The active frame's directory, for `session.toml` and for `Push`ing a
    /// path that is not the cursor's.
    pub active_dir: PathBuf,
    pub home: PathBuf,
    /// The active directory with the home prefix replaced by `~`.
    pub location: String,
    pub preview_name: Option<String>,
    pub preview: Option<Arc<Preview>>,
    pub ops: Vec<panels::operations::OpRow>,
    pub ops_active: bool,
    /// An unmount is visible as transient activity, separate from queue ops.
    pub unmounting: Option<String>,
    /// [`OpId`]s in the same order as [`Self::ops`] -- `OpRow` is a pure
    /// render struct with no id of its own, so this is how a click or a key
    /// on a row finds the [`Op`] it names.
    pub op_ids: Vec<OpId>,
    /// The running op's `"COPYING ███████▊░░ 78.0%"`, for the status row.
    pub running_bar: Option<String>,
    pub has_forward: bool,
    pub trash_available: bool,
    pub show_hidden: bool,
    pub sort: SortOrder,
    /// The active frame's id, for [`App::scroll`]'s per-frame scroll map.
    pub frame_id: (usize, FrameId),
}

impl ViewData {
    fn empty() -> Self {
        Self {
            crumbs: Vec::new(),
            rule: String::new(),
            rows: rows::Snapshot::default(),
            cursor: 0,
            cursor_path: None,
            search_active: false,
            search_running: false,
            loading: true,
            error: None,
            truncated: false,
            filter: String::new(),
            marked: String::new(),
            dir_stats: None,
            space: None,
            active_dir: PathBuf::new(),
            home: PathBuf::new(),
            location: String::new(),
            preview_name: None,
            preview: None,
            ops: Vec::new(),
            ops_active: false,
            unmounting: None,
            op_ids: Vec::new(),
            running_bar: None,
            has_forward: false,
            trash_available: false,
            show_hidden: false,
            sort: SortOrder::default(),
            frame_id: (0, FrameId(0)),
        }
    }
}

/// The one picture this application has grown, kept between frames.
///
/// Scaling runs on the drawing thread, so it must not run per frame. It is
/// rebuilt only when the picture, the mode or the target size changes, and
/// there is exactly one of these because exactly one picture is ever on
/// screen: the preview's. Everything downstream -- the encoded protocol --
/// is STAR/CORE's cache's problem, keyed on the identity this carries.
struct Scaled {
    source: ImageId,
    mode: Scale,
    pixels: (u32, u32),
    image: Arc<RgbaImage>,
}

struct PaneView {
    dir: PathBuf,
    key: (usize, FrameId),
    rows: rows::Snapshot,
    cursor: usize,
    filter: String,
    loading: bool,
    error: Option<String>,
    truncated: bool,
    space: Option<(u64, u64)>,
    sort: crate::fold::sort::SortOrder,
}

fn place_items(state: &crate::fold::State) -> Vec<super::places::PlaceItem> {
    use super::places::{PlaceGroup, PlaceItem};
    use crate::fold::places::LocationKind;
    let mut items: Vec<_> = state
        .places
        .bookmarks
        .iter()
        .map(|b| PlaceItem {
            group: PlaceGroup::Bookmarks,
            name: b.name.clone(),
            path: b.path.clone(),
            unmount_source: None,
            info: None,
        })
        .collect();
    items.extend(state.places.locations.iter().map(|l| PlaceItem {
        group: match l.kind {
            LocationKind::Device => PlaceGroup::Devices,
            LocationKind::Volume => PlaceGroup::Volumes,
            LocationKind::Network => PlaceGroup::Network,
        },
        // An unlabeled volume often mounts under its UUID. Keep that path
        // searchable, but show the drive model in the narrow menu.
        name: l.info.as_ref()
            .filter(|info| info.uuid.as_deref() == Some(l.name.as_str()))
            .and_then(|info| info.label.as_ref().or(info.model.as_ref()))
            .unwrap_or(&l.name)
            .clone(),
        path: l.path.clone(),
        unmount_source: l.unmount_source.clone(),
        info: l.info.clone(),
    }));
    let folder = |name: &str, path: PathBuf| PlaceItem {
        group: PlaceGroup::Standard,
        name: name.into(),
        path,
        unmount_source: None,
        info: None,
    };
    items.push(folder("Home", state.home.clone()));
    items.extend(state.places.folders.iter().map(|b| folder(&b.name, b.path.clone())));
    items.push(folder("Root", PathBuf::from("/")));
    items
}

pub struct App {
    picker: Option<picker::Picker>,
    update_notices: Option<crate::updates::Notices>,
    pending_update_notices: std::collections::VecDeque<Vec<String>>,
    row_radius: usize,
    #[cfg(feature = "terminal-graphics")]
    graphical: Option<graphical::State>,
    tab_ui: HashMap<crate::fold::tab::TabId, workspace::UiContext>,
    closed_tab_ui: Vec<workspace::UiContext>,
    tab_picker: Option<super::tabs::Picker>,
    tab_hits: Vec<(Rect, super::tabs::Hit)>,
    tab_strip_offset: usize,
    audio_tab: Option<crate::fold::tab::TabId>,
    preserve_preview_scroll: bool,
    resume_video: Option<session::VideoSession>,
    session_writer: Option<session::Writer>,
    session_saved: Option<session::Session>,
    session_checked: Instant,
    dnd: wire_dnd::State,
    audio: AudioClient,
    audio_path: Option<PathBuf>,
    audio_error: Option<String>,
    audio_frame: Option<audio_embed::Frame>,
    audio_presentation: Option<Presentation>,
    audio_generation: u64,
    audio_activation: u64,
    audio_focus_origin: Option<(PathBuf, usize, bool)>,
    audio_graphics: super::audio_graphics::AudioGraphics,
    audio_cell_size: Option<(u16, u16)>,
    editor: Option<Editor>,
    editor_return_focus: Option<ModuleId>,
    archive_editor_poll: Option<Instant>,
    commander: bool,
    active_pane: usize,
    panes: Vec<PaneView>,
    places: Option<super::places::Places>,
    core: Handle,
    cfg: Config,
    cfg_path: PathBuf,
    session_path: Option<PathBuf>,
    theme: Theme,
    /// The name last resolved through the registry -- `cfg.ui.theme`'s
    /// value, kept alongside it so `t`/`T` can find where in
    /// `registry().selectable()` the current theme sits without re-deriving
    /// it from the resolved [`Theme`], which carries no name of its own.
    theme_name: String,
    /// What the system theme last was, while `theme_name` is `system`, so a
    /// change on the desktop -- a nextwm scheme switch, an Omarchy theme --
    /// re-dresses the application. Checked once a second.
    system_seen: Option<String>,
    system_checked: Instant,
    graphics: Graphics,
    layout: LayoutState,
    overlays: Overlays,
    /// Some while `/` is being typed.
    filter: Option<TextInput>,
    g_pending: bool,
    d_pending: bool,
    archive_activation: Option<PathBuf>,
    archive_transition: Option<Action>,
    archive_close_tab: Option<crate::fold::tab::TabId>,
    archive_resolution: Option<(crate::fold::ops::OpId, Action)>,
    note: Option<(String, NoteLevel, Instant)>,
    view: ViewData,
    seen_version: u64,
    seen_search_progress: usize,
    /// Per-frame list scroll, keyed by `FrameId` so a level's scroll survives
    /// backing out and returning to it.
    scroll: HashMap<(usize, FrameId), usize>,
    preview_scroll: usize,
    pdf_requested: Option<(u64, u32)>,
    extension_response_seen: Option<(u64, u64)>,
    extension_editor_inputs: std::collections::VecDeque<starfold_preview_protocol::Input>,
    extension_editor_inflight: Option<(u64, u64)>,
    extension_editor_polled: Option<Instant>,
    extension_editor_closed_path: Option<PathBuf>,
    extension_editor_transition: Option<preview_extensions::EditorTransition>,
    extension_transition_wait: bool,
    extension_resolving_changes: bool,
    extension_viewport_sent: Option<(u64, starfold_preview_protocol::Viewport)>,
    pending_preview_page: Option<u32>,
    ops_cursor: usize,
    ops_scroll: usize,
    prompted_trash_failures: HashSet<OpId>,
    prompted_elevated_failures: HashSet<OpId>,
    pending_elevated_delete: Option<OpId>,
    suppressed_trash_warnings: HashSet<trash_warning::DriveKey>,
    unmount_started: Option<(PathBuf, Instant)>,
    animation_started: Instant,
    preview_animation: Option<(Arc<starcore::animation::Animation>, Instant, usize)>,
    /// Every scrollbar the column drew last frame, and the one a press is
    /// holding -- see `starcore::chrome::scrollbar::Scrollbars`'s own doc for
    /// the contract [`App::scroll_bar_to`] keeps with it.
    bars: Bars,
    /// A late OSC 72 offer still belongs to the last scrollbar gesture
    /// until a new left press begins elsewhere.
    suppress_dnd_offer_until_press: bool,
    /// Destination edge currently driving an OSC 72 hover scroll.
    dnd_edge: Option<(Bar, i8, Instant)>,
    clicks: ClickTracker,
    /// Throw away what the diff believes is on the screen next frame -- see
    /// STAR/CORD's own `repaint` field, copied here for the same reason: an
    /// overlay that closes leaves cells behind it that nothing else will
    /// think to redraw.
    repaint: bool,
    quit: bool,
    tz: jiff::tz::TimeZone,
    /// The path the preview was last asked to build for, so the cursor
    /// moving is what re-asks for one rather than every frame doing it.
    last_preview_for: Option<PathBuf>,
    last_preview_stamp: Option<(u64, Option<std::time::SystemTime>)>,
    /// Keep Preview through focus changes until an explicit browser command.
    preview_focus_navigation: Option<u64>,
    /// The one picture this application has scaled, and what it was scaled
    /// from -- see [`Scaled`].
    scaled: Option<Scaled>,
    /// Every identity a protocol has been built under for the picture
    /// currently in the preview, the source's own included.
    ///
    /// `ImageId::of_arc` is an address, and an address is only an identity
    /// for as long as something holds the allocation. STAR/CORE's cache holds
    /// the source picture, but the ids derived from it name pixels this
    /// application made, and nothing in the cache ties those back to the
    /// address they came from. So when the preview's picture changes, every
    /// id built for the old one is forgotten at once, and a later picture
    /// landing on the freed address cannot be handed the old protocol.
    picture_ids: Vec<ImageId>,
    /// Set by the frame snapshots ([`Self::set_now`]) so a row's `time`
    /// column is pinned to [`crate::fold::testing::now`] rather than the
    /// real clock -- `refresh` falls back to [`std::time::SystemTime::now`]
    /// whenever this is `None`, which is always true outside a test.
    now_override: Option<std::time::SystemTime>,
}

impl App {
    /// Capture the current filtered/sorted listing, never a filesystem rescan.
    fn activate_entry(&mut self) {
        if self.editor_transition(preview_extensions::EditorTransition::Activate) {
            return;
        }
        let state = self.core.state();
        let Some(entry) = state.cursor_entry() else {
            return;
        };
        if (entry.kind == EntryKind::File || entry.link_kind == Some(EntryKind::File))
            && crate::fold::file_type::classify(&entry.path, &[])
                == crate::fold::file_type::FileType::Comic
        {
            let path = entry.path.clone();
            drop(state);
            self.layout.focus_set(ModuleId::Preview);
            self.layout.preview_open = true;
            if self.last_preview_for.as_ref() != Some(&path) {
                self.last_preview_for = Some(path.clone());
                self.core.send(Command::Preview(path));
            }
            self.repaint = true;
            return;
        }
        // Archive navigation is authoritative even before the audio helper's
        // supported-extension handshake has completed.
        if (entry.kind == EntryKind::File || entry.link_kind == Some(EntryKind::File))
            && (crate::fold::archive::Format::from_path(&entry.path).is_some()
                || state.preview.as_ref().is_some_and(|(path,preview)|path==&entry.path && matches!(preview.as_ref(),Preview::Document(d) if matches!(d.content,crate::fold::preview::model::Content::Archive(_)))))
        {
            drop(state);
            self.core.send(Command::Enter);
            return;
        }
        let activation_path = if crate::fold::location::is_archive(&entry.path)
            && entry.kind == EntryKind::File
            && crate::fold::archive::Format::from_path(&entry.path).is_none()
        {
            if let Some(local) = state.archive_materialized.get(&entry.path) {
                local.clone()
            } else {
                let key = entry.path.clone();
                drop(state);
                self.archive_activation = Some(key.clone());
                self.core.send(Command::Preview(key));
                self.layout.preview_open = true;
                return;
            }
        } else {
            entry.path.clone()
        };
        #[cfg(feature = "terminal-graphics")]
        if self
            .graphical
            .as_ref()
            .is_some_and(|state| state.can_play_video())
            && (entry.kind == EntryKind::File || entry.link_kind == Some(EntryKind::File))
            && crate::fold::file_type::classify(&entry.path, &[])
                == crate::fold::file_type::FileType::Video
        {
            let path = activation_path.clone();
            drop(state);
            self.activate_video_entry(path);
            return;
        }
        if !self.cfg.preview.audio_player.embeds(&self.cfg.open.command)
            || !(entry.kind == EntryKind::File || entry.link_kind == Some(EntryKind::File))
            || (self.audio.supports(&entry.path) != Some(true)
                && crate::fold::file_type::classify(&entry.path, &[])
                    != crate::fold::file_type::FileType::Audio)
        {
            drop(state);
            self.core.send(Command::Enter);
            return;
        }
        let path = activation_path;
        let candidates = if crate::fold::location::is_archive(&entry.path) {
            vec![path.clone()]
        } else {
            audio_candidates(&state)
        };
        drop(state);
        self.audio_generation = self.audio_generation.wrapping_add(1);
        self.audio_activation = self.audio_generation;
        self.audio_focus_origin = Some((path.clone(), self.active_pane, self.commander));
        self.audio_tab = Some(self.core.state().tabs.active().id);
        self.audio_path = Some(path.clone());
        self.audio_error = None;
        self.audio_frame = None;
        self.audio_presentation = None;
        self.audio_graphics.clear(&mut self.graphics);
        self.layout.audio_active = true;
        self.layout.preview_open = true;
        self.forget_picture();
        let presentation = self.audio_presentation_for(Rect::new(0, 0, 58, 5));
        if let Err(error) = self.audio.activate(path, candidates, presentation) {
            self.audio_error = Some(error);
        }
        self.repaint = true;
    }

    fn stop_audio(&mut self) {
        #[cfg(feature = "terminal-graphics")]
        self.close_audio_relay();
        #[cfg(feature = "terminal-graphics")]
        if let Some(state) = self.graphical.as_mut() {
            state.audio_pointer_held = false;
        }
        if let Err(error) = self.audio.stop() {
            self.note = Some((error, NoteLevel::Error, Instant::now()));
        }
        self.audio_generation = self.audio_generation.wrapping_add(1);
        self.audio_activation = self.audio_generation;
        self.audio_focus_origin = None;
        self.audio_graphics.clear(&mut self.graphics);
        self.audio_path = None;
        self.audio_tab = None;
        self.audio_frame = None;
        self.audio_error = None;
        self.audio_presentation = None;
        self.layout.audio_active = false;
        self.last_preview_for = None;
        self.repaint = true;
    }

    /// Where the player goes in the preview pane.
    fn audio_body(&self, area: Rect) -> Rect {
        audio_body_with(area, self.audio_headless())
    }

    /// Whether the player fills the preview pane with no header above it: the
    /// desk chrome, drawn in pixels, where AMP's deck is its own cabinet.
    fn audio_headless(&self) -> bool {
        #[cfg(feature = "terminal-graphics")]
        return self.theme.desktop_chrome()
            && self
                .graphical
                .as_ref()
                .is_some_and(|s| s.uses_pixel_layout());
        #[cfg(not(feature = "terminal-graphics"))]
        false
    }

    fn audio_presentation_for(&self, body: Rect) -> Presentation {
        #[cfg(feature = "terminal-graphics")]
        let native = self
            .graphical
            .as_ref()
            .is_some_and(|s| !s.cell_mode && s.surface_mode);
        let rgb = |c: starcore::theme::color::Rgb| [c.r, c.g, c.b];
        let (bg, inset_bg) = (rgb(self.theme.panel_bg), None);
        #[cfg(feature = "terminal-graphics")]
        let (bg, inset_bg) = if native {
            (rgb(self.theme.rack.frame), Some(rgb(self.theme.rack.inset)))
        } else {
            (bg, inset_bg)
        };
        let (fg, muted, accent) = (
            rgb(self.theme.panel_fg),
            rgb(self.theme.dim),
            rgb(self.theme.accent),
        );
        #[cfg(feature = "terminal-graphics")]
        let (bg, inset_bg, fg, muted, accent) = match self.theme.rack.desk().filter(|_| native) {
            Some(d) => (rgb(d.face), Some(rgb(d.field)), rgb(d.ink), rgb(d.dim), rgb(d.title)),
            None => (bg, inset_bg, fg, muted, accent),
        };
        Presentation {
            generation: self.audio_generation,
            width: body.width,
            height: body.height,
            focused: self.layout.focus() == ModuleId::Preview,
            graphics: self.audio_graphics_config(),
            pixel_size: {
                #[cfg(feature = "terminal-graphics")]
                {
                    self.native_audio_target(body)
                        .filter(|_| {
                            self.audio.native_pixels_available()
                                && self.audio_graphics_config().is_some()
                        })
                        .map(|r| [r.width, r.height])
                }
                #[cfg(not(feature = "terminal-graphics"))]
                {
                    None
                }
            },
            visible: self.audio_here() && self.layout.preview_open,
            native_skins: {
                #[cfg(feature = "terminal-graphics")]
                {
                    // A desktop theme dresses the plain player itself.
                    self.theme.rack.desk().is_none()
                        && self
                            .graphical
                            .as_ref()
                            .is_some_and(|state| !state.cell_mode && state.skin_mode)
                }
                #[cfg(not(feature = "terminal-graphics"))]
                {
                    false
                }
            },
            chrome: {
                #[cfg(feature = "terminal-graphics")]
                {
                    self.theme
                        .rack
                        .desk()
                        .filter(|_| native)
                        .and_then(|d| d.chrome.player_chrome())
                }
                #[cfg(not(feature = "terminal-graphics"))]
                {
                    None
                }
            },
            native_surface: {
                #[cfg(feature = "terminal-graphics")]
                {
                    self.graphical
                        .as_ref()
                        .is_some_and(|state| !state.cell_mode && state.surface_mode)
                }
                #[cfg(not(feature = "terminal-graphics"))]
                {
                    false
                }
            },
            theme: audio_embed::Palette {
                bg,
                inset_bg,
                fg,
                muted,
                accent,
                selected: rgb(self.theme.row_selected_bg),
                border: rgb(self.theme.border),
                error: rgb(self.theme.error),
            },
        }
    }

    fn audio_graphics_config(&self) -> Option<audio_embed::GraphicsConfig> {
        #[cfg(feature = "terminal-graphics")]
        let graphical = self
            .graphical
            .as_ref()
            .is_some_and(|state| !state.cell_mode);
        #[cfg(not(feature = "terminal-graphics"))]
        let graphical = false;
        if self.cfg.preview.audio_buttons != AudioButtons::Auto
            || !self.audio.transport_images_available()
            || (!self.graphics.pictures_available() && !graphical)
        {
            return None;
        }
        #[allow(unused_mut)]
        let (mut cell_width, mut cell_height) = self.audio_cell_size?;
        #[cfg(feature = "terminal-graphics")]
        if !self.audio.native_pixels_available() {
            if let Some((body, target)) = self.layout.last.as_ref().and_then(|r| {
                let body = self.audio_body(r.rect_of(ModuleId::Preview));
                self.native_audio_target(body).map(|target| (body, target))
            }) {
                cell_width = (target.width / body.width.max(1)).clamp(1, 64);
                cell_height = (target.height / body.height.max(1)).clamp(1, 128);
            }
        }
        if !(1..=64).contains(&cell_width) || !(1..=128).contains(&cell_height) {
            return None;
        }
        Some(audio_embed::GraphicsConfig {
            cell_width,
            cell_height,
        })
    }

    fn toggle_audio_buttons(&mut self) {
        let next = self.cfg.preview.audio_buttons.next();
        self.cfg.preview.audio_buttons = next;
        self.audio_graphics.clear(&mut self.graphics);
        self.audio_frame = None;
        self.audio_presentation = None;
        let message = match next {
            AudioButtons::Text => "STAR/AMP buttons: text",
            AudioButtons::Auto if !self.audio.transport_images_available() => {
                "STAR/AMP buttons: auto; update STAR/AMP for graphical controls"
            }
            AudioButtons::Auto if self.audio_graphics_config().is_none() => {
                "STAR/AMP buttons: auto; this terminal uses text fallback"
            }
            AudioButtons::Auto => "STAR/AMP buttons: pictures",
        };
        if let Err(error) = starcore::config::edit::set(
            &self.cfg_path,
            "preview",
            "audio_buttons",
            &starcore::config::edit::Value::Str(next.name().to_owned()),
        ) {
            self.note = Some((
                format!("{message}; could not save preference: {error}"),
                NoteLevel::Warning,
                Instant::now(),
            ));
        } else {
            self.note = Some((message.into(), NoteLevel::Info, Instant::now()));
        }
        self.repaint = true;
    }

    fn poll_audio(&mut self) {
        let visible = self.audio_here() && self.layout.preview_open;
        if let Some(presentation) = self
            .audio_presentation
            .as_mut()
            .filter(|p| p.native_surface && p.visible != visible)
        {
            presentation.visible = visible;
            if let Err(error) = self.audio.configure(presentation.clone()) {
                self.audio_error = Some(error);
            }
        }
        for event in self.audio.take_events() {
            match event {
                #[cfg(feature = "terminal-graphics")]
                audio_embed::Event::AudioOpen { generation, epoch }
                    if generation == self.audio_activation =>
                {
                    if let Some(state) = self.graphical.as_mut().filter(|s| s.audio_local) {
                        state.audio_epoch = Some(epoch);
                        state.effects.push(
                            starcore::terminal_graphics::protocol::ServerMessage::Media {
                                message: starcore::terminal_graphics::media::ToClient::AudioOpen {
                                    session: generation,
                                    epoch,
                                },
                            },
                        );
                    }
                }
                audio_embed::Event::Accepted { generation }
                    if generation == self.audio_activation =>
                {
                    if let Some((path, pane, commander)) = self.audio_focus_origin.take() {
                        let still_at_track = self
                            .core
                            .state()
                            .cursor_entry()
                            .is_some_and(|entry| entry.path == path);
                        if self.audio_here()
                            && self.layout.focus() == ModuleId::Stack
                            && self.active_pane == pane
                            && self.commander == commander
                            && still_at_track
                        {
                            self.layout.focus_set(ModuleId::Preview);
                            self.repaint = true;
                        }
                    }
                }
                audio_embed::Event::Fallback {
                    generation,
                    path,
                    reason,
                } if generation == self.audio_activation => {
                    self.stop_audio();
                    self.core.send(Command::OpenExternal(path));
                    self.note = Some((reason, NoteLevel::Info, Instant::now()));
                }
                audio_embed::Event::Error {
                    generation,
                    message,
                } if generation == self.audio_activation => {
                    self.audio_error = Some(message);
                    self.audio_frame = None;
                }
                audio_embed::Event::Notice {
                    generation,
                    message,
                } if generation == self.audio_activation => {
                    self.note = Some((message, NoteLevel::Warning, Instant::now()));
                    self.repaint = true;
                }
                audio_embed::Event::Stopped { generation }
                    if generation == self.audio_activation =>
                {
                    self.stop_audio()
                }
                audio_embed::Event::Status { generation, status }
                    if generation == self.audio_activation =>
                {
                    if let Some(path) = status.path {
                        self.audio_path = Some(path);
                    }
                    if status.playing {
                        #[cfg(feature = "terminal-graphics")]
                        let local_output_failed = self.graphical.as_ref().is_some_and(|s| {
                            s.audio_local && s.audio_epoch.is_none() && self.audio_error.is_some()
                        });
                        #[cfg(not(feature = "terminal-graphics"))]
                        let local_output_failed = false;
                        if !local_output_failed {
                            self.audio_error = None;
                        }
                    }
                }
                _ => {}
            }
        }
        if let Some(mut frame) = self.audio.take_frame() {
            if self.audio_path.is_some() && frame.generation == self.audio_generation {
                // A desktop theme draws the player's chrome itself. Pointer
                // targets stay the helper's, so this happens once on receipt.
                #[cfg(feature = "terminal-graphics")]
                if let (Some(d), Some(surface)) = (
                    self.theme.rack.desk().filter(|d| !d.outline()),
                    frame.surface.as_mut(),
                ) {
                    let mut dressed = surface.clone().with_bundled_ui_text();
                    d.dress_player(&mut dressed);
                    *surface = dressed;
                }
                self.audio_frame = Some(frame);
            }
        }
    }

    fn audio_key(&mut self, key: KeyEvent) -> bool {
        use starcore::crossterm::event::KeyModifiers;
        if key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
        {
            return false;
        }
        if matches!(key.code, KeyCode::Char('w' | 'W' | 'd'))
            && !self.audio.player_styles_available()
        {
            self.note = Some((
                "Update STAR/AMP for visualizer and seek styles".into(),
                NoteLevel::Info,
                Instant::now(),
            ));
            self.repaint = true;
            return true;
        }
        let (action, value) = match key.code {
            #[cfg(feature = "terminal-graphics")]
            KeyCode::Char('a' | 'A') if self.audio_output_word().is_some() => {
                self.toggle_audio_output();
                return true;
            }
            KeyCode::Char('o') => {
                self.toggle_audio_buttons();
                return true;
            }
            KeyCode::Char('O') => {
                self.act(Action::OpenExternal);
                return true;
            }
            KeyCode::Char('w') => ("next_visualizer", None),
            KeyCode::Char('W') => ("prev_visualizer", None),
            KeyCode::Char('d') => ("next_seek_style", None),
            KeyCode::Char(' ') | KeyCode::Enter => ("toggle_pause", None),
            KeyCode::Char('[') => ("prev", None),
            KeyCode::Char(']') => ("next", None),
            KeyCode::Left => ("seek_by", Some(-5.0)),
            KeyCode::Right => ("seek_by", Some(5.0)),
            KeyCode::Char('+') | KeyCode::Char('=') => ("volume_by", Some(0.05)),
            KeyCode::Char('-') => ("volume_by", Some(-0.05)),
            KeyCode::Char('x') | KeyCode::Esc => {
                self.stop_audio();
                return true;
            }
            _ => return false,
        };
        if let Err(error) = self.audio.control(action, value) {
            self.audio_error = Some(error);
        }
        true
    }

    fn draw_audio(&mut self, area: Rect, buf: &mut Buffer) {
        use starcore::chrome::frame;
        let words = self.panel_words(ModuleId::Preview);
        frame::frame(
            area,
            buf,
            &frame::Frame {
                theme: &self.theme,
                focused: self.layout.focus() == ModuleId::Preview,
                title: "Preview",
                detail: Some("S T A R / A M P · embed"),
                heading: true,
                badge: None,
                footer: None,
                words: &words,
            },
        );
        let body = self.audio_body(area);
        let mut presentation = self.audio_presentation_for(body);
        if self.audio_presentation.as_ref() != Some(&presentation) {
            self.audio_generation = self.audio_generation.wrapping_add(1);
            presentation.generation = self.audio_generation;
            self.audio_frame = None;
            self.audio_graphics.clear(&mut self.graphics);
            if let Err(error) = self.audio.configure(presentation.clone()) {
                self.audio_error = Some(error);
            }
            self.audio_presentation = Some(presentation);
        }
        if let Some(error) = &self.audio_error {
            self.audio_graphics.clear(&mut self.graphics);
            let text =
                format!("STAR/AMP: {error}\n\nO external open · o buttons · x stop · i close");
            starcore::ratatui::widgets::Paragraph::new(text)
                .style(Style::default().fg(panels::rgb(self.theme.error)))
                .wrap(starcore::ratatui::widgets::Wrap { trim: true })
                .render(body, buf);
            return;
        }
        let Some(frame) = &self.audio_frame else {
            panels::empty(body, buf, &self.theme, "starting STAR/AMP…");
            return;
        };
        if frame.width != body.width || frame.height != body.height {
            return;
        }
        for (index, cell) in frame.cells.iter().enumerate() {
            if body.width == 0 {
                break;
            }
            let x = index % usize::from(body.width);
            let y = index / usize::from(body.width);
            if y >= usize::from(body.height) {
                break;
            }
            let rgb = |c: [u8; 3]| starcore::ratatui::style::Color::Rgb(c[0], c[1], c[2]);
            buf[(body.x + x as u16, body.y + y as u16)]
                .set_symbol(&cell.symbol)
                .set_style(
                    Style::default()
                        .fg(rgb(cell.fg))
                        .bg(rgb(cell.bg))
                        .add_modifier(Modifier::from_bits_truncate(cell.modifiers)),
                );
        }
        if self.audio_graphics_config().is_some()
            && !self.overlays.is_open()
            && self.places.is_none()
        {
            self.audio_graphics
                .draw(&frame.images, body, &mut self.graphics, buf);
        } else {
            self.audio_graphics.clear(&mut self.graphics);
        }
    }

    fn open_places(&mut self, bookmark: bool) {
        let state = self.core.state();
        let mut places = super::places::Places::new(place_items(&state));
        #[cfg(feature = "terminal-graphics")]
        if self.layout.outline && self.graphical.as_ref().is_some_and(|g| g.supports_dropdown()) {
            places.begin_dropdown();
        }
        places.select_containing_mount(&self.view.active_dir);
        places.set_status(
            state.places.loading,
            state.places.error.clone(),
            state.places.unmounting.clone(),
        );
        drop(state);
        if bookmark {
            let path = self.view.active_dir.clone();
            let name = self
                .core
                .state()
                .places
                .bookmarks
                .iter()
                .find(|bookmark| bookmark.path == path)
                .map(|bookmark| bookmark.name.clone())
                .unwrap_or_else(|| display_name(&path));
            places.begin_bookmark(path, name);
        }
        self.places = Some(places);
        self.core.send(Command::RefreshPlaces);
        self.repaint = true;
    }

    fn place_action(&mut self, action: super::places::PlaceAction) {
        use super::places::PlaceAction;
        match action {
            #[cfg(feature = "terminal-graphics")]
            PlaceAction::BookmarkHere => self.open_places(true),
            PlaceAction::Consumed => {}
            PlaceAction::Quit => {
                self.places = None;
                self.act(Action::Quit);
            }
            PlaceAction::Close => self.places = None,
            PlaceAction::Open(path) => {
                self.core.send(Command::Push(path));
                self.layout.focus_set(ModuleId::Stack);
                self.places = None;
            }
            PlaceAction::SaveBookmark { path, name } => {
                self.core.send(Command::SaveBookmark { path, name })
            }
            PlaceAction::RenameBookmark { path, name } => {
                self.core.send(Command::RenameBookmark { path, name })
            }
            PlaceAction::RemoveBookmark(path) => self.core.send(Command::RemoveBookmark(path)),
            PlaceAction::Unmount { path, source } => {
                self.core.send(Command::UnmountPlace { path, source })
            }
            PlaceAction::EmptyTrash(path) => self.core.send(Command::EmptyDriveTrash(path)),
            PlaceAction::Refresh => self.core.send(Command::RefreshPlaces),
        }
        self.repaint = true;
    }

    fn focus_pane(&mut self, pane: usize) {
        self.filter = None;
        self.core.send(Command::FocusPane(pane));
        self.layout.focus_set(ModuleId::Stack);
        self.preview_focus_navigation = (self.last_preview_for.is_some()
            || self.core.state().preview.is_some())
        .then(|| self.core.state().navigation_generation());
        self.refresh();
    }

    fn pane_view(&self, pane: usize) -> panels::stack::View<'_> {
        let p = &self.panes[pane];
        panels::stack::View {
            theme: &self.theme,
            focused: self.layout.focus() == ModuleId::Stack && pane == self.active_pane,
            crumbs: &[],
            rule: home_relative(&p.dir, &self.view.home),
            rows: p.rows.window(),
            cursor: p.cursor,
            scroll: self.scroll.get(&p.key).copied().unwrap_or(0),
            fold_rows: 0,
            loading: p.loading,
            loading_spinner: self.reading_spinner(),
            filter: if p.filter.is_empty() {
                None
            } else {
                Some(&p.filter)
            },
            error: p.error.as_deref(),
            truncated: p.truncated,
            space: p.space,
        }
    }

    /// Build the window. Never touches the terminal -- see [`Self::run`],
    /// which is the only thing that does.
    pub fn new(
        core: Handle,
        cfg: Config,
        cfg_path: PathBuf,
        session_path: Option<PathBuf>,
        mut graphics: Graphics,
    ) -> Self {
        let (theme, _reason) = theme::registry().resolve_named(&cfg.ui.theme);
        let theme_name = cfg.ui.theme.clone();
        let layout = LayoutState::new(cfg.ui.preview_rows, cfg.ui.ops_rows, cfg.ui.fold_rows);
        let audio_cell_size = transport_cell_size(&mut graphics);

        let picker = picker::Picker::from_env();
        let session_path = session_path.filter(|_| picker.is_none());
        let mut app = Self {
            picker,
            row_radius: 24,
            #[cfg(feature = "terminal-graphics")]
            graphical: None,
            tab_ui: HashMap::new(),
            closed_tab_ui: vec![],
            tab_picker: None,
            tab_hits: vec![],
            tab_strip_offset: 0,
            audio_tab: None,
            preserve_preview_scroll: false,
            resume_video: None,
            session_writer: None,
            session_saved: None,
            session_checked: Instant::now(),
            dnd: wire_dnd::State::default(),
            audio: AudioClient::new(),
            audio_path: None,
            audio_error: None,
            audio_frame: None,
            audio_presentation: None,
            audio_generation: 0,
            audio_activation: 0,
            audio_focus_origin: None,
            audio_graphics: super::audio_graphics::AudioGraphics::default(),
            audio_cell_size,
            editor: None,
            editor_return_focus: None,
            archive_editor_poll: None,
            commander: false,
            active_pane: 0,
            panes: Vec::new(),
            places: None,
            core,
            cfg,
            cfg_path,
            session_path,
            theme,
            theme_name,
            system_seen: None,
            system_checked: Instant::now(),
            graphics,
            layout,
            overlays: Overlays::new(),
            filter: None,
            g_pending: false,
            d_pending: false,
            archive_activation: None,
            archive_transition: None,
            archive_close_tab: None,
            archive_resolution: None,
            note: None,
            update_notices: crate::updates::Notices::start(),
            pending_update_notices: std::collections::VecDeque::new(),
            view: ViewData::empty(),
            // Never equal to a fresh `State`'s starting version, so the
            // first `refresh` always copies a `ViewData` out rather than
            // seeing "nothing changed" and leaving the empty one in place.
            seen_version: u64::MAX,
            seen_search_progress: usize::MAX,
            scroll: HashMap::new(),
            preview_scroll: 0,
            pdf_requested: None,
            extension_response_seen: None,
            extension_editor_inputs: Default::default(),
            extension_editor_inflight: None,
            extension_editor_polled: None,
            extension_editor_closed_path: None,
            extension_editor_transition: None,
            extension_transition_wait: false,
            extension_resolving_changes: false,
            extension_viewport_sent: None,
            pending_preview_page: None,
            ops_cursor: 0,
            ops_scroll: 0,
            prompted_trash_failures: HashSet::new(),
            prompted_elevated_failures: HashSet::new(),
            pending_elevated_delete: None,
            suppressed_trash_warnings: HashSet::new(),
            unmount_started: None,
            animation_started: Instant::now(),
            preview_animation: None,
            bars: Bars::new(),
            suppress_dnd_offer_until_press: false,
            dnd_edge: None,
            clicks: ClickTracker::new(),
            repaint: true,
            quit: false,
            tz: jiff::tz::TimeZone::system(),
            last_preview_for: None,
            last_preview_stamp: None,
            preview_focus_navigation: None,
            scaled: None,
            picture_ids: Vec::new(),
            now_override: None,
        };
        app.core.send(Command::LoadPlaces(
            app.cfg_path.with_file_name("bookmarks.toml"),
        ));
        app.init_workspaces();
        if app.picker.is_some() {
            app.layout.preview_open = false;
        }
        app.refresh();
        app
    }

    /// Take over the terminal and run until something says to stop.
    ///
    /// The probe is before `term::init` and the restore is before the result
    /// is returned, so a failure inside the loop still leaves a usable
    /// terminal behind -- see `docs/graphics.md`'s probe-before-raw-mode
    /// rule.
    pub fn run(
        core: Handle,
        cfg: Config,
        cfg_path: PathBuf,
        session_path: Option<PathBuf>,
    ) -> Result<()> {
        let graphics = Graphics::probe_if_tty(Mode::parse(&cfg.ui.graphics));
        graphics.log_capabilities();
        let mut app = App::new(core, cfg, cfg_path, session_path, graphics);

        let mut term = term::init()?;
        app.dnd_query();
        let result = app.event_loop(&mut term);
        app.editor = None;
        app.stop_audio();
        app.dnd_stop();
        term::restore()?;

        app.save_workspace(true);
        app.session_writer = None;
        app.tab_ui.clear();
        app.core.send(Command::Shutdown);
        result
    }

    fn event_loop(&mut self, term: &mut Tui) -> Result<()> {
        while !self.quit {
            if let Some(op) = self.pending_elevated_delete.take() {
                term::restore()?;
                let authorization = std::process::Command::new("sudo")
                    .args(["-v", "-p", "STAR/FOLD administrator password: "])
                    .status();
                *term = term::init()?;
                self.repaint = true;
                match authorization {
                    Ok(status) if status.success() => {
                        self.core.send(Command::QueueElevatedDelete(op))
                    }
                    Ok(_) => {
                        self.note = Some((
                            "Administrator authorization was cancelled or denied".into(),
                            NoteLevel::Warning,
                            Instant::now(),
                        ));
                    }
                    Err(error) => {
                        self.note = Some((
                            format!("Could not run sudo: {error}"),
                            NoteLevel::Error,
                            Instant::now(),
                        ));
                    }
                }
            }
            self.tick();

            // Keep clears, graphics updates and cell diffs in one terminal
            // frame. Otherwise a menu transition can expose the cleared
            // screen, or half of the popup, before the draw has finished.
            // Unsupported terminals ignore the synchronization sequences.
            std::io::stdout().sync_update(|_| -> Result<()> {
                if std::mem::take(&mut self.repaint) {
                    // Terminal::clear queries the cursor and can time out
                    // before the first frame. Resize invalidates the buffers
                    // without that round trip, even at the same dimensions.
                    term.resize(term.size()?.into())?;
                }
                term.draw(|f| {
                    self.draw(f.area(), f.buffer_mut());
                })?;
                Ok(())
            })??;

            if event::poll(FRAME)? {
                // OSC 72 file content arrives in 4 KiB chunks. Drain a
                // bounded batch without delaying a repaint for seconds on a
                // fast stream. More than one chunk still fits in each frame.
                let batch_started = Instant::now();
                for _ in 0..2048 {
                    match event::read()? {
                        TermEvent::Key(k) if k.kind == KeyEventKind::Press => self.key(k),
                        TermEvent::Mouse(m) => self.mouse(m),
                        TermEvent::Osc72(raw) => self.dnd_message(&raw),
                        // A font zoom arrives as a resize, and it changes the
                        // cell size any built protocol was sized for.
                        TermEvent::Resize(..) => {
                            self.layout.preview_resize = None;
                            self.graphics.remeasure();
                            self.audio_cell_size = transport_cell_size(&mut self.graphics);
                            self.audio_graphics.clear(&mut self.graphics);
                            self.repaint = true;
                        }
                        TermEvent::Paste(text) => {
                            if self.picker_paste(&text) || self.extension_editor_paste(&text) {
                                self.repaint = true;
                            } else if self.editor.is_some()
                                && self.layout.focus() == ModuleId::Preview
                            {
                                self.editor_paste(&text);
                            } else if self.overlays.paste(&text) {
                                self.repaint = true;
                            } else if let Some(input) = self.filter.as_mut() {
                                input.paste(&text);
                                let text = input.text().to_string();
                                self.core.send(Command::SetFilter(text));
                            }
                        }
                        TermEvent::FocusLost => {
                            self.layout.preview_resize = None;
                        }
                        TermEvent::FocusGained => {}
                        _ => {}
                    }
                    if batch_started.elapsed() >= Duration::from_millis(16)
                        || !event::poll(Duration::ZERO)?
                    {
                        break;
                    }
                }
            }
        }
        Ok(())
    }

    fn native_animation_playback(&self) -> bool {
        #[cfg(feature = "terminal-graphics")]
        {
            self.graphical
                .as_ref()
                .is_some_and(|state| !state.cell_mode && state.animated_images)
        }
        #[cfg(not(feature = "terminal-graphics"))]
        {
            false
        }
    }

    fn advance_preview_animation(&mut self) {
        if self.native_animation_playback() || !self.layout.preview_open {
            return;
        }
        let Some((sequence, started, index)) = &mut self.preview_animation else {
            return;
        };
        let next = sequence.index(started.elapsed());
        if next == *index {
            return;
        }
        *index = next;
        let Ok(data) = sequence.frame(next) else {
            return;
        };
        let (width, height) = data.dimensions();
        self.view.preview = Some(Arc::new(Preview::Image {
            data,
            width,
            height,
            format: "gif",
        }));
        self.forget_picture();
        self.repaint = true;
    }

    /// Refresh system colors and the active Playtronics workspace once a second.
    fn follow_system_theme(&mut self, now: Instant) {
        let following = ["system", "auto"]
            .iter()
            .any(|n| self.theme_name.eq_ignore_ascii_case(n));
        if now.duration_since(self.system_checked) < Duration::from_secs(1) {
            return;
        }
        self.system_checked = now;
        let accent_changed = self.theme.playtronics_changed();
        if !following {
            self.system_seen = None;
            if accent_changed {
                self.theme = theme::registry().resolve_named(&self.theme_name).0;
                self.repaint = true;
            }
            return;
        }
        let seen = format!(
            "{:?} {}",
            starcore::theme::system::detect(),
            starcore::theme::system::prefers_dark()
        );
        if !accent_changed && self.system_seen.as_ref() == Some(&seen) {
            return;
        }
        // The first look only records: the theme was resolved at startup.
        if self.system_seen.replace(seen).is_some() || accent_changed {
            self.theme = theme::registry().resolve_named(&self.theme_name).0;
            self.repaint = true;
        }
    }

    pub fn tick(&mut self) {
        let now = Instant::now();
        self.follow_system_theme(now);
        if !self.overlays.is_open() {
            if let Some(lines) = self.pending_update_notices.pop_front() {
                self.overlays.open_update(lines);
                self.repaint = true;
            }
        }
        if !self.overlays.is_open() {
            if let Some(notices) = &self.update_notices {
                if let Some(lines) = notices.poll() {
                    self.overlays.open_update(lines);
                    notices.shown();
                    self.repaint = true;
                }
            }
        }
        self.overlays.tick(now);
        if let Some(picker) = &mut self.tab_picker {
            picker.tick(now);
        }
        self.save_workspace(false);
        self.poll_parked_editors();
        self.dnd_poll_completion();
        let batch: Vec<Event> = self.core.drain().take(DRAIN_CAP).collect();
        for event in batch {
            match event {
                Event::TransferRevealed => {
                    self.filter = None;
                    self.layout.focus_set(ModuleId::Stack);
                    self.repaint = true;
                }
                Event::Recovery => self.overlays.sync_recovery(&self.core.state()),
                Event::Note(note) => {
                    self.note = Some((note.text, note.level, Instant::now()));
                }
                Event::Conflicts(op) => {
                    let here = {
                        let state = self.core.state();
                        let here = state
                            .queue
                            .iter()
                            .find(|o| o.id == op)
                            .is_some_and(|o| o.origin_tab == Some(state.tabs.active().id));
                        here
                    };
                    if here {
                        self.open_conflicts(op);
                    }
                }
                Event::ImportReady(op) => self.dnd_start_remote(op),
                Event::Queue(op) if self.dnd.import_op == Some(op) => {
                    let stopped = self
                        .core
                        .state()
                        .queue
                        .iter()
                        .find(|entry| entry.id == op)
                        .is_some_and(|entry| {
                            matches!(entry.status, OpStatus::Failed | OpStatus::Cancelled)
                        });
                    if stopped {
                        self.dnd_cancel_choice();
                    }
                }
                // Every other event, `Refresh` included, means only "go
                // re-read the truth" -- which `refresh` below does anyway,
                // guarded by the version it already has to check.
                _ => {}
            }
        }
        if let Some(op) = self.dnd.import_op {
            if self.dnd.pending_paths.is_some() {
                let status = self
                    .core
                    .state()
                    .queue
                    .iter()
                    .find(|entry| entry.id == op)
                    .map(|entry| entry.status);
                match status {
                    Some(OpStatus::Running) => self.dnd_start_remote(op),
                    Some(OpStatus::Failed | OpStatus::Cancelled) | None => self.dnd_cancel_choice(),
                    _ => {}
                }
            }
        }
        self.refresh();
        self.advance_preview_animation();
        self.offer_trash_fallback();
        self.offer_elevated_delete();

        self.dnd_autoscroll();

        self.follow_preview_editor();
        self.poll_editor();
        if self
            .archive_editor_poll
            .is_none_or(|t| t.elapsed() >= std::time::Duration::from_millis(250))
        {
            self.archive_editor_poll = Some(Instant::now());
            self.core.send(Command::SyncArchiveEdits);
        }

        self.poll_audio();
        self.extension_editor_pump();
        self.editor_transition_pump();
        if self.extension_interactive()
            && self.extension_editor_transition.is_none()
            && self.layout.is_open(ModuleId::Preview)
            && self.preview_extension_poll_ready()
        {
            self.extension_input(starfold_preview_protocol::Input::Action {
                action: "refresh".into(),
            });
        }

        if self.extension_interactive() && self.last_preview_for.is_none() {
            self.last_preview_for = self
                .core
                .state()
                .preview
                .as_ref()
                .map(|(path, _)| path.clone());
            self.last_preview_stamp = self
                .core
                .state()
                .cursor_entry()
                .map(|e| (e.len, e.modified));
        }
        if self
            .preview_focus_navigation
            .is_some_and(|generation| generation != self.core.state().navigation_generation())
        {
            self.preview_focus_navigation = None;
        }
        // The preview follows the cursor: a change of entry (or the panel
        // opening on one it had not asked for yet) is what re-sends
        // `Command::Preview`, not every frame.
        let stamp = self
            .core
            .state()
            .cursor_entry()
            .map(|e| (e.len, e.modified));
        if self.editor.is_none()
            && self.preview_focus_navigation.is_none()
            && !self.audio_here()
            && self.extension_editor_transition.is_none()
            && self.extension_editor_closed_path.as_ref() != self.view.cursor_path.as_ref()
            && self.layout.is_open(ModuleId::Preview)
            && (self.view.cursor_path != self.last_preview_for || stamp != self.last_preview_stamp)
        {
            self.extension_editor_closed_path = None;
            self.last_preview_stamp = stamp;
            if self.preserve_preview_scroll {
                self.preserve_preview_scroll = false;
            } else {
                self.preview_scroll = 0;
                self.pending_preview_page = None;
            }
            self.pdf_requested = None;
            self.last_preview_for = self.view.cursor_path.clone();
            if let Some(path) = self.last_preview_for.clone() {
                if !self
                    .editor_transition(preview_extensions::EditorTransition::Preview(path.clone()))
                {
                    self.core.send(Command::Preview(path));
                }
            }
        }
        if let Some(page) = self.pending_preview_page {
            if let Some(Preview::Document(document)) = self.view.preview.as_deref() {
                match &document.content {
                    crate::fold::preview::model::Content::Pages(pages) => {
                        if let Some(index) = pages.iter().position(|p| p.number == page) {
                            let width = self
                                .layout
                                .last
                                .as_ref()
                                .map(|r| {
                                    panels::preview::content_rect(r.rect_of(ModuleId::Preview))
                                        .width
                                })
                                .unwrap_or(80);
                            self.preview_scroll = self.preview_scroll.saturating_add(
                                pages[..index]
                                    .iter()
                                    .map(|p| panels::preview::page_rows(p, width))
                                    .sum::<usize>(),
                            );
                            self.pending_preview_page = None;
                        } else if document.total_pages.is_some_and(|total| page > total) {
                            self.pending_preview_page = None;
                        } else {
                            let generation = self.core.state().preview_generation;
                            if self.pdf_requested != Some((generation, page)) {
                                self.pdf_requested = Some((generation, page));
                                let path = self
                                    .core
                                    .state()
                                    .preview
                                    .as_ref()
                                    .map(|(path, _)| path.clone());
                                if let Some(path) = path {
                                    self.core.send(Command::PreviewPage {
                                        path,
                                        generation,
                                        page,
                                    });
                                }
                            }
                        }
                    }
                    _ => self.pending_preview_page = None,
                }
            }
        }
    }

    fn offer_trash_fallback(&mut self) {
        if self.overlays.is_open() {
            return;
        }
        let failure = {
            let state = self.core.state();
            let found = state.queue.iter().find_map(|op| {
                if op.origin_tab.is_some_and(|id| id != state.tabs.active().id) {
                    return None;
                }
                let reason = op.trash_failure.as_ref()?;
                (!self.prompted_trash_failures.contains(&op.id))
                    .then(|| (op.id, op.sources[0].clone(), reason.clone()))
            });
            found
        };
        if let Some((id, path, reason)) = failure {
            self.prompted_trash_failures.insert(id);
            self.overlays
                .open_confirm(Confirm::trash_failed(path, &reason));
            self.repaint = true;
        }
    }

    fn offer_elevated_delete(&mut self) {
        if self.overlays.is_open() {
            return;
        }
        let failed_id = {
            let state = self.core.state();
            let found = state.queue.iter().find_map(|op| {
                if op.origin_tab.is_some_and(|id| id != state.tabs.active().id)
                    || op.status != OpStatus::Failed
                    || self.prompted_elevated_failures.contains(&op.id)
                {
                    return None;
                }
                super::overlays::failure::Failure::from_op(op).sudo_retry
            });
            found
        };
        if let Some(id) = failed_id {
            self.prompted_elevated_failures.insert(id);
            self.overlays.open_confirm(Confirm::elevated_delete(id));
            self.repaint = true;
        }
    }

    /// Open the conflict overlay for an op whose plan just found one under
    /// `ConflictPolicy::Ask`.
    fn open_conflicts(&mut self, op: OpId) {
        let state = self.core.state();
        let Some(found) = state.queue.iter().find(|o| o.id == op) else {
            return;
        };
        let conflicts = found
            .plan
            .as_ref()
            .map(|p| p.conflicts.clone())
            .unwrap_or_default();
        drop(state);
        if conflicts.is_empty() {
            return;
        }
        self.overlays
            .open_conflict(conflict::Prompt::new(op, conflicts));
        self.repaint = true;
    }

    // -- reading the truth ---------------------------------------------

    /// Copy what the panels draw out of `State`, if its version has moved.
    ///
    /// One read lock: everything below is read while `state` is held, and
    /// the guard is dropped (`drop(state)`) before anything else runs --
    /// see the module doc.
    fn refresh(&mut self) {
        let state = self.core.state();
        let search_progress = state.search.as_ref().map_or(0, |search| {
            search
                .progress
                .visited
                .load(std::sync::atomic::Ordering::Relaxed)
        });
        if state.version == self.seen_version && search_progress == self.seen_search_progress {
            // Copy bytes live in atomics, so the state version does not move
            // for each chunk. Refresh the running row and footer even when
            // the rest of ViewData can be reused.
            if let Some(op) = state.queue.running().or_else(|| {
                state
                    .queue
                    .iter()
                    .find(|op| op.import_sources.is_some() && op.status == OpStatus::Planning)
            }) {
                if let Some(index) = self.view.op_ids.iter().position(|id| *id == op.id) {
                    self.view.ops[index] = workspace::operation_row(op, &state);
                }
                self.view.running_bar = Some(op_progress_line(op));
            }
            return;
        }
        self.seen_version = state.version;
        self.seen_search_progress = search_progress;

        let crumbs_all = state.crumbs();
        let active = crumbs_all.last().expect("a stack is never empty");
        let parents = &crumbs_all[..crumbs_all.len().saturating_sub(1)];

        let crumbs: Vec<panels::stack::Crumb> = parents
            .iter()
            .map(|f| panels::stack::Crumb {
                name: level_name(&f.dir, &state.home),
                count: Some(f.rows.len()),
            })
            .collect();

        let now = self.now_override.unwrap_or_else(std::time::SystemTime::now);
        self.commander = state.commander && state.search.is_none();
        self.active_pane = state.commander_pane;
        let mut old_panes = std::mem::take(&mut self.panes).into_iter();
        self.panes = state
            .tabs
            .active()
            .stacks
            .iter()
            .enumerate()
            .skip(1)
            .map(|(index, stack)| {
                let frame = stack.active();
                let listing = state.listing_of(&frame.dir);
                let previous = old_panes.next().map(|pane| pane.rows).unwrap_or_default();
                let rows = previous.refresh(
                    &state,
                    frame,
                    state.selection_for_stack(index),
                    self.row_radius,
                    &self.tz,
                    now,
                );
                PaneView {
                    dir: frame.dir.clone(),
                    key: (index, frame.id),
                    rows,
                    cursor: frame.cursor,
                    filter: frame.filter.clone(),
                    loading: frame.loading,
                    error: listing.and_then(|l| l.error.clone()),
                    truncated: listing.is_some_and(|l| l.truncated),
                    space: listing.and_then(|l| l.space),
                    sort: state.pane_sorts[index - 1],
                }
            })
            .collect();
        let unmounting = state.places.unmounting.clone();
        if self.unmount_started.as_ref().map(|(path, _)| path) != unmounting.as_ref() {
            self.unmount_started = unmounting
                .as_ref()
                .map(|path| (path.clone(), Instant::now()));
        }
        let unmounting_name = unmounting.as_ref().map(|path| {
            state
                .places
                .locations
                .iter()
                .find(|location| &location.path == path)
                .map(|location| location.name.clone())
                .unwrap_or_else(|| display_name(path))
        });
        if let Some(places) = &mut self.places {
            places.set_items(place_items(&state));
            places.set_status(state.places.loading, state.places.error.clone(), unmounting);
        }
        let listing = state.listing_of(&active.dir);
        let dir_stats = if state.search.is_some() {
            None
        } else if self.view.show_hidden == state.show_hidden && self.view.rows.same_listing(listing)
        {
            self.view.dir_stats
        } else {
            state.dir_stats()
        };
        let rows = if let Some(search) = &state.search {
            let results = search
                .results
                .iter()
                .map(|entry| {
                    let mut row = build_row(entry, &state.selection, &self.tz, now);
                    if let Some(excerpt) = search.excerpts.get(&entry.path) {
                        let basename = entry
                            .path
                            .file_name()
                            .map(|name| name.to_string_lossy())
                            .unwrap_or_default();
                        let line = excerpt.strip_prefix("line ").unwrap_or(excerpt);
                        row.name = format!("{basename}:{line} · {}", entry.display);
                    }
                    row
                })
                .collect();
            rows::Snapshot::search(results)
        } else {
            std::mem::take(&mut self.view.rows).refresh(
                &state,
                active,
                &state.selection,
                self.row_radius,
                &self.tz,
                now,
            )
        };

        let error = if let Some(search) = &state.search {
            search.errors.first().cloned()
        } else {
            listing.and_then(|l| l.error.clone())
        };
        let truncated = if let Some(search) = &state.search {
            search.status == crate::fold::search::Status::Limited
        } else {
            listing.is_some_and(|l| l.truncated)
        };

        let name = level_name(&active.dir, &state.home);
        let rule = if let Some(search) = &state.search {
            let status = match search.status {
                crate::fold::search::Status::Running
                    if search
                        .progress
                        .cancel
                        .load(std::sync::atomic::Ordering::Relaxed) =>
                {
                    "cancelling"
                }
                crate::fold::search::Status::Running => "searching",
                crate::fold::search::Status::Complete => "complete",
                crate::fold::search::Status::Cancelled => "cancelled",
                crate::fold::search::Status::Limited => "limit reached",
                crate::fold::search::Status::Partial => "partial",
            };
            if search.mode == crate::fold::search::Mode::Contents {
                format!(
                    "content: {} · {status} · {} matches · {} binary · {} large · {} scanned{}",
                    search.query,
                    search.results.len(),
                    search.skipped_binary,
                    search.skipped_large,
                    search_progress,
                    if search.errors.is_empty() {
                        ""
                    } else {
                        " · unreadable"
                    }
                )
            } else {
                format!(
                    "search: {} · {} matches · {} scanned · {status}{}",
                    search.query,
                    search.results.len(),
                    search_progress,
                    if search.errors.is_empty() {
                        ""
                    } else {
                        " · unreadable paths"
                    }
                )
            }
        } else {
            match dir_stats {
                Some((files, dirs, bytes)) => format!(
                    "{name} \u{2500}\u{2500} {files} files \u{b7} {dirs} dirs \u{b7} {}",
                    crate::fold::format::size(bytes)
                ),
                None => name.clone(),
            }
        };

        // A preview is for the entry under the cursor. With no cursor -- an
        // empty directory, one still loading -- whatever was built last is
        // for something else, and showing it would say the wrong thing.
        let (preview_name, preview) = match (&state.preview, state.cursor_entry()) {
            (Some((path, p)), _) if p.extension().is_some_and(|info| info.interactive) => {
                (Some(display_name(path)), Some(Arc::clone(p)))
            }
            (Some((path, p)), Some(entry)) if path == &entry.path => {
                (Some(display_name(path)), Some(Arc::clone(p)))
            }
            _ => (None, None),
        };

        if state.preview.is_none() && self.view.preview.is_some() {
            self.last_preview_for = None;
        }
        let preview = if let Some(Preview::Animation(sequence)) = preview.as_deref() {
            if self
                .preview_animation
                .as_ref()
                .is_none_or(|(old, _, _)| !Arc::ptr_eq(old, sequence))
            {
                self.preview_animation = Some((Arc::clone(sequence), Instant::now(), 0));
            }
            let (_, started, _) = self.preview_animation.as_ref().unwrap();
            let index = if self.native_animation_playback() {
                0
            } else {
                sequence.index(started.elapsed())
            };
            let data = sequence
                .frame(index)
                .expect("internally encoded animation frame");
            let (width, height) = data.dimensions();
            Some(Arc::new(Preview::Image {
                data,
                width,
                height,
                format: "gif",
            }))
        } else {
            self.preview_animation = None;
            preview
        };

        // The picture on screen is about to be a different picture, or none.
        // Noted here, while both `Arc`s are alive and can be compared, and
        // acted on below once the read guard is gone. See `forget_picture`.
        if let (Some(Preview::Document(old)), Some(Preview::Document(new))) = (
            self.view
                .preview
                .as_deref()
                .filter(|_| self.pending_preview_page.is_none()),
            preview.as_deref(),
        ) {
            use crate::fold::preview::model::Content;
            if let (Content::Pages(a), Content::Pages(b)) = (&old.content, &new.content) {
                if let (Some(a0), Some(b0)) = (a.first(), b.first()) {
                    let width = self
                        .layout
                        .last
                        .as_ref()
                        .map(|r| panels::preview::content_rect(r.rect_of(ModuleId::Preview)).width)
                        .unwrap_or(80);
                    let rows = |p: &crate::fold::preview::model::Page| {
                        panels::preview::page_rows(p, width)
                    };
                    if b0.number > a0.number {
                        self.preview_scroll = self.preview_scroll.saturating_sub(
                            a.iter().filter(|p| p.number < b0.number).map(rows).sum(),
                        );
                    } else if b0.number < a0.number {
                        self.preview_scroll = self.preview_scroll.saturating_add(
                            b.iter()
                                .filter(|p| p.number < a0.number)
                                .map(rows)
                                .sum::<usize>(),
                        );
                    }
                }
            }
        }
        let old_picture = picture_address(self.view.preview.as_deref());
        let new_picture = picture_address(preview.as_deref());
        let picture_changed = old_picture != new_picture;

        let ops: Vec<panels::operations::OpRow> = state
            .queue
            .iter()
            .map(|op| workspace::operation_row(op, &state))
            .collect();
        let op_ids: Vec<OpId> = state.queue.iter().map(|op| op.id).collect();
        let running_bar = state
            .queue
            .running()
            .or_else(|| {
                state
                    .queue
                    .iter()
                    .find(|op| op.import_sources.is_some() && op.status == OpStatus::Planning)
            })
            .map(op_progress_line);

        self.view = ViewData {
            crumbs: if state.search.is_some() {
                Vec::new()
            } else {
                crumbs
            },
            rule,
            rows,
            cursor: state
                .search
                .as_ref()
                .map_or(active.cursor, |search| search.cursor),
            cursor_path: state.cursor_entry().map(|e| e.path.clone()),
            search_active: state.search.is_some(),
            search_running: state
                .search
                .as_ref()
                .is_some_and(|search| search.status == crate::fold::search::Status::Running),
            loading: state.search.as_ref().map_or(active.loading, |search| {
                search.status == crate::fold::search::Status::Running
            }),
            error,
            truncated,
            filter: if state.search.is_some() {
                String::new()
            } else {
                active.filter.clone()
            },
            marked: state.selection.summary(),
            dir_stats,
            space: listing.and_then(|l| l.space),
            active_dir: state
                .search
                .as_ref()
                .map_or_else(|| active.dir.clone(), |search| search.root.clone()),
            home: state.home.clone(),
            location: {
                let mut location = home_relative(
                    state
                        .search
                        .as_ref()
                        .map_or(active.dir.as_path(), |search| search.root.as_path()),
                    &state.home,
                );
                if let Some(listing) = listing.filter(|l| l.archive_changes > 0) {
                    location.push_str(&format!(
                        " · {} pending · Ctrl+S save",
                        listing.archive_changes
                    ));
                }
                location
            },
            preview_name,
            preview,
            ops,
            ops_active: state.queue.iter().any(|op| {
                matches!(
                    op.status,
                    OpStatus::Planning | OpStatus::Running | OpStatus::Failed
                )
            }),
            unmounting: unmounting_name,
            op_ids,
            running_bar,
            has_forward: state.tabs.active().active_stack().has_forward(),
            trash_available: state.trash_available,
            show_hidden: state.show_hidden,
            sort: state.active_sort(),
            frame_id: state
                .search
                .as_ref()
                .map_or((state.tabs.active().active_stack, active.id), |search| {
                    (3, FrameId(search.generation))
                }),
        };
        drop(state);
        self.extension_updated();
        if picture_changed {
            self.forget_picture();
            // Kitty's raster rows include cells hidden from ratatui's diff.
            // Once the picture disappears, erase those physical placeholders
            // inside the next synchronized frame before drawing text. Ordinary
            // animation frames keep their incremental presentation.
            if old_picture.is_some() && new_picture.is_none() {
                self.repaint = true;
            }
        }
        self.clamp_scrolls();
    }

    // Layout can change without a new core version. Refill only the row
    // windows, keeping in-flight previews, operations and overlays intact.
    fn resize_row_windows(&mut self, height: usize) {
        if self.row_radius == height {
            return;
        }
        self.row_radius = height;
        let state = self.core.state();
        if state.version != self.seen_version {
            drop(state);
            self.refresh();
            return;
        }
        let now = self.now_override.unwrap_or_else(std::time::SystemTime::now);
        if !self.view.search_active {
            self.view.rows = std::mem::take(&mut self.view.rows).refresh(
                &state,
                state.active_frame(),
                &state.selection,
                height,
                &self.tz,
                now,
            );
        }
        for (index, pane) in self.panes.iter_mut().enumerate() {
            pane.rows = std::mem::take(&mut pane.rows).refresh(
                &state,
                state.tabs.active().stacks[index + 1].active(),
                state.selection_for_stack(index + 1),
                height,
                &self.tz,
                now,
            );
        }
        drop(state);
        self.clamp_scrolls();
    }

    /// Keep every scroll position inside what the last known layout can
    /// actually show. Called after `refresh` and after anything else that
    /// might have moved a cursor or a scroll without a fresh `ViewData`.
    fn clamp_scrolls(&mut self) {
        let ops_len = self.view.ops.len();
        self.ops_cursor = if ops_len == 0 {
            0
        } else {
            self.ops_cursor.min(ops_len - 1)
        };

        let Some(regions) = self.layout.last.clone() else {
            return;
        };

        let stack_rect = regions.rect_of(ModuleId::Stack);
        if !self.commander {
            let list_rows = panels::stack::visible_rows(
                stack_rect,
                self.view.crumbs.len(),
                self.layout.fold_rows,
            );
            let entry = self.scroll.entry(self.view.frame_id).or_insert(0);
            *entry = starcore::list::clamp_scroll(self.view.cursor, *entry, list_rows);
        }
        if self.commander {
            for (i, pane) in self.panes.iter().enumerate() {
                if regions.pane(i).is_empty() { continue; }
                let rows = panels::stack::visible_rows(regions.pane(i), 0, 0);
                let scroll = self.scroll.entry(pane.key).or_insert(0);
                *scroll = self.layout.commander_scroll(
                    i, pane.rows.listing_revision, pane.cursor, *scroll, rows,
                );
            }
        }

        #[cfg(feature = "terminal-graphics")]
        let movie_details = self.movie_details_preview();
        #[cfg(not(feature = "terminal-graphics"))]
        let movie_details: Option<Preview> = None;
        if let Some(preview) = movie_details
            .as_ref()
            .or(self.view.preview.as_deref())
            .filter(|_| self.pending_preview_page.is_none())
        {
            let preview_rect = regions.rect_of(ModuleId::Preview);
            let mut body = panels::preview::content_rect(preview_rect);
            if matches!(preview, Preview::Document(d) if d.kind == "Movie details" && d.image.is_some())
            {
                body = panels::preview::movie_card_rects(body).1;
            }
            let total = panels::preview::lines(preview, body.width).len();
            let max = total.saturating_sub(usize::from(body.height));
            self.preview_scroll = self.preview_scroll.min(max);
        }

        let ops_visible = self.operations_visible(&regions);
        self.ops_scroll =
            starcore::list::clamp_scroll(self.ops_cursor, self.ops_scroll, ops_visible);
    }

    fn operations_visible(&self, regions: &Regions) -> usize {
        let rows = usize::from(header::body(regions.rect_of(ModuleId::Operations)).height);
        #[cfg(feature = "terminal-graphics")]
        let rows = self
            .rack_queue_rect(regions)
            .map_or(rows, |r| usize::from(r.height / 2));
        rows.saturating_sub(usize::from(self.view.unmounting.is_some()))
            .saturating_sub(usize::from(
                self.dnd.receiving_uri
                    && self.dnd.choice.is_some()
                    && self.dnd.result_kind.is_some(),
            ))
            .max(1)
    }

    // -- keys -------------------------------------------------------------

    pub fn key(&mut self, event: KeyEvent) {
        if self.picker.is_some() {
            self.picker_key(event);
            return;
        }
        let k = event;
        self.layout.preview_resize = None;
        self.refresh();
        if !self.overlays.is_open()
            && self.editor.is_none()
            && k.code == KeyCode::Char('s')
            && k.modifiers
                .contains(starcore::crossterm::event::KeyModifiers::CONTROL)
            && crate::fold::location::is_archive(&self.view.active_dir)
        {
            let dir = self.view.active_dir.clone();
            let writable = self
                .core
                .state()
                .active_listing()
                .map(|l| l.archive_writable);
            self.context_action(
                crate::ui::overlays::context::Target {
                    clicked: dir.clone(),
                    directory: true,
                    sources: vec![],
                    destination: dir.clone(),
                    create_dir: dir,
                    editable: false,
                    archive_writable: writable,
                },
                crate::ui::overlays::context::Action::ArchiveSave,
            );
            return;
        }
        if !self.overlays.is_open() {
            if let Some(action) = keymap::resolve_configured(k, &self.cfg.ui.shortcuts) {
                if matches!(
                    action,
                    Action::NextTheme | Action::PrevTheme | Action::TogglePresentation
                ) || (action == Action::Quit
                    && k.modifiers
                        .contains(starcore::crossterm::event::KeyModifiers::CONTROL))
                {
                    self.act(action);
                    return;
                }
            }
        }
        if let Some(places) = self.places.as_mut().filter(|_| !self.overlays.is_open()) {
            let action = places.handle(k);
            self.place_action(action);
            return;
        }
        if self.extension_editor_key(k) {
            return;
        }
        if self.tab_picker.is_some() {
            let answer = self.tab_picker.as_mut().unwrap().key(k);
            self.tab_answer(answer);
            return;
        }
        if !self.overlays.is_open()
            && k.modifiers
                .contains(starcore::crossterm::event::KeyModifiers::CONTROL)
        {
            if k.code == KeyCode::PageUp {
                self.cycle_tab(-1);
                return;
            }
            if k.code == KeyCode::PageDown {
                self.cycle_tab(1);
                return;
            }
        }
        if self.overlays.is_open() {
            let answer = self.overlays.handle(k);
            self.after_overlay_answer(answer);
            return;
        }
        if self.editor.is_some() && self.layout.focus() == ModuleId::Preview {
            if k.code == KeyCode::F(6) {
                self.layout.focus_set(ModuleId::Stack);
                return;
            }
            self.editor_key(k);
            return;
        }

        if self.dnd.choice.is_some() && k.code == KeyCode::Esc && !self.overlays.is_open() {
            self.dnd_cancel_choice();
            return;
        }
        if self.view.search_active && k.code == KeyCode::Esc {
            self.core.send(if self.view.search_running {
                Command::CancelSearch
            } else {
                Command::CloseSearch
            });
            return;
        }

        if k.code == KeyCode::Menu
            || (k.code == KeyCode::F(10)
                && k.modifiers
                    .contains(starcore::crossterm::event::KeyModifiers::SHIFT))
        {
            self.open_file_menu(2, 2);
            return;
        }
        if let Some(input) = self.filter.as_mut() {
            if keymap::filter_eats(k) {
                let before = input.text().to_string();
                input.handle(k);
                if input.text() != before {
                    let text = input.text().to_string();
                    self.core.send(Command::SetFilter(text));
                }
                return;
            }
            match k.code {
                KeyCode::Enter => {
                    self.filter = None;
                    return;
                }
                KeyCode::Esc => {
                    self.filter = None;
                    self.core.send(Command::ClearFilter);
                    return;
                }
                _ => {}
            }
        }

        if self.layout.preview_expanded && k.code == KeyCode::Esc {
            self.layout.preview_expanded = false;
            self.repaint = true;
            return;
        }
        if self.g_pending {
            self.g_pending = false;
            if let Some(action) = keymap::g_prefix(k) {
                self.act(action);
            }
            return;
        }
        if self.d_pending {
            self.d_pending = false;
            self.note = None;
            if let Some(action) = keymap::d_prefix(k) {
                self.act(action);
            }
            return;
        }
        if k.modifiers.is_empty() || k.modifiers == starcore::crossterm::event::KeyModifiers::SHIFT
        {
            let extension_key = match k.code {
                KeyCode::Char(' ') => Some("space".into()),
                KeyCode::Char(c) => Some(c.to_string()),
                KeyCode::Left => Some("left".into()),
                KeyCode::Right => Some("right".into()),
                KeyCode::Up => Some("up".into()),
                KeyCode::Down => Some("down".into()),
                KeyCode::PageUp => Some("pageup".into()),
                KeyCode::PageDown => Some("pagedown".into()),
                KeyCode::Home => Some("home".into()),
                KeyCode::End => Some("end".into()),
                _ => None,
            };
            if extension_key
                .as_deref()
                .is_some_and(|key| self.extension_key(key))
            {
                return;
            }
        }
        #[cfg(feature = "terminal-graphics")]
        if self.graphical.as_ref().is_some_and(|g| !g.cell_mode)
            && self.layout.focus() == ModuleId::Preview
            && matches!(self.view.preview.as_deref(), Some(Preview::Image { .. }))
            && (k.modifiers.is_empty()
                || k.modifiers == starcore::crossterm::event::KeyModifiers::SHIFT)
        {
            let direction = match k.code {
                KeyCode::Char('+') | KeyCode::Char('=') => Some(1),
                KeyCode::Char('-') => Some(-1),
                KeyCode::Char('0') => Some(0),
                _ => None,
            };
            if let Some(direction) = direction {
                self.zoom_preview_image(direction);
                return;
            }
        }
        if self.audio_here() && self.layout.focus() == ModuleId::Preview && self.audio_key(k) {
            return;
        }
        if k.modifiers.is_empty() && k.code == KeyCode::Char('g') {
            self.g_pending = true;
            return;
        }
        if k.modifiers.is_empty() && k.code == KeyCode::Char('d') {
            self.d_pending = true;
            self.note = Some((
                "d: press d again to delete".into(),
                NoteLevel::Info,
                Instant::now(),
            ));
            return;
        }

        let module = self.layout.focus().module();
        if let Some(action) = keymap::module(module, k)
            .or_else(|| keymap::resolve_configured(k, &self.cfg.ui.shortcuts))
        {
            if action == Action::TogglePreview
                && k.code == KeyCode::Char('i')
                && self.can_expand_preview()
            {
                self.word_click(panels::Word::ExpandPreview(self.layout.preview_expanded));
                return;
            }
            self.act(action);
        }
    }

    fn after_overlay_answer(&mut self, answer: Answer) {
        match answer {
            Answer::Recover(record, target) => {
                self.core.send(Command::QueueRecovery { record, target })
            }
            Answer::RefreshRecovery(mode) => self.core.send(Command::LoadRecovery(mode)),
            Answer::Drop(kind) => self.dnd_choose(kind),
            Answer::Context(target, action) => self.context_action(target, action),
            Answer::Operation(r) => {
                if r.kind == OpKind::ArchiveTest && r.archive_options.password.is_some() {
                    self.core.send(Command::UnlockArchive {
                        location: r.destination,
                        options: r.archive_options,
                    });
                    return;
                }
                if let OpKind::Compress(format) = r.kind {
                    self.core.send(Command::QueueArchive {
                        format,
                        sources: r.sources,
                        destination: r.destination,
                        options: r.archive_options,
                    });
                    return;
                }
                if r.kind == OpKind::Extract && r.sources.len() > 1 {
                    for source in r.sources {
                        let folder = crate::fold::archive::destination(&source);
                        self.core.send(Command::QueueOperation {
                            kind: r.kind,
                            sources: vec![source],
                            dest: Some(r.destination.join(folder.file_name().unwrap_or_default())),
                        });
                    }
                } else {
                    self.core.send(Command::QueueOperation {
                        kind: r.kind,
                        sources: r.sources,
                        dest: Some(r.destination),
                    });
                }
            }
            Answer::Consumed => return,
            Answer::Closed => {
                self.archive_transition = None;
                self.archive_close_tab = None;
                self.extension_editor_transition = None;
                self.extension_transition_wait = false;
                self.extension_resolving_changes = false;
                self.dnd_cancel_choice();
            }
            Answer::EditorChanges(save) => {
                if let Some(action) = self.archive_transition.take() {
                    let key = {
                        let state = self.core.state();
                        state
                            .listings
                            .values()
                            .find(|l| l.archive_changes > 0)
                            .map(|l| l.dir.clone())
                    };
                    if let Some(key) = key {
                        self.core.send(Command::QueueOperation {
                            kind: if save {
                                OpKind::ArchiveSave
                            } else {
                                OpKind::ArchiveDiscard
                            },
                            sources: vec![key],
                            dest: None,
                        });
                        let id = self.core.state().queue.iter().last().map(|op| op.id);
                        if let Some(id) = id {
                            self.archive_resolution = Some((id, action));
                        }
                    } else {
                        self.act(action);
                    }
                } else {
                    self.editor_resolve_changes(save);
                }
            }
            Answer::Confirmed(pending) => self.on_confirmed(pending),
            Answer::RetryFailedDelete(paths) => {
                self.overlays
                    .open_confirm(Confirm::delete_permanently(paths));
            }
            Answer::RetryFailedDeleteWithSudo(op) => {
                self.overlays.open_confirm(Confirm::elevated_delete(op));
            }
            Answer::TrashDelete {
                sources,
                drive,
                suppress_for_session,
            } => {
                if suppress_for_session {
                    self.suppressed_trash_warnings.insert(drive);
                }
                self.core
                    .send(Command::QueuePermanentDeleteSources(sources));
            }
            Answer::Renamed { from, to } => {
                self.core.send(Command::QueueRename { from, to });
            }
            Answer::Search(query, mode) => {
                self.filter = None;
                self.core.send(match mode {
                    crate::fold::search::Mode::Names => Command::StartSearch(query),
                    crate::fold::search::Mode::Contents => Command::StartContentSearch(query),
                });
                self.layout.focus_set(ModuleId::Stack);
            }
            Answer::Sort(order) => self.core.send(Command::SetSort(order)),
            Answer::Created { dir, kind, name } => {
                self.filter = None;
                self.core.send(Command::Create { dir, kind, name });
            }
            Answer::Policy { op, policy } => {
                self.core.send(Command::SetPolicy(op, policy));
            }
            Answer::ConflictNames { op, targets } => {
                self.core.send(Command::SetConflictNames(op, targets));
            }
            Answer::Quit => self.act(Action::Quit),
        }
        // Completed actions may change underlying graphics. Navigation and
        // text entry use ordinary frame diffs, without clearing the screen.
        self.repaint = true;
    }

    fn on_confirmed(&mut self, pending: Pending) {
        match pending {
            Pending::DeletePermanently(paths) => {
                self.core.send(Command::QueuePermanentDeleteSources(paths))
            }
            Pending::ElevatedDelete(op) => self.pending_elevated_delete = Some(op),
            Pending::QueueDelete(sources) => self.core.send(Command::QueueDeleteSources(sources)),
            Pending::ClearQueue => self.core.send(Command::ClearQueue),
            Pending::CancelRunning(op) => self.core.send(Command::StopActive(op)),
            Pending::Quit => {
                if self
                    .core
                    .state()
                    .listings
                    .values()
                    .any(|l| l.archive_changes > 0)
                {
                    self.act(Action::Quit);
                } else {
                    self.quit = true;
                }
            }
            Pending::CloseTab(id) => {
                self.finish_tab_close(id);
            }
        }
    }

    /// One action -- the single place a key or a click becomes a change.
    fn act(&mut self, a: Action) {
        if a == Action::Quit {
            if let Some(id) = self.parked_archive_editor() {
                self.change_tab(Command::SwitchTab(id));
                self.note = Some((
                    "Save or discard and exit this tab’s archive editor first".into(),
                    NoteLevel::Warning,
                    Instant::now(),
                ));
                return;
            }
        }
        if matches!(a, Action::Quit | Action::CloseTab | Action::TogglePreview)
            && self
                .editor
                .as_ref()
                .is_some_and(|e| e.origin.is_some() && e.interacted)
        {
            self.layout.focus_set(ModuleId::Preview);
            self.note = Some((
                "Save or discard and exit the editor first".into(),
                NoteLevel::Warning,
                Instant::now(),
            ));
            return;
        }
        if matches!(a, Action::Quit | Action::CloseTab | Action::Pop) {
            let dirty = {
                let state = self.core.state();
                let leaving = if a == Action::Pop {
                    matches!(crate::fold::location::Location::from_key(&state.active_frame().dir),Ok(crate::fold::location::Location::Archive {directory,member:None,..}) if directory.as_os_str().is_empty())
                } else {
                    true
                };
                if leaving {
                    state
                        .listings
                        .values()
                        .find(|l| l.archive_changes > 0)
                        .and_then(|l| crate::fold::location::Location::from_key(&l.dir).ok())
                        .map(|l| l.display())
                } else {
                    None
                }
            };
            if let Some(name) = dirty {
                self.archive_transition = Some(a);
                self.overlays.open_unsaved(name);
                return;
            }
        }

        if matches!(
            a,
            Action::Quit
                | Action::TogglePreview
                | Action::NewTab
                | Action::CloseTab
                | Action::NextTab
                | Action::PreviousTab
        ) && self.editor_transition(preview_extensions::EditorTransition::Action(a))
        {
            return;
        }
        match a {
            Action::NewTab => self.tab_action(super::tabs::Action::New),
            Action::CloseTab => {
                let id = self
                    .archive_close_tab
                    .take()
                    .unwrap_or_else(|| self.core.state().tabs.active().id);
                self.tab_action(super::tabs::Action::Close(id));
            }
            Action::NextTab => self.cycle_tab(1),
            Action::PreviousTab => self.cycle_tab(-1),
            Action::TabPicker => self.open_tab_picker(None),
            Action::ToggleLayout => {
                self.layout.studio = !self.layout.studio;
                self.layout.preview_open = true;
                self.layout.preview_expanded = false;
                self.layout.preview_resize = None;
                self.repaint = true;
            }
            Action::ToggleView => {
                if self.view.search_active {
                    self.core.send(Command::CloseSearch);
                }
                self.filter = None;
                self.core.send(Command::ToggleView);
                self.layout.switch_view_focus(self.commander);
                self.last_preview_for = None;
                self.refresh();
            }
            Action::Places => self.open_places(false),
            Action::Bookmark => self.open_places(true),
            Action::CursorUp => self.move_focused(-1),
            Action::CursorDown => self.move_focused(1),
            Action::CursorUpBig => self.move_focused(-10),
            Action::CursorDownBig => self.move_focused(10),
            Action::PageUp => {
                let n = self.page_size();
                self.move_focused(-n);
            }
            Action::PageDown => {
                let n = self.page_size();
                self.move_focused(n);
            }
            Action::Home => self.move_to_edge(true),
            Action::End => self.move_to_edge(false),
            // In practice `enter` on a focused Operations module always
            // resolves to `Action::RunOp` instead (see `keymap::SHADOWS`):
            // the module table is tried before the global one, so this arm
            // is unreachable there. Kept literal and unguarded regardless --
            // a future change to the table should not silently start
            // skipping the confirm `RunOp`/`RunQueue` already asks for.
            Action::Activate => match self.layout.focus() {
                ModuleId::Stack => self.activate_entry(),
                ModuleId::Operations => self.core.send(Command::Run),
                ModuleId::Preview => self.browse_archive_preview(),
            },
            Action::Back => {
                if self.filter.is_some() {
                    self.filter = None;
                    self.core.send(Command::ClearFilter);
                }
            }

            Action::FocusNext | Action::FocusPrev if self.commander => {
                let forward = a == Action::FocusNext;
                match (self.layout.focus(), self.active_pane, forward) {
                    (ModuleId::Stack, 0, true)
                    | (ModuleId::Stack, 1, false)
                    | (ModuleId::Operations, _, false) => self.layout.focus_set(ModuleId::Preview),
                    (ModuleId::Preview, _, true) | (ModuleId::Stack, 0, false) => {
                        self.focus_pane(1)
                    }
                    (ModuleId::Preview, _, false)
                    | (ModuleId::Stack, _, true)
                    | (ModuleId::Stack, _, false)
                    | (ModuleId::Operations, _, true) => self.focus_pane(0),
                }
            }
            Action::FocusNext => self.layout.focus_next(),
            Action::FocusPrev => self.layout.focus_prev(),
            Action::FocusStack => self.layout.focus_set(ModuleId::Stack),
            Action::FocusPreview => self.layout.focus_set(ModuleId::Preview),
            Action::FocusOperations => self.layout.focus_set(ModuleId::Operations),

            Action::Enter => self.activate_entry(),
            Action::Pop => self.core.send(if self.view.search_active {
                Command::CloseSearch
            } else {
                Command::Back
            }),
            Action::UndoRecovery => {
                self.overlays
                    .open_recovery(crate::fold::recovery::Mode::Undo);
                self.core
                    .send(Command::LoadRecovery(crate::fold::recovery::Mode::Undo));
            }
            Action::FileActions => self.open_actions_modal(),
            Action::Search => {
                let current = self.core.state();
                let query = current
                    .search
                    .as_ref()
                    .map(|search| search.query.as_str())
                    .unwrap_or("");
                let mode = current
                    .search
                    .as_ref()
                    .map(|search| search.mode)
                    .unwrap_or(crate::fold::search::Mode::Names);
                self.overlays.open_search(query, mode);
                self.repaint = true;
            }
            Action::JumpUp => {
                if self.view.search_active {
                    self.core.send(Command::CloseSearch);
                    self.refresh();
                }
                let target = self.view.crumbs.len().saturating_sub(1);
                self.core.send(Command::JumpTo(target));
            }
            Action::JumpDown => {
                if self.view.search_active {
                    self.core.send(Command::CloseSearch);
                }
                self.core.send(Command::Forward);
            }
            Action::GoHome => self.core.send(Command::Push(self.view.home.clone())),
            Action::GoRoot => self.core.send(Command::Push(PathBuf::from("/"))),
            Action::OpenExternal => {
                let path = if self.layout.focus() == ModuleId::Preview {
                    self.audio_path.clone().or_else(|| {
                        self.core
                            .state()
                            .preview
                            .as_ref()
                            .map(|(path, _)| path.clone())
                    })
                } else {
                    self.view.cursor_path.clone()
                };
                if let Some(path) = path {
                    self.core.send(Command::OpenExternal(path));
                }
            }
            Action::Rename => {
                if let Some(path) = self.view.cursor_path.clone() {
                    self.overlays.open_rename(path);
                    self.repaint = true;
                }
            }
            Action::Reload => self.core.send(Command::Reload),

            Action::Mark => self.core.send(Command::ToggleMark),
            Action::MarkAll => self.core.send(Command::MarkAll),
            Action::InvertMarks => self.core.send(Command::InvertMarks),
            Action::ClearMarks => self.core.send(Command::ClearMarks),

            Action::Yank => {
                self.core.send(Command::Yank);
                let yanked = self.core.state().yanked.clone();
                // A bonus beside the yank, which reports itself: only say so
                // when the desktop clipboard could have taken the files.
                if let Err(error) = self.copy_files_to_clipboard(&yanked) {
                    tracing::debug!(%error, "yanked files not put on the desktop clipboard");
                }
            }
            Action::Paste => self.core.send(Command::PasteHere),
            Action::QueueMove => self.core.send(Command::QueueMoveHere),
            Action::QueueDelete => {
                let state = self.core.state();
                let mut sources: Vec<PathBuf> = state
                    .selection
                    .paths()
                    .map(std::path::Path::to_path_buf)
                    .collect();
                if sources.is_empty() {
                    if let Some(entry) = state.cursor_entry() {
                        sources.push(entry.path.clone());
                    }
                }
                drop(state);
                if !sources.is_empty() {
                    self.request_delete(sources, true);
                }
            }
            Action::RunQueue => self.core.send(Command::Run),
            Action::RunOp => {
                if let Some(id) = self.op_id_at_cursor() {
                    let failure = {
                        let state = self.core.state();
                        let result = state
                            .queue
                            .iter()
                            .find(|op| op.id == id && op.status == OpStatus::Failed)
                            .map(super::overlays::failure::Failure::from_op);
                        result
                    };
                    if let Some(failure) = failure {
                        self.overlays.open_failure(failure);
                        self.repaint = true;
                    } else {
                        self.core.send(Command::Run);
                    }
                } else {
                    self.core.send(Command::Run);
                }
            }
            Action::RetryElevated => {
                if let Some(id) = self.op_id_at_cursor() {
                    let eligible = {
                        let state = self.core.state();
                        let found = state
                            .queue
                            .iter()
                            .find(|op| op.id == id && op.status == OpStatus::Failed)
                            .is_some_and(|op| {
                                super::overlays::failure::Failure::from_op(op)
                                    .sudo_retry
                                    .is_some()
                            });
                        found
                    };
                    if eligible {
                        self.prompted_elevated_failures.insert(id);
                        self.overlays.open_confirm(Confirm::elevated_delete(id));
                        self.repaint = true;
                    }
                }
            }
            Action::CancelRun => {
                if let Some(id) = self.running_op_id() {
                    self.core.send(Command::StopActive(id));
                }
            }
            Action::DropOp => {
                if let Some(id) = self.op_id_at_cursor() {
                    self.core.send(Command::RemoveOp(id));
                }
            }
            Action::ClearQueue => {
                self.core.send(Command::ClearQueue);
            }
            Action::CopyOperations => {
                let report = {
                    let state = self.core.state();
                    operations_report(&state.queue, &self.view.home)
                };
                if let Some(report) = report {
                    self.note = Some(match self.copy_ui_text(&report) {
                        Ok(message) => (
                            format!("operations {message}"),
                            NoteLevel::Info,
                            Instant::now(),
                        ),
                        Err(error) => (
                            format!("could not copy operations: {error}"),
                            NoteLevel::Warning,
                            Instant::now(),
                        ),
                    });
                } else {
                    self.note = Some((
                        "no operations to copy".into(),
                        NoteLevel::Info,
                        Instant::now(),
                    ));
                }
                self.repaint = true;
            }

            Action::TogglePreview => {
                self.preview_focus_navigation = None;
                if self.layout.is_open(ModuleId::Preview) {
                    self.core.send(Command::ClosePreview);
                    self.last_preview_for = None;
                    self.stop_audio();
                }
                self.layout.toggle_preview();
            }
            Action::ToggleHidden => self.core.send(Command::SetHidden(!self.view.show_hidden)),
            Action::NextSortKey => self.overlays.open_sort(self.view.sort),
            Action::ReverseSort => {
                let mut sort = self.view.sort;
                sort.reverse = !sort.reverse;
                self.core.send(Command::SetSort(sort));
            }
            Action::SortBy(key) => {
                let mut sort = self.core.state().active_sort();
                if sort.key == key {
                    sort.reverse = !sort.reverse;
                } else {
                    sort.key = key;
                    sort.reverse = false;
                }
                self.core.send(Command::SetSort(sort));
            }
            Action::Filter => {
                if self.view.search_active {
                    self.core.send(Command::CloseSearch);
                    self.refresh();
                }
                self.filter = Some(TextInput::single().with_text(self.view.filter.clone()));
            }

            Action::NextPictureScale => self.cycle_picture_scale(),

            Action::TogglePresentation => {
                #[cfg(feature = "terminal-graphics")]
                if let Some(state) = self.graphical.as_mut() {
                    if state.presentation_switch {
                        state.effects.push(
                            starcore::terminal_graphics::protocol::ServerMessage::TogglePresentation,
                        );
                    } else {
                        self.note = Some((
                            "This frontend does not support live presentation switching".into(),
                            NoteLevel::Warning,
                            Instant::now(),
                        ));
                    }
                }
                #[cfg(not(feature = "terminal-graphics"))]
                {
                    self.note = Some((
                        "This build supports cell presentation only".into(),
                        NoteLevel::Warning,
                        Instant::now(),
                    ));
                }
                self.repaint = true;
            }
            Action::NextTheme => self.cycle_theme(true),
            Action::PrevTheme => self.cycle_theme(false),

            Action::Help => {
                self.overlays
                    .open_help_with_shortcuts(&self.cfg.ui.shortcuts);
                self.repaint = true;
            }
            Action::Quit => {
                let active_title = {
                    let state = self.core.state();
                    let title = state
                        .queue
                        .iter()
                        .find(|op| matches!(op.status, OpStatus::Planning | OpStatus::Running))
                        .map(|op| op_title(op, &state.home));
                    title
                };
                if let Some(title) = active_title {
                    self.overlays
                        .open_confirm(Confirm::quit_with_running(&title));
                    self.repaint = true;
                } else {
                    self.quit = true;
                }
            }
            Action::Redraw => self.repaint = true,
        }
        self.clamp_scrolls();
    }

    fn move_focused(&mut self, delta: i32) {
        match self.layout.focus() {
            ModuleId::Preview => {
                self.preview_scroll =
                    (self.preview_scroll as i64 + i64::from(delta)).max(0) as usize;
                self.request_pdf_pages(delta);
            }
            ModuleId::Operations => {
                let len = self.view.ops.len();
                if len == 0 {
                    return;
                }
                let next = (self.ops_cursor as i64 + i64::from(delta)).clamp(0, len as i64 - 1);
                self.ops_cursor = next as usize;
            }
            ModuleId::Stack => self.core.send(Command::CursorBy(delta)),
        }
    }

    fn move_to_edge(&mut self, top: bool) {
        match self.layout.focus() {
            ModuleId::Preview => self.preview_scroll = if top { 0 } else { usize::MAX },
            ModuleId::Operations => {
                self.ops_cursor = if top {
                    0
                } else {
                    self.view.ops.len().saturating_sub(1)
                };
            }
            ModuleId::Stack => {
                let row = if top { 0 } else { usize::MAX };
                self.core.send(Command::CursorTo(row));
            }
        }
    }

    /// How far a page moves: the focused module's own visible rows, when the
    /// layout is known, ten otherwise.
    fn page_size(&self) -> i32 {
        let Some(regions) = &self.layout.last else {
            return 10;
        };
        let rows = match self.layout.focus() {
            ModuleId::Stack if self.commander => panels::stack::visible_rows(
                regions.pane(self.active_pane),
                0,
                0,
            ),
            ModuleId::Stack => panels::stack::visible_rows(
                regions.rect_of(ModuleId::Stack),
                self.view.crumbs.len(),
                self.layout.fold_rows,
            ),
            ModuleId::Preview => {
                usize::from(header::body(regions.rect_of(ModuleId::Preview)).height)
            }
            ModuleId::Operations => self.operations_visible(regions),
        };
        i32::try_from(rows).unwrap_or(i32::MAX).max(1)
    }

    fn op_id_at_cursor(&self) -> Option<OpId> {
        self.view.op_ids.get(self.ops_cursor).copied()
    }

    fn running_op_id(&self) -> Option<OpId> {
        self.core
            .state()
            .queue
            .iter()
            .find(|op| matches!(op.status, OpStatus::Planning | OpStatus::Running))
            .map(|op| op.id)
    }

    /// Resume work after Stop; newly requested operations start on their own.
    fn try_run(&mut self) {
        self.core.send(Command::Run);
    }

    fn cycle_theme(&mut self, forward: bool) {
        let ids = theme::registry().selectable();
        if ids.is_empty() {
            return;
        }
        let current = ids
            .iter()
            .position(|id| *id == self.theme_name)
            .unwrap_or(0);
        let next = if forward {
            (current + 1) % ids.len()
        } else {
            (current + ids.len() - 1) % ids.len()
        };
        let name = ids[next].clone();
        let (theme, _reason) = theme::registry().resolve_named(&name);
        self.theme = theme;
        self.theme_name = name.clone();
        self.cfg.ui.theme = name.clone();
        if let Err(e) = starcore::config::edit::set(
            &self.cfg_path,
            "ui",
            "theme",
            &starcore::config::edit::Value::Str(name.clone()),
        ) {
            tracing::warn!("could not save the theme: {e}");
        }
        self.note = Some((format!("theme: {name}"), NoteLevel::Info, Instant::now()));
        self.repaint = true;
    }

    /// `z`: the next picture scale, remembered.
    ///
    /// Written back to `config.toml` the way `t` writes the theme -- this is
    /// a preference somebody sets once for the way they read screenshots,
    /// not a per-session mood, and losing it on every quit would mean
    /// setting it again every time.
    fn cycle_picture_scale(&mut self) {
        let next = self.cfg.preview.image_scale.next();
        self.cfg.preview.image_scale = next;
        if let Err(e) = starcore::config::edit::set(
            &self.cfg_path,
            "preview",
            "image_scale",
            &starcore::config::edit::Value::Str(next.name().to_string()),
        ) {
            tracing::warn!("could not save the picture scale: {e}");
        }
        self.note = Some((
            format!("picture scale: {next}"),
            NoteLevel::Info,
            Instant::now(),
        ));
        self.repaint = true;
    }

    /// The picture at `scaling`, built if this is not the one already held.
    ///
    /// One result is kept, because one picture is ever on screen. Scaling
    /// happens on this thread, so the three things that decide the pixels --
    /// which picture, which mode, how big -- are all compared before any
    /// work is done.
    fn scale_picture(
        &mut self,
        source: ImageId,
        data: &Arc<RgbaImage>,
        scaling: &panels::preview::Scaling,
    ) -> Arc<RgbaImage> {
        let matches = self.scaled.as_ref().is_some_and(|s| {
            s.source == source && s.mode == scaling.mode && s.pixels == scaling.pixels
        });
        if !matches {
            let (w, h) = scaling.pixels;
            let started = Instant::now();
            let image = starcore::image::imageops::resize(&**data, w, h, scaling.filter);
            tracing::debug!(
                "scaled a picture to {w}x{h} ({}) in {:?}",
                scaling.mode,
                started.elapsed()
            );
            self.scaled = Some(Scaled {
                source,
                mode: scaling.mode,
                pixels: scaling.pixels,
                image: Arc::new(image),
            });
        }
        // Just built, or already matched.
        Arc::clone(&self.scaled.as_ref().expect("a scaled picture").image)
    }

    /// Let go of every protocol built for the picture that was in the
    /// preview, and of the scaled copy made from it.
    ///
    /// Called when the preview stops being that picture, whatever the
    /// reason. See [`Self::picture_ids`] for why an address alone is not
    /// enough to make this safe to skip.
    fn forget_picture(&mut self) {
        for id in std::mem::take(&mut self.picture_ids) {
            self.graphics.forget(id);
        }
        self.scaled = None;
    }

    // -- the mouse ----------------------------------------------------------

    pub fn mouse(&mut self, m: MouseEvent) {
        if self.picker.is_some() {
            self.picker_mouse(m);
            return;
        }
        let Some(regions) = self.layout.last.clone() else {
            return;
        };
        // Some terminals reserve the physical right button. Treat Ctrl+left
        // as the same action before scrollbar, pane, and preview dispatch.
        let kind = if m.kind == MouseEventKind::Down(MouseButton::Left)
            && m.modifiers
                .contains(starcore::crossterm::event::KeyModifiers::CONTROL)
        {
            MouseEventKind::Down(MouseButton::Right)
        } else {
            m.kind
        };
        let modal = self.overlays.is_open() || self.places.is_some() || self.tab_picker.is_some();
        if modal {
            self.layout.preview_resize = None;
        } else if self.layout.preview_resize.is_some() {
            // A divider press owns the gesture, even outside Preview.
            if matches!(
                kind,
                MouseEventKind::Drag(MouseButton::Left) | MouseEventKind::Up(MouseButton::Left)
            ) {
                self.repaint |= self.layout.resize_preview(i32::from(m.row));
                if kind == MouseEventKind::Up(MouseButton::Left) {
                    self.layout.preview_resize = None;
                }
            }
            return;
        } else if self.layout.preview_open
            && kind == MouseEventKind::Down(MouseButton::Left)
            && !modal
            && self.bars.held().is_none()
            && !self.dnd.drag_active
            && self.dnd.hover_coords.is_none()
        {
            let preview = regions.rect_of(ModuleId::Preview);
            if m.row == preview.y && m.column >= preview.x && m.column < preview.right() {
                self.layout.begin_preview_resize(i32::from(m.row), 1);
                self.suppress_dnd_offer_until_press = true;
                return;
            }
        }
        let extension_pointer = match kind {
            MouseEventKind::ScrollDown => Some(("scroll_down", 0)),
            MouseEventKind::ScrollUp => Some(("scroll_up", 0)),
            MouseEventKind::Down(MouseButton::Left) => Some(("down", 0)),
            MouseEventKind::Up(MouseButton::Left) => Some(("up", 0)),
            MouseEventKind::Drag(MouseButton::Left) => Some(("drag", 0)),
            MouseEventKind::Down(MouseButton::Right) => Some(("down", 1)),
            MouseEventKind::Up(MouseButton::Right) => Some(("up", 1)),
            MouseEventKind::Drag(MouseButton::Right) => Some(("drag", 1)),
            _ => None,
        };
        if let Some((action, button)) = extension_pointer {
            let content = panels::preview::content_rect(regions.rect_of(ModuleId::Preview));
            if self.extension_pointer(action, button, m.column, m.row, content) {
                return;
            }
        }
        if let Some(picker) = &mut self.tab_picker {
            match kind {
                MouseEventKind::Down(MouseButton::Left) => {
                    let answer = picker.click(regions.area, m.column, m.row);
                    self.tab_answer(answer);
                }
                MouseEventKind::Down(MouseButton::Right) => {
                    let answer = picker.outside_click(regions.area, m.column, m.row);
                    self.tab_answer(answer);
                }
                MouseEventKind::Moved => picker.hover(regions.area, m.column, m.row),
                MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => picker.wheel(
                    regions.area,
                    m.column,
                    m.row,
                    kind == MouseEventKind::ScrollDown,
                ),
                _ => {}
            }
            return;
        }
        if !self.overlays.is_open()
            && self.places.is_none()
            && self.bars.held().is_none()
            && !self.dnd.drag_active
        {
            if let Some((_, hit)) = self
                .tab_hits
                .iter()
                .find(|(r, _)| r.contains((m.column, m.row).into()))
                .copied()
            {
                match kind {
                    MouseEventKind::Down(MouseButton::Left) => self.tab_hit(hit, false),
                    MouseEventKind::Down(MouseButton::Right) => {
                        self.tab_hit(hit, true);
                        if let Some(picker) = &mut self.tab_picker {
                            picker.set_anchor((m.column, m.row.saturating_add(1)));
                        }
                    }
                    _ => {}
                }
                return;
            }
        }
        // File-menu preferences must not disable the tab actions menu.
        if m.kind == MouseEventKind::Down(MouseButton::Right) && !self.cfg.ui.right_click {
            return;
        }
        if self.overlays.is_open() {
            match kind {
                MouseEventKind::Down(MouseButton::Right) => {
                    let answer = self.overlays.dismiss_outside(regions.area, m.column, m.row);
                    self.after_overlay_answer(answer);
                }
                MouseEventKind::Moved => self.overlays.hover(regions.area, m.column, m.row),
                MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
                    if !self.overlays.menu_wheel(
                        regions.area,
                        m.column,
                        m.row,
                        kind == MouseEventKind::ScrollDown,
                    ) {
                        self.overlays.scroll(kind == MouseEventKind::ScrollUp);
                    }
                }
                MouseEventKind::Down(MouseButton::Left) => {
                    let answer = self.overlays.click(m.column, m.row, regions.area);
                    self.after_overlay_answer(answer);
                }
                _ => {}
            }
            return;
        }

        if self.editor.is_some()
            && regions
                .rect_of(ModuleId::Preview)
                .contains((m.column, m.row).into())
        {
            if kind == MouseEventKind::Down(MouseButton::Left) {
                self.layout.focus_set(ModuleId::Preview);
                if let Some(editor) = &mut self.editor {
                    editor.interacted = true;
                }
                self.repaint = true;
            }
            let body = super::editor::preview_content_rect(regions.rect_of(ModuleId::Preview));
            if let Some(Err(error)) = self.editor.as_mut().map(|e| e.mouse(m, body)) {
                self.note = Some((
                    format!("Editor pointer input failed: {error:#}"),
                    NoteLevel::Error,
                    Instant::now(),
                ));
            }
            return;
        }
        if let Some(places) = &mut self.places {
            let action = match kind {
                MouseEventKind::Down(MouseButton::Left) => {
                    places.click(m.column, m.row, regions.area)
                }
                MouseEventKind::ScrollDown => {
                    places.scroll(true);
                    super::places::PlaceAction::Consumed
                }
                MouseEventKind::ScrollUp => {
                    places.scroll(false);
                    super::places::PlaceAction::Consumed
                }
                _ => super::places::PlaceAction::Consumed,
            };
            self.place_action(action);
            return;
        }

        // The press that grabbed a scrollbar owns every mouse event until
        // release, even after the pointer leaves the track.
        if self.bars.held().is_some() {
            match kind {
                MouseEventKind::Drag(MouseButton::Left) => {
                    if let Some((bar, above)) = self.bars.drag(m.row) {
                        self.scroll_bar_to(bar, above);
                    }
                }
                MouseEventKind::Up(MouseButton::Left) => {
                    self.bars.release();
                }
                _ => {}
            }
            return;
        }

        // While OSC 72 owns a file drag, mouse reports must not turn a pass
        // over a scrollbar into a new grab or wheel-scroll the source pane.
        if (self.dnd.drag_active || self.dnd.hover_coords.is_some())
            && matches!(
                kind,
                MouseEventKind::Down(MouseButton::Left)
                    | MouseEventKind::Drag(MouseButton::Left)
                    | MouseEventKind::Up(MouseButton::Left)
                    | MouseEventKind::ScrollDown
                    | MouseEventKind::ScrollUp
            )
        {
            return;
        }

        // A new scrollbar grab begins only with a press on a recorded track.
        if kind == MouseEventKind::Down(MouseButton::Left) {
            if let Some((bar, above)) = self.bars.press(m.column, m.row) {
                self.suppress_dnd_offer_until_press = true;
                self.scroll_bar_to(bar, above);
                return;
            }
            self.suppress_dnd_offer_until_press = false;
        } else if kind == MouseEventKind::Up(MouseButton::Left) {
            return;
        }

        if self.audio_here() && regions.hit(m.column, m.row) == Some(ModuleId::Preview) {
            let rect = regions.rect_of(ModuleId::Preview);
            let body = self.audio_body(rect);
            if m.column >= body.x
                && m.column < body.right()
                && m.row >= body.y
                && m.row < body.bottom()
            {
                let button = match kind {
                    MouseEventKind::Down(MouseButton::Left) => Some("left"),
                    MouseEventKind::Down(MouseButton::Right)
                        if self.audio.player_styles_available() =>
                    {
                        Some("right")
                    }
                    MouseEventKind::Drag(MouseButton::Left) => Some("drag"),
                    MouseEventKind::ScrollUp => Some("scroll_up"),
                    MouseEventKind::ScrollDown => Some("scroll_down"),
                    _ => None,
                };
                if let Some(button) = button {
                    self.layout.focus_set(ModuleId::Preview);
                    if let Err(error) =
                        self.audio
                            .pointer(m.column - body.x, m.row - body.y, button)
                    {
                        self.audio_error = Some(error);
                    }
                }
                return;
            }
        }

        if self.commander && regions.hit(m.column, m.row) == Some(ModuleId::Stack) {
            let pane = regions.pane_at(m.column, m.row);
            let rect = regions.pane(pane);
            if !rect.contains((m.column, m.row).into()) {
                return;
            }
            match kind {
                MouseEventKind::Down(button) => {
                    self.focus_pane(pane);
                    if button == MouseButton::Left {
                        if let Some(word) =
                            header::hit(rect, &self.panel_words(ModuleId::Stack), m.column, m.row)
                        {
                            self.word_click(word);
                            return;
                        }
                    }
                    match panels::stack::hit(rect, &self.pane_view(pane), m.column, m.row) {
                        Some(panels::stack::Hit::Row(row)) => {
                            self.core.send(Command::CursorTo(row));
                            if button == MouseButton::Right {
                                self.open_file_menu(m.column, m.row);
                            } else if button == MouseButton::Left
                                && self.clicks.click(m.column, m.row)
                            {
                                self.activate_entry();
                            }
                        }
                        None if button == MouseButton::Right => {
                            self.open_directory_menu(m.column, m.row);
                        }
                        _ => {}
                    }
                }
                MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
                    self.focus_pane(pane);
                    self.core
                        .send(Command::CursorBy(if kind == MouseEventKind::ScrollDown {
                            3
                        } else {
                            -3
                        }));
                }
                _ => {}
            }
            return;
        }

        match kind {
            MouseEventKind::Down(MouseButton::Left) => self.click(&regions, m.column, m.row),
            MouseEventKind::Down(MouseButton::Right) => self.right_click(&regions, m.column, m.row),
            MouseEventKind::ScrollDown => self.scroll_at(&regions, m.column, m.row, 3),
            MouseEventKind::ScrollUp => self.scroll_at(&regions, m.column, m.row, -3),
            _ => {}
        }
        self.clamp_scrolls();
    }

    /// Apply a press's or a drag's `above` to whichever scroll position
    /// `bar` answers for -- the one rule `Scrollbars` asks of a caller (see
    /// its own doc): the position applied here is what the next `record`/
    /// `draw` for `bar` must report back, or its thumb snaps to wherever the
    /// untouched value is still sitting.
    ///
    /// The stack and the operations queue both scroll a cursor into view
    /// with them (`starcore::list::cursor_into_view`), the same inverse of
    /// `clamp_scroll` their own keyboard paging needs -- otherwise the next
    /// `clamp_scrolls` would re-derive the scroll from wherever the cursor
    /// still is and drag it right back. The stack's cursor also goes back
    /// through `Command::CursorTo`, exactly as a click on a row sends it, so
    /// the fold core agrees once its own event reaches it; the operations
    /// cursor is `App`'s own field, moved the same direct way a key already
    /// moves it in `move_focused`.
    fn scroll_bar_to(&mut self, bar: Bar, above: u32) {
        let above = above as usize;
        match bar {
            Bar::Commander(pane) => {
                self.focus_pane(pane);
                let p = &self.panes[pane];
                let height = self.bars.track_of(bar).map(|r| r.height).unwrap_or(0);
                let cursor = starcore::list::cursor_into_view(
                    p.cursor,
                    above,
                    usize::from(height),
                    p.rows.len(),
                );
                self.scroll.insert(p.key, above);
                self.core.send(Command::CursorTo(cursor));
            }
            Bar::Preview => {
                // `clamp_scrolls` only ever caps this to its max, so a value
                // the drag already kept in range survives it untouched.
                let delta = if above < self.preview_scroll { -1 } else { 1 };
                self.preview_scroll = above;
                self.request_pdf_pages(delta);
            }
            Bar::Operations => {
                self.ops_scroll = above;
                let height = self
                    .layout
                    .last
                    .as_ref()
                    .map_or(1, |r| self.operations_visible(r));
                self.ops_cursor = starcore::list::cursor_into_view(
                    self.ops_cursor,
                    above,
                    height,
                    self.view.ops.len(),
                );
            }
            Bar::Stack => {
                self.scroll.insert(self.view.frame_id, above);
                let height = self
                    .bars
                    .track_of(Bar::Stack)
                    .map(|r| r.height)
                    .unwrap_or(0);
                let cursor = starcore::list::cursor_into_view(
                    self.view.cursor,
                    above,
                    usize::from(height),
                    self.view.rows.len(),
                );
                self.view.cursor = cursor;
                self.core.send(Command::CursorTo(cursor));
            }
            Bar::Conflict => {
                if let Some(Overlay::Conflict(p)) = self.overlays.current_mut() {
                    p.scroll = above;
                }
            }
        }
    }

    fn click(&mut self, regions: &Regions, x: u16, y: u16) {
        let view = self.status_view(Instant::now());
        let status_hit: fn(Rect, &status::View<'_>, u16, u16) -> Option<status::Hit> = status::hit;
        #[cfg(feature = "terminal-graphics")]
        let status_hit = if self
            .graphical
            .as_ref()
            .is_some_and(|g| g.uses_pixel_layout())
        {
            status::native_hit
        } else {
            status_hit
        };
        if let Some(hit) = status_hit(regions.status, &view, x, y) {
            match hit {
                status::Hit::Help => {
                    self.overlays
                        .open_help_with_shortcuts(&self.cfg.ui.shortcuts);
                    self.repaint = true;
                }
                status::Hit::Progress => {
                    self.layout.focus_set(ModuleId::Operations);
                }
                status::Hit::Location => {}
            }
            return;
        }

        let Some(module) = regions.hit(x, y) else {
            return;
        };
        let rect = regions.rect_of(module);
        let words = if module == ModuleId::Operations {
            panels::operations::header_words(
                self.core.state().queue.is_paused(),
                self.running_op_id().is_some(),
                self.layout.focus() == ModuleId::Operations,
            )
        } else {
            self.panel_words(module)
        };
        if let Some(word) = header::hit(rect, &words, x, y) {
            self.word_click(word);
            return;
        }

        let double = self.clicks.click(x, y);
        if module.folds() && !self.layout.is_open(module) {
            self.layout.focus_set(module);
            return;
        }
        self.layout.focus_set(module);

        match module {
            ModuleId::Stack => {
                let v = self.stack_view();
                match panels::stack::hit(rect, &v, x, y) {
                    Some(panels::stack::Hit::Crumb(i)) => self.core.send(Command::JumpTo(i)),
                    Some(panels::stack::Hit::Row(i)) => {
                        self.core.send(Command::CursorTo(i));
                        if double {
                            self.activate_entry();
                        }
                    }
                    None => {}
                }
            }
            ModuleId::Operations => {
                let v = self.operations_view();
                if let Some(i) = panels::operations::hit(rect, &v, x, y) {
                    self.ops_cursor = i;
                    if double {
                        self.try_run();
                    }
                }
            }
            ModuleId::Preview => {}
        }
    }

    fn right_click(&mut self, regions: &Regions, x: u16, y: u16) {
        if regions.hit(x, y) != Some(ModuleId::Stack) {
            return;
        }
        let rect = regions.rect_of(ModuleId::Stack);
        let v = self.stack_view();
        match panels::stack::hit(rect, &v, x, y) {
            Some(panels::stack::Hit::Row(i)) => {
                self.core.send(Command::CursorTo(i));
                self.open_file_menu(x, y);
            }
            None => self.open_directory_menu(x, y),
            Some(panels::stack::Hit::Crumb(_)) => {}
        }
    }

    fn scroll_at(&mut self, regions: &Regions, x: u16, y: u16, delta: i32) {
        let Some(module) = regions.hit(x, y) else {
            return;
        };
        match module {
            ModuleId::Stack => {
                let rows = panels::stack::visible_rows(
                    regions.rect_of(ModuleId::Stack),
                    self.view.crumbs.len(),
                    self.layout.fold_rows,
                );
                let current = self.scroll.get(&self.view.frame_id).copied().unwrap_or(0);
                let above = ((current as i64 + i64::from(delta)).max(0) as usize)
                    .min(self.view.rows.len().saturating_sub(rows));
                // Like a scrollbar drag, wheel movement must carry the cursor
                // into the viewport or clamp_scrolls immediately undoes it.
                self.scroll_bar_to(Bar::Stack, above as u32);
            }
            ModuleId::Preview => {
                self.preview_scroll =
                    (self.preview_scroll as i64 + i64::from(delta)).max(0) as usize;
                self.request_pdf_pages(delta);
            }
            ModuleId::Operations => {
                let above = ((self.ops_scroll as i64 + i64::from(delta)).max(0) as usize).min(
                    self.view
                        .ops
                        .len()
                        .saturating_sub(self.operations_visible(regions)),
                );
                self.scroll_bar_to(Bar::Operations, above as u32);
            }
        }
    }

    fn zoom_preview_image(&mut self, _direction: i8) {
        #[cfg(feature = "terminal-graphics")]
        if matches!(self.view.preview.as_deref(), Some(Preview::Image { .. })) {
            if let Some(state) = self.graphical.as_mut().filter(|g| !g.cell_mode) {
                let steps: &[u16] = if self.cfg.preview.image_scale == crate::config::Scale::Pixels
                {
                    &[25, 50, 100, 200, 300, 400, 600, 800]
                } else {
                    &[25, 50, 75, 100, 125, 150, 200, 300, 400, 600, 800]
                };
                let current = state.image_zoom.unwrap_or(100);
                state.image_zoom = match _direction.cmp(&0) {
                    std::cmp::Ordering::Greater => {
                        Some(steps.iter().copied().find(|p| *p > current).unwrap_or(800))
                    }
                    std::cmp::Ordering::Less => Some(
                        steps
                            .iter()
                            .copied()
                            .rev()
                            .find(|p| *p < current)
                            .unwrap_or(25),
                    ),
                    std::cmp::Ordering::Equal => None,
                };
                self.repaint = true;
            }
        }
    }

    fn archive_preview_available(&self) -> bool {
        matches!(self.view.preview.as_deref(), Some(Preview::Document(document))
            if document.kind == "Comic book" || matches!(document.content, crate::fold::preview::model::Content::Archive(_)))
            && self
                .core
                .state()
                .cursor_entry()
                .is_some_and(|entry| !entry.is_dir_like())
    }

    fn browse_archive_preview(&mut self) {
        if self.archive_preview_available() {
            self.core.send(Command::Enter);
            self.layout.focus_set(ModuleId::Stack);
            self.repaint = true;
        }
    }

    fn can_expand_preview(&self) -> bool {
        #[cfg(feature = "terminal-graphics")]
        if matches!(self.view.preview.as_deref(), Some(Preview::Video { .. })) {
            return false;
        }
        self.layout.outline && self.layout.preview_open && !self.audio_here() && self.editor.is_none()
    }

    fn panel_words(&self, module: ModuleId) -> Vec<panels::Word> {
        let mut words = self.content_words(module);
        if module == ModuleId::Preview && self.can_expand_preview() {
            if let Some(i) = words.iter().position(|w| *w == panels::Word::Close) {
                words.insert(i, panels::Word::ExpandPreview(self.layout.preview_expanded));
            }
        }
        words
    }

    fn content_words(&self, module: ModuleId) -> Vec<panels::Word> {
        if module == ModuleId::Preview
            && matches!(self.view.preview.as_deref(), Some(Preview::Document(d)) if d.kind == "Comic book")
        {
            return panels::comic_words();
        }
        if module == ModuleId::Preview && self.archive_preview_available() {
            return vec![panels::Word::BrowseArchive, panels::Word::Close];
        }
        #[cfg(feature = "terminal-graphics")]
        if module == ModuleId::Stack && self.graphical.as_ref().is_some_and(|g| !g.cell_mode) {
            return panels::words(module)
                .into_iter()
                .filter(|word| *word != panels::Word::Back)
                .collect();
        }
        #[cfg(feature = "terminal-graphics")]
        if module == ModuleId::Preview {
            if let Some(word) = self.audio_output_word() {
                return vec![word, panels::Word::Close];
            }
        }
        #[cfg(feature = "terminal-graphics")]
        if module == ModuleId::Preview
            && self.graphical.as_ref().is_some_and(|g| !g.cell_mode)
            && matches!(self.view.preview.as_deref(), Some(Preview::Image { .. }))
        {
            return vec![
                panels::Word::PictureScale(self.cfg.preview.image_scale),
                panels::Word::ZoomOut,
                panels::Word::ZoomReset(self.graphical.as_ref().unwrap().image_zoom.unwrap_or(100)),
                panels::Word::ZoomIn,
                panels::Word::Close,
            ];
        }
        #[cfg(feature = "terminal-graphics")]
        if module == ModuleId::Preview {
            if let Some(words) = self.video_words() {
                return words;
            }
        }
        panels::words(module)
    }

    fn word_click(&mut self, word: panels::Word) {
        let comic = matches!(self.view.preview.as_deref(), Some(Preview::Document(d)) if d.kind == "Comic book");
        match word {
            panels::Word::ComicPrevious
            | panels::Word::ComicNext
            | panels::Word::ComicFitPage
            | panels::Word::ComicFitWidth => {
                let action = match word {
                    panels::Word::ComicPrevious => "previous",
                    panels::Word::ComicNext => "next",
                    panels::Word::ComicFitPage => "fit_page",
                    _ => "fit_width",
                };
                self.extension_input(starfold_preview_protocol::Input::Action {
                    action: action.into(),
                });
            }
            panels::Word::ZoomOut | panels::Word::ZoomIn if comic => {
                self.extension_input(starfold_preview_protocol::Input::Action {
                    action: if word == panels::Word::ZoomIn {
                        "zoom_in"
                    } else {
                        "zoom_out"
                    }
                    .into(),
                });
            }
            panels::Word::BrowseArchive => self.browse_archive_preview(),
            panels::Word::AudioOutput(_) => {
                #[cfg(feature = "terminal-graphics")]
                self.toggle_audio_output();
            }
            panels::Word::VideoPlay(_)
            | panels::Word::VideoMode(_)
            | panels::Word::VideoMute(_)
            | panels::Word::VideoVolumeDown
            | panels::Word::VideoVolumeUp
            | panels::Word::VideoExpand(_) => {
                #[cfg(feature = "terminal-graphics")]
                self.video_action(word);
            }
            panels::Word::View => self.act(Action::ToggleView),
            panels::Word::Places => self.act(Action::Places),
            panels::Word::Bookmark => self.act(Action::Bookmark),
            panels::Word::Back => self.core.send(Command::Back),
            panels::Word::Hidden => self.core.send(Command::SetHidden(!self.view.show_hidden)),
            panels::Word::Sort => self.overlays.open_sort(self.view.sort),
            panels::Word::Filter => self.act(Action::Filter),
            panels::Word::Actions => self.open_actions_modal(),
            panels::Word::Run => self.try_run(),
            panels::Word::Cancel => self.act(Action::CancelRun),
            panels::Word::Copy => self.act(Action::CopyOperations),
            panels::Word::Clear => self.act(Action::ClearQueue),
            panels::Word::ExpandPreview(_) => {
                self.layout.preview_expanded = !self.layout.preview_expanded;
                self.repaint = true;
            }
            panels::Word::Close => self.act(Action::TogglePreview),
            panels::Word::PictureScale(_) => self.cycle_picture_scale(),
            panels::Word::ZoomOut => self.zoom_preview_image(-1),
            panels::Word::ZoomReset(_) => self.zoom_preview_image(0),
            panels::Word::ZoomIn => self.zoom_preview_image(1),
        }
    }

    // -- building the views the panels render from --------------------------

    fn stack_view(&self) -> panels::stack::View<'_> {
        panels::stack::View {
            theme: &self.theme,
            focused: self.layout.focus() == ModuleId::Stack,
            crumbs: &self.view.crumbs,
            rule: self.view.rule.clone(),
            rows: self.view.rows.window(),
            cursor: self.view.cursor,
            scroll: self.scroll.get(&self.view.frame_id).copied().unwrap_or(0),
            fold_rows: self.layout.fold_rows,
            loading: self.view.loading,
            loading_spinner: self.reading_spinner(),
            filter: (!self.view.filter.is_empty()).then_some(self.view.filter.as_str()),
            error: self.view.error.as_deref(),
            truncated: self.view.truncated,
            space: self.view.space,
        }
    }

    fn operations_view(&self) -> panels::operations::View<'_> {
        let incoming = self
            .dnd
            .receiving_uri
            .then_some(self.dnd.choice.as_ref())
            .flatten()
            .map(|choice| {
                let action = if self.dnd.result_kind == Some(OpKind::Move) {
                    "MOVE"
                } else {
                    "COPY"
                };
                format!(
                    "{action} → {}",
                    home_relative(&choice.dest, &self.view.home)
                )
            });
        panels::operations::View {
            theme: &self.theme,
            focused: self.layout.focus() == ModuleId::Operations,
            folded: !self.layout.is_open(ModuleId::Operations),
            paused: self.core.state().queue.is_paused(),
            active: self.running_op_id().is_some(),
            rows: &self.view.ops,
            unmounting: self.view.unmounting.as_deref(),
            incoming,
            spinner: self.unmount_spinner(),
            cursor: self.ops_cursor,
            scroll: if self.view.ops_active && self.layout.focus() != ModuleId::Operations {
                self.view
                    .ops
                    .iter()
                    .position(|row| {
                        row.tone == panels::operations::Tone::Running || row.status == "planning"
                    })
                    .unwrap_or(self.ops_scroll)
            } else {
                self.ops_scroll
            },
            hint: if self.op_id_at_cursor().is_some_and(|id| {
                self.core.state().queue.iter().any(|op| {
                    op.id == id
                        && op.status == OpStatus::Failed
                        && super::overlays::failure::Failure::from_op(op)
                            .sudo_retry
                            .is_some()
                })
            }) {
                "s retry as admin · enter details · x remove"
            } else if self
                .view
                .ops
                .get(self.ops_cursor)
                .is_some_and(|row| row.tone == panels::operations::Tone::Failed)
            {
                "enter details · x remove"
            } else if self.core.state().queue.is_paused() {
                "enter resume · ctrl+x cancel · x remove · esc remove waiting"
            } else {
                "ctrl+x cancel · x remove · esc remove waiting"
            },
        }
    }

    fn unmount_spinner(&self) -> &'static str {
        let phase = self
            .unmount_started
            .as_ref()
            .map(|(_, started)| (started.elapsed().as_millis() / 120) as usize)
            .unwrap_or(0);
        super::SPINNER[phase % super::SPINNER.len()]
    }

    fn reading_spinner(&self) -> &'static str {
        let phase = (self.animation_started.elapsed().as_millis() / 120) as usize;
        super::SPINNER[phase % super::SPINNER.len()]
    }

    fn status_view(&self, now: Instant) -> status::View<'_> {
        let hints: &[(&str, &str)] = if self.editor.is_some() {
            &[("editor", "use its save and quit keys")]
        } else if self.view.search_active {
            &[
                ("esc", "cancel / close search"),
                ("space", "mark"),
                ("c", "actions"),
                ("F3", "search"),
            ]
        } else {
            match self.layout.focus() {
                ModuleId::Stack => &[
                    ("/", "filter"),
                    ("space", "mark"),
                    ("enter", "open"),
                    ("y", "yank"),
                    ("p", "paste"),
                    ("m", "move"),
                    ("dd", "delete"),
                ],
                ModuleId::Operations => &[
                    ("enter", "details/resume"),
                    ("C", "copy operations"),
                    ("ctrl+x", "cancel"),
                    ("x", "remove"),
                    ("esc", "remove waiting"),
                ],
                ModuleId::Preview if self.extension_interactive() => &[("F6", "browser")],
                ModuleId::Preview if self.audio_here() => &[
                    ("space", "pause"),
                    ("[/]", "track"),
                    ("←/→", "seek"),
                    ("+/-", "volume"),
                    ("x", "stop"),
                    ("o", "buttons"),
                    ("w/W", "visualizer"),
                    ("d", "seek style"),
                    ("O", "external"),
                ],
                #[cfg(feature = "terminal-graphics")]
                ModuleId::Preview
                    if self.graphical.as_ref().is_some_and(|g| !g.cell_mode)
                        && matches!(self.view.preview.as_deref(), Some(Preview::Image { .. })) =>
                {
                    &[
                        ("+/-", "zoom"),
                        ("0", "reset zoom"),
                        ("z", "scale"),
                        ("i", "fold"),
                    ]
                }
                ModuleId::Preview => &[("j/k", "scroll"), ("i", "fold"), ("z", "scale")],
            }
        };
        status::View {
            theme: &self.theme,
            note: self.note.as_ref(),
            now,
            progress: self.view.running_bar.as_deref(),
            hints,
            marked: &self.view.marked,
            location: &self.view.location,
            graphics: self.graphics.name(),
        }
    }

    /// Put files on the desktop clipboard for a desktop or another file
    /// manager to paste. Locations inside archives have no path there.
    fn copy_files_to_clipboard(
        &mut self,
        paths: &[PathBuf],
    ) -> std::result::Result<&'static str, String> {
        let files: Vec<PathBuf> = paths
            .iter()
            .filter_map(|key| match crate::fold::location::Location::from_key(key) {
                Ok(crate::fold::location::Location::Filesystem(path)) => Some(path),
                _ => None,
            })
            .collect();
        if files.is_empty() {
            return Err("only files inside archives were chosen".into());
        }
        crate::ui::clipboard::copy_files(&files)
    }

    fn copy_ui_text(&mut self, text: &str) -> std::result::Result<&'static str, String> {
        #[cfg(feature = "terminal-graphics")]
        if let Some(graphical) = self.graphical.as_mut() {
            graphical.effects.push(
                starcore::terminal_graphics::protocol::ServerMessage::Clipboard {
                    text: text.into(),
                },
            );
            return Ok("copied to local clipboard");
        }
        crate::ui::clipboard::copy_text(text)
    }

    // -- drawing --------------------------------------------------------

    pub fn draw(&mut self, area: Rect, buf: &mut Buffer) {
        if self.picker.is_some() {
            self.draw_picker(area, buf);
            return;
        }
        if let Some((id, action)) = self.archive_resolution {
            let status = self
                .core
                .state()
                .queue
                .iter()
                .find(|op| op.id == id)
                .map(|op| op.status);
            match status {
                Some(OpStatus::Done) => {
                    let dirty = self
                        .core
                        .state()
                        .listings
                        .values()
                        .any(|l| l.archive_changes > 0);
                    if !dirty {
                        self.archive_resolution = None;
                        self.act(action);
                    }
                }
                Some(OpStatus::Failed | OpStatus::Cancelled) => {
                    self.archive_resolution = None;
                }
                _ => {}
            }
        }

        if let Some(key) = self.archive_activation.clone() {
            let state = self.core.state();
            let ready = state.archive_materialized.contains_key(&key);
            let still_selected = state.cursor_entry().is_some_and(|e| e.path == key);
            drop(state);
            if !still_selected {
                self.archive_activation = None;
            } else if ready {
                self.archive_activation = None;
                self.activate_entry();
            }
        }
        let bg = Style::default()
            .bg(panels::rgb(self.theme.bg))
            .fg(panels::rgb(self.theme.fg));
        buf.set_style(area, bg);

        // Taken out for the length of the draw rather than borrowed: every
        // panel's own `*_view()` builder takes `&self`, which would otherwise
        // make `&mut self.bars` conflict with it for as long as the view it
        // returned stays alive. `self.bars` is put back before returning,
        // held's survival across `begin_frame` included, exactly as if it
        // had never left.
        let mut bars = std::mem::take(&mut self.bars);
        bars.begin_frame();

        #[allow(unused_mut)]
        let mut padding = (self.cfg.ui.padding_x, self.cfg.ui.padding_y);
        #[cfg(feature = "terminal-graphics")]
        {
            let pixels = self
                .graphical
                .as_ref()
                .is_some_and(|state| !state.cell_mode);
            self.layout.tab_rows = if pixels { 2 } else { 1 };
            self.layout.workspace_sidebar =
                self.cfg.ui.workspace_navigation == crate::config::WorkspaceNavigation::Sidebar;
            self.layout.native_rack = self
                .graphical
                .as_ref()
                .is_some_and(|state| state.uses_pixel_layout());
            self.layout.desk = self.layout.native_rack && self.theme.rack.desk().is_some();
            self.layout.outline = self.layout.desk && self.theme.outline();
            let adaptive = self.graphical.as_ref()
                .filter(|g| self.layout.outline && g.list_pages)
                .and_then(|g| g.viewport.map(|v| v.width));
            self.layout.native_mode(adaptive, self.commander, self.active_pane);
            self.layout.cell_height = self.audio_cell_size.map_or(0, |(_, h)| h);
            if pixels && area.width >= layout::MIN_COLS + 4 && area.height >= layout::MIN_ROWS + 2 {
                padding = (1, 0);
            }
        }
        let incoming =
            self.dnd.receiving_uri && self.dnd.choice.is_some() && self.dnd.result_kind.is_some();
        let queued = u16::try_from(
            self.view.ops.len()
                + usize::from(self.view.unmounting.is_some())
                + usize::from(incoming),
        )
        .unwrap_or(u16::MAX);
        self.layout.ops_active = self.view.ops_active || incoming;
        self.layout.tabs_visible = self.core.state().tabs.tabs.len() > 1;
        #[cfg(feature = "terminal-graphics")]
        if self.layout.native_rack && (area.height >= 40 || self.layout.desk) {
            self.layout.tabs_visible = true;
        }
        #[cfg(feature = "terminal-graphics")]
        let held_regions = self
            .graphical
            .as_ref()
            .and_then(|state| state.drag_regions())
            .cloned();
        #[cfg(not(feature = "terminal-graphics"))]
        let held_regions: Option<layout::Regions> = None;
        // Use the same geometry for painting and hit testing throughout a file
        // gesture, even if background preview/queue state changes meanwhile.
        let regions = if let Some(regions) = held_regions {
            self.layout.last = Some(regions.clone());
            Some(regions)
        } else {
            self.layout.regions(area, padding, queued).cloned()
        };
        let Some(regions) = regions else {
            too_small(area, buf, &self.theme);
            self.bars = bars;
            return;
        };
        let _rack =
            panels::stack::rack_scope(
                self.layout.native_rack && layout::rack_browser(&regions),
                self.theme.desktop_chrome(),
                self.layout.balance_controls(),
            );

        #[cfg(feature = "terminal-graphics")]
        let is_pixel_frontend = self
            .graphical
            .as_ref()
            .is_some_and(|state| !state.cell_mode);
        #[cfg(not(feature = "terminal-graphics"))]
        let is_pixel_frontend = false;
        if !is_pixel_frontend && self.layout.preview_open {
            self.extension_viewport(
                panels::preview::content_rect(regions.rect_of(ModuleId::Preview)),
                self.audio_cell_size.unwrap_or((8, 16)),
            );
        }
        self.tab_hits.clear();
        if let Some(rect) = regions.tabs {
            let mut rect = if !regions.workspace_sidebar && rect.height >= 5 {
                Rect::new(
                    rect.x + 1,
                    rect.bottom() - 2,
                    rect.width.saturating_sub(2),
                    2,
                )
            } else {
                rect
            };
            #[cfg(feature = "terminal-graphics")]
            if self.layout.native_rack && self.layout.tab_rows >= 9 {
                rect.x += 14;
                rect.width = rect.width.saturating_sub(30);
            }
            let items = self.tab_items();
            let active = self.core.state().tabs.active().id;
            let render = if self.layout.native_rack {
                if regions.workspace_sidebar {
                    super::tabs::sidebar
                } else {
                    super::tabs::numbered
                }
            } else {
                super::tabs::rail
            };
            self.tab_hits = render(
                rect,
                &items,
                active,
                &mut self.tab_strip_offset,
                buf,
                &self.theme,
            );
        }
        self.resize_row_windows(usize::from(regions.rect_of(ModuleId::Stack).height));
        let focus = self.layout.focus();

        if self.commander {
            for pane in 0..self.panes.len() {
                let rect = regions.pane(pane);
                if rect.is_empty() { continue; }
                let view = self.pane_view(pane);
                // The spaced heading and the active marker fit exactly at 30
                // columns without the dash. Keep the marker visible there.
                let compact_left = pane == 0 && pane == self.active_pane && rect.width < 31;
                let compact_left_title =
                    compact_left.then(|| format!("{} › LEFT", panels::HEADING));
                panels::stack::render_named(
                    rect,
                    buf,
                    &view,
                    &mut bars,
                    match (pane, pane == self.active_pane) {
                        (0, _) => compact_left_title.as_deref().unwrap_or(panels::HEADING),
                        (_, true) => "› RIGHT",
                        (_, false) => "RIGHT",
                    },
                    (pane == 0 && !compact_left).then_some(if pane == self.active_pane {
                        "› LEFT"
                    } else {
                        "LEFT"
                    }),
                    Bar::Commander(pane),
                );
            }
        } else {
            let sv = self.stack_view();
            if self.view.search_active {
                panels::stack::render_named(
                    regions.rect_of(ModuleId::Stack),
                    buf,
                    &sv,
                    &mut bars,
                    "SEARCH",
                    Some(&self.view.location),
                    Bar::Stack,
                );
            } else {
                panels::stack::render(regions.rect_of(ModuleId::Stack), buf, &sv, &mut bars);
            }
        }

        if let Some((row, text)) = self.drop_target_row(&regions) {
            let style = Style::default()
                .fg(panels::rgb(self.theme.row_cursor_fg))
                .bg(panels::rgb(self.theme.row_cursor_bg));
            buf.set_string(row.x, row.y, " ".repeat(usize::from(row.width)), style);
            buf.set_string(row.x + 1, row.y, text, style.add_modifier(Modifier::BOLD));
        }

        let placement = if let Some(editor) = self.editor.as_mut() {
            if let Err(error) = editor.render(regions.rect_of(ModuleId::Preview), buf, &self.theme)
            {
                self.note = Some((
                    format!("Editor display failed: {error:#}"),
                    NoteLevel::Error,
                    Instant::now(),
                ));
            }
            None
        } else if self.audio_here() {
            self.draw_audio(regions.rect_of(ModuleId::Preview), buf);
            None
        } else {
            #[cfg(feature = "terminal-graphics")]
            let movie_details = self.movie_details_preview();
            #[cfg(not(feature = "terminal-graphics"))]
            let movie_details: Option<Preview> = None;
            let mut pv = panels::preview::View {
                theme: &self.theme,
                focused: focus == ModuleId::Preview,
                folded: !self.layout.is_open(ModuleId::Preview),
                name: self.view.preview_name.as_deref(),
                preview: movie_details.as_ref().or(self.view.preview.as_deref()),
                scroll: self.preview_scroll,
                pixel_image: {
                    #[cfg(feature = "terminal-graphics")]
                    {
                        // Both frontend modes own image presentation. Painting
                        // half-block posters here leaves a differently fitted
                        // second picture underneath the client's live video.
                        self.graphical.is_some()
                    }
                    #[cfg(not(feature = "terminal-graphics"))]
                    {
                        false
                    }
                },
                graphics: Some(&mut self.graphics),
                scale: self.cfg.preview.image_scale,
            };
            panels::preview::render(regions.rect_of(ModuleId::Preview), buf, &mut pv, &mut bars)
        };

        #[cfg(feature = "terminal-graphics")]
        self.draw_movie_loading(regions.rect_of(ModuleId::Preview), buf);

        {
            let ov = self.operations_view();
            if !regions.rect_of(ModuleId::Operations).is_empty() {
                panels::operations::render(
                    regions.rect_of(ModuleId::Operations),
                    buf,
                    &ov,
                    &mut bars,
                );
            }
        }

        let hotkeys_enabled = self.filter.is_none()
            && self.places.is_none()
            && !self.overlays.is_open()
            && !self.g_pending
            && self.editor.is_none();
        if self.commander {
            for pane in 0..self.panes.len() {
                if regions.pane(pane).is_empty() { continue; }
                panels::highlight_header_hotkeys(
                    regions.pane(pane),
                    ModuleId::Stack,
                    buf,
                    &self.theme,
                    hotkeys_enabled,
                    focus == ModuleId::Stack,
                );
            }
        } else {
            panels::highlight_header_hotkeys(
                regions.rect_of(ModuleId::Stack),
                ModuleId::Stack,
                buf,
                &self.theme,
                hotkeys_enabled,
                focus == ModuleId::Stack,
            );
        }
        for module in [ModuleId::Preview, ModuleId::Operations] {
            let word_list = if module == ModuleId::Operations {
                panels::operations::header_words(
                    self.core.state().queue.is_paused(),
                    self.running_op_id().is_some(),
                    focus == ModuleId::Operations,
                )
            } else {
                self.panel_words(module)
            };
            panels::highlight_header_hotkeys_for_words(
                regions.rect_of(module),
                &word_list,
                module,
                buf,
                &self.theme,
                hotkeys_enabled,
                focus == module,
            );
        }

        status::render(regions.status, buf, &self.status_view(Instant::now()));

        if let Some(p) = placement {
            // Taken out of the view for the length of the paint: scaling
            // needs `&mut self`, and the picture is behind an `Arc` for
            // exactly this.
            let data = match self.view.preview.as_deref() {
                #[cfg(feature = "media")]
                Some(Preview::Video { poster, .. }) => Some(Arc::clone(&poster.pixels)),
                Some(Preview::Image { data, .. }) => Some(Arc::clone(data)),
                Some(Preview::Document(d)) => d.image.clone(),
                _ => None,
            };
            if let Some(data) = data {
                // The pixels the protocol is built from: the source picture
                // where the mode asks for nothing, and a scaled copy of it
                // where the mode asks it to grow.
                let pixels = match &p.scale {
                    Some(scaling) => self.scale_picture(p.source, &data, scaling),
                    None => Arc::clone(&data),
                };
                if !self.picture_ids.contains(&p.id) {
                    self.picture_ids.push(p.id);
                }
                if let Some(proto) = self.graphics.protocol(p.id, &pixels, p.area) {
                    Image::new(proto).render(p.area, buf);
                }
            }
        }

        #[cfg(feature = "terminal-graphics")]
        if let Some(graphical) = &mut self.graphical {
            if !graphical.cell_mode
                && (self.overlays.is_open() || self.places.is_some() || self.tab_picker.is_some())
            {
                graphical.base_buffer = Some(buf.clone());
                graphical.base_scrollbars = bars
                    .visible()
                    .map(|(track, thumb)| graphical::scrollbar(track, thumb))
                    .collect();
            }
        }

        // Overlays are modal: while one is open, only its own bar (the
        // conflict prompt's list) may be pressed, not whatever the stack,
        // preview and operations just drew behind it. A second
        // `begin_frame` clears those three back out; a grab already held
        // survives it regardless, since that is the whole point of a grab
        // outliving the frame it started on.
        if self.overlays.is_open() {
            bars.begin_frame();
        }
        let overlay_cursor = self
            .overlays
            .render(regions.area, buf, &self.theme, &mut bars);
        match overlay_cursor {
            Some((x, y)) => reverse_cell(buf, regions.area, x, y),
            None => {
                if self.filter.is_some() {
                    if let Some((x, y)) = self.filter_caret(&regions) {
                        reverse_cell(buf, regions.area, x, y);
                    }
                }
            }
        }

        if let Some(picker) = &mut self.tab_picker {
            picker.render(regions.area, buf, &self.theme);
        }
        self.bars = bars;
        let spinner = self.unmount_spinner();
        if let Some(places) = &mut self.places {
            self.bars.begin_frame();
            places.set_spinner(spinner);
            #[cfg(feature = "terminal-graphics")]
            if self.layout.outline
                && self.graphical.as_ref().is_some_and(|g| g.supports_dropdown())
            {
                // The native menu owns its scroll window and paints over the intact base.
                return;
            }
            if let Some((x, y)) = places.render(regions.area, buf, &self.theme) {
                reverse_cell(buf, regions.area, x, y);
            }
        }
    }

    /// Where the live filter text ends on the active level's rule row --
    /// an approximation, since `panels::stack` composes that row's text
    /// itself rather than through a widget that would hand a caret column
    /// back. Close enough for a blinking mark at the right edge of the row.
    fn filter_caret(&self, regions: &Regions) -> Option<(u16, u16)> {
        if self.commander {
            let area = regions.pane(self.active_pane);
            let split = panels::stack::split(header::body(area), 0, 0);
            return Some((split.rule.right().saturating_sub(2), split.rule.y));
        }
        let body = header::body(regions.rect_of(ModuleId::Stack));
        let split = panels::stack::split(body, self.view.crumbs.len(), self.layout.fold_rows);
        if split.rule.height == 0 || split.rule.width < 2 {
            return None;
        }
        Some((split.rule.x + split.rule.width - 2, split.rule.y))
    }

    // -- frame snapshots --------------------------------------------------
    //
    // Three small hooks `ui/frames.rs` needs and nothing else does: a frame
    // has to be pinned to a fixed clock and zone to be deterministic (see
    // that module's doc), and it needs to read `ViewData` to find a row by
    // name the way `key`/`mouse` already do internally.

    /// Read what the last `refresh` copied out of `State` -- everything a
    /// frame snapshot needs to find a row by name or assert on what is
    /// marked, queued or previewed.
    #[cfg(test)]
    pub(crate) fn view(&self) -> &ViewData {
        &self.view
    }

    /// Pin the zone a row's `time` column is formatted in. Invalidates
    /// `seen_version` and re-runs `refresh` immediately, the same way
    /// `App::new` primes the first one, so the change is visible without a
    /// fresh `Event` to react to.
    #[cfg(test)]
    pub(crate) fn set_tz(&mut self, tz: jiff::tz::TimeZone) {
        self.tz = tz;
        self.seen_version = u64::MAX;
        self.refresh();
    }

    /// Pin the clock `refresh` reads a row's `time` column against --
    /// [`crate::fold::testing::now`], so it agrees with the fixture's own
    /// pinned mtimes regardless of when the test actually runs. See
    /// [`Self::set_tz`] for why this re-runs `refresh` on the spot.
    #[cfg(test)]
    pub(crate) fn set_now(&mut self, now: std::time::SystemTime) {
        self.now_override = Some(now);
        self.seen_version = u64::MAX;
        self.refresh();
    }
}

fn drop_target_hint(
    offer: Option<&wire_dnd::Offer>,
    dest: &Path,
    allowed: i32,
    width: u16,
) -> String {
    let action = if offer.is_some() || allowed == 3 {
        "COPY / MOVE"
    } else if allowed == 2 {
        "MOVE"
    } else {
        "COPY"
    };
    let source = match offer.map(|offer| offer.sources.as_slice()) {
        Some([path]) => path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned(),
        Some(paths) => format!("{} items", paths.len()),
        None => "incoming files".to_string(),
    };
    let destination = dest
        .file_name()
        .unwrap_or(dest.as_os_str())
        .to_string_lossy();
    let destination = if dest.file_name().is_some() {
        format!("{destination}/")
    } else {
        destination.into_owned()
    };
    let prefix = format!("⇢ {action}  ");
    let suffix = format!("  →  {destination}");
    let room = width.saturating_sub(panels::width_of(&prefix) + panels::width_of(&suffix));
    if room == 0 {
        return panels::fit(&format!("⇢ {action} → {destination}"), width);
    }
    let source = if panels::width_of(&source) > room {
        panels::fit(&source, room)
    } else {
        source
    };
    format!("{prefix}{source}{suffix}")
}

fn reverse_cell(buf: &mut Buffer, area: Rect, x: u16, y: u16) {
    if x >= area.x && y >= area.y && x < area.x + area.width && y < area.y + area.height {
        buf[(x, y)].modifier |= Modifier::REVERSED;
    }
}

fn too_small(area: Rect, buf: &mut Buffer, theme: &Theme) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    let text = format!(
        "STAR/FOLD needs at least {}\u{d7}{}",
        layout::MIN_COLS,
        layout::MIN_ROWS
    );
    let text: String = text.chars().take(usize::from(area.width)).collect();
    let x = area.x + area.width.saturating_sub(text.chars().count() as u16) / 2;
    let y = area.y + area.height / 2;
    buf.set_string(x, y, text, Style::default().fg(panels::rgb(theme.error)));
}

/// `~` for the home directory, `name/` for anything else.
fn level_name(dir: &std::path::Path, home: &std::path::Path) -> String {
    if dir == home {
        return "~".to_string();
    }
    match dir.file_name() {
        Some(n) => format!("{}/", n.to_string_lossy()),
        None => format!("{}/", dir.display()),
    }
}

/// The active directory, with the home prefix replaced by `~`.
fn home_relative(dir: &std::path::Path, home: &std::path::Path) -> String {
    if crate::fold::location::is_archive(dir) {
        return crate::fold::location::display(dir);
    }
    if dir == home {
        return "~".to_string();
    }
    match dir.strip_prefix(home) {
        Ok(rest) if !rest.as_os_str().is_empty() => format!("~/{}", rest.display()),
        _ => dir.display().to_string(),
    }
}

/// Which picture a preview is showing, if it is showing one.
///
/// The address rather than the `Arc`, because the answer is only ever
/// compared with another answer, and the two `Arc`s involved are both alive
/// at the moment of the comparison.
fn picture_address(preview: Option<&Preview>) -> Option<ImageId> {
    match preview {
        #[cfg(feature = "media")]
        Some(Preview::Video { poster, .. }) => Some(ImageId::of_arc(&poster.pixels)),
        Some(Preview::Image { data, .. }) => Some(ImageId::of_arc(data)),
        Some(Preview::Document(d)) => d.image.as_ref().map(ImageId::of_arc),
        _ => None,
    }
}

fn display_name(path: &std::path::Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// Button pictures are independent of the cover-art mode. Measure only at
/// startup/resize because switching modes invalidates the graphics cache.
fn transport_cell_size(graphics: &mut Graphics) -> Option<(u16, u16)> {
    let mode = graphics.mode();
    if matches!(
        mode,
        starcore::graphics::Mode::Off | starcore::graphics::Mode::Blocks
    ) {
        graphics.set_mode(starcore::graphics::Mode::Auto);
        let size = graphics.cell_size();
        graphics.set_mode(mode);
        size
    } else {
        graphics.cell_size()
    }
}

/// The player's area in a preview without the desk's header, as the
/// default-theme tests see it.
#[cfg(test)]
fn audio_body(area: Rect) -> Rect {
    audio_body_with(area, false)
}

/// Keep the protocol's bounded canvas centered in unusually wide terminals.
///
/// `headless` is the desk chrome in pixels, where AMP's deck is the whole
/// pane: no title strip above it, so the player starts where one would.
fn audio_body_with(area: Rect, headless: bool) -> Rect {
    let mut body = header::body(area);
    if headless {
        let top = area.y.saturating_add(1).min(body.y);
        body.height += body.y - top;
        body.y = top;
    }
    let width = body.width.min(240);
    body.x += (body.width - width) / 2;
    body.width = width;
    body.height = body.height.min(20);
    body
}

fn audio_candidates(state: &crate::fold::State) -> Vec<PathBuf> {
    state
        .rows(state.active_frame())
        .into_iter()
        .filter(|e| e.kind == EntryKind::File || e.link_kind == Some(EntryKind::File))
        .map(|e| e.path.clone())
        .collect()
}

fn row_mark(entry: &Entry, selection: &Selection) -> panels::stack::Mark {
    if selection.is_empty() {
        panels::stack::Mark::None
    } else if selection.is_marked(&entry.path) {
        panels::stack::Mark::Marked
    } else {
        panels::stack::Mark::Unmarked
    }
}

fn build_row(
    entry: &Entry,
    selection: &Selection,
    tz: &jiff::tz::TimeZone,
    now: std::time::SystemTime,
) -> panels::stack::Row {
    let kind = if entry.kind == EntryKind::Symlink {
        panels::stack::Kind::Symlink {
            broken: entry.link_kind.is_none(),
        }
    } else if entry.kind == EntryKind::Dir {
        panels::stack::Kind::Dir
    } else if entry.executable {
        panels::stack::Kind::Exec
    } else if entry.hidden {
        panels::stack::Kind::Hidden
    } else {
        panels::stack::Kind::File
    };

    let name = if entry.is_dir_like() {
        format!("{}/", entry.display)
    } else {
        entry.display.clone()
    };

    let ext = match kind {
        panels::stack::Kind::Dir => "dir".to_string(),
        panels::stack::Kind::Symlink { .. } => "link".to_string(),
        _ => entry.ext(),
    };

    let size = if entry.is_dir_like() {
        "-".to_string()
    } else {
        crate::fold::format::size(entry.len)
    };

    let time = entry
        .modified
        .map(|t| crate::fold::format::when(t, tz, now))
        .unwrap_or_else(|| "-".to_string());

    panels::stack::Row {
        mark: row_mark(entry, selection),
        name,
        kind,
        ext,
        size,
        time,
    }
}

/// Plain text from the current queue, with full paths and failures that may
/// be elided in the terminal panel. The state guard is dropped before the
/// caller touches the system clipboard.
fn operations_report(queue: &crate::fold::ops::Queue, home: &Path) -> Option<String> {
    use std::fmt::Write as _;

    queue.iter().next()?;
    let mut report = String::from("STAR/FOLD OPERATIONS\n");
    for (index, op) in queue.iter().enumerate() {
        let status = build_op_row(op, home, queue.is_paused()).status;
        let _ = writeln!(report, "\n{}. {} — {}", index + 1, op.title(), status);
        for source in op.import_sources.as_ref().unwrap_or(&op.sources) {
            let _ = writeln!(report, "  source: {}", source.display());
        }
        if let Some(dest) = &op.dest {
            let _ = writeln!(report, "  destination: {}", dest.display());
        }
        if let Some(reason) = &op.failure {
            let _ = writeln!(report, "  error: {reason}");
        }
        for (path, reason) in &op.failed {
            let _ = writeln!(report, "  failed: {} — {reason}", path.display());
        }
        if op.skipped > 0 {
            let _ = writeln!(report, "  skipped: {}", op.skipped);
        }
        if matches!(op.status, OpStatus::Running | OpStatus::Planning) {
            let _ = writeln!(
                report,
                "  progress: {} / {} bytes",
                op.progress.done(),
                op.progress.total()
            );
        }
    }
    Some(report)
}

fn build_op_row(op: &Op, home: &std::path::Path, paused: bool) -> panels::operations::OpRow {
    use panels::operations::Tone;

    let (status, tone) = match op.status {
        OpStatus::Queued => (
            if paused { "paused" } else { "waiting" }.to_string(),
            Tone::Pending,
        ),
        OpStatus::Planning if op.import_sources.is_some() && op.kind == OpKind::Copy => {
            ("checking destination names".to_string(), Tone::Running)
        }
        OpStatus::Planning if op.import_sources.is_some() => {
            ("placing received files".to_string(), Tone::Running)
        }
        OpStatus::Planning => ("planning".to_string(), Tone::Pending),
        OpStatus::NeedsPolicy => {
            let n = op.plan.as_ref().map(|p| p.conflicts.len()).unwrap_or(0);
            let noun = if n == 1 { "conflict" } else { "conflicts" };
            (format!("waiting: {n} {noun}"), Tone::Conflict)
        }
        OpStatus::Running => {
            if op.import_sources.is_some() && op.kind == OpKind::Copy {
                (
                    format!(
                        "receiving {}",
                        crate::fold::format::size(op.progress.done())
                    ),
                    Tone::Running,
                )
            } else {
                (
                    format!(
                        "{} {}",
                        if op.import_sources.is_some() {
                            "copying"
                        } else {
                            running_verb_lower(op.kind)
                        },
                        op.progress.percent()
                    ),
                    Tone::Running,
                )
            }
        }
        OpStatus::Done => (
            if op.label.is_some() && op.skipped == op.sources.len() {
                "already empty".to_string()
            } else {
                "done".to_string()
            },
            Tone::Done,
        ),
        OpStatus::Failed if matches!(op.kind, OpKind::Delete(_)) => {
            let count = op.failed.len();
            let total = op.sources.len().max(count);
            let prefix = if count > 0 && op.kind == OpKind::Delete(DeleteHow::Permanent) {
                format!("{count}/{total} failed")
            } else {
                "failed".to_string()
            };
            (
                op.failure.as_ref().map_or(prefix.clone(), |reason| {
                    let source_prefix = op
                        .failed
                        .first()
                        .map(|(path, _)| format!("{}: ", path.display()));
                    let detail = source_prefix
                        .as_deref()
                        .and_then(|path| reason.strip_prefix(path))
                        .unwrap_or(reason);
                    format!("{prefix}: {detail}")
                }),
                Tone::Failed,
            )
        }
        OpStatus::Failed => (
            op.failure
                .as_ref()
                .filter(|reason| reason.starts_with("not enough space:"))
                .map_or_else(
                    || "failed".to_string(),
                    |reason| format!("failed: {reason}"),
                ),
            Tone::Failed,
        ),
        OpStatus::Cancelled => ("cancelled".to_string(), Tone::Failed),
    };
    let bar =
        if op.import_sources.is_some() && op.status == OpStatus::Running && op.kind == OpKind::Copy
        {
            Some(op.progress.receiving_with_rate(10))
        } else {
            (matches!(op.status, OpStatus::Running | OpStatus::Planning) && op.progress.total() > 0)
                .then(|| op_progress_bar(op))
        };

    panels::operations::OpRow {
        title: if matches!(op.kind, OpKind::Delete(_)) && !op.failed.is_empty() {
            let path = &op.failed[0].0;
            let more = if op.failed.len() > 1 {
                format!(" +{} more", op.failed.len() - 1)
            } else {
                String::new()
            };
            format!("{}: {}{more}", op.title(), home_relative(path, home))
        } else {
            op_title(op, home)
        },
        status,
        bar,
        tone,
    }
}

/// `Op::title` with the destination spelled the way the status row spells a
/// directory: `~` for home and relative to it, since the queue is read next
/// to the location it will land in.
fn op_title(op: &Op, home: &std::path::Path) -> String {
    if op.label.is_some() {
        return op.title();
    }
    match &op.dest {
        Some(dest) => {
            let verb = op.title();
            let verb = verb.split(" \u{2192} ").next().unwrap_or(&verb).to_string();
            let source = op
                .import_sources
                .as_ref()
                .unwrap_or(&op.sources)
                .first()
                .map(|path| home_relative(path, home))
                .unwrap_or_default();
            let more = if op.sources.len() > 1 {
                format!(" +{}", op.sources.len() - 1)
            } else {
                String::new()
            };
            format!(
                "{verb}: {source}{more} \u{2192} {}",
                home_relative(dest, home)
            )
        }
        None => op.title(),
    }
}

fn op_progress_line(op: &Op) -> String {
    if op.import_sources.is_some() && op.kind == OpKind::Copy && op.status == OpStatus::Running {
        format!("RECEIVING {}", op.progress.receiving_with_rate(10))
    } else {
        let verb = if op.import_sources.is_some() {
            "COPYING"
        } else {
            running_verb_upper(op.kind)
        };
        if op.status == OpStatus::Running
            && (matches!(op.kind, OpKind::Copy | OpKind::Move) || op.import_sources.is_some())
        {
            format!("{verb} {}", op_progress_bar(op))
        } else {
            op.progress.line(verb)
        }
    }
}

fn op_progress_bar(op: &Op) -> String {
    if op.status == OpStatus::Running
        && (matches!(op.kind, OpKind::Copy | OpKind::Move) || op.import_sources.is_some())
    {
        op.progress.bar_with_estimate(10)
    } else {
        op.progress.bar(10)
    }
}

fn running_verb_lower(kind: OpKind) -> &'static str {
    match kind {
        OpKind::Copy => "copying",
        OpKind::Move => "moving",
        OpKind::Delete(_) => "deleting",
        OpKind::Rename => "renaming",
        OpKind::Compress(_) => "compressing",
        OpKind::Extract => "extracting",
        OpKind::ArchiveSave => "saving archive",
        OpKind::ArchiveDiscard => "discarding edits",
        OpKind::ArchiveTest => "testing archive",
    }
}

fn running_verb_upper(kind: OpKind) -> &'static str {
    match kind {
        OpKind::Copy => "COPYING",
        OpKind::Move => "MOVING",
        OpKind::Delete(_) => "DELETING",
        OpKind::Rename => "RENAMING",
        OpKind::Compress(_) => "COMPRESSING",
        OpKind::Extract => "EXTRACTING",
        OpKind::ArchiveSave => "SAVING ARCHIVE",
        OpKind::ArchiveDiscard => "DISCARDING EDITS",
        OpKind::ArchiveTest => "TESTING ARCHIVE",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::fake;
    use crate::ui::overlays;
    use starcore::crossterm::event::KeyModifiers;
    use starcore::ratatui::style::Color;

    fn key(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
    }

    fn code(c: KeyCode) -> KeyEvent {
        KeyEvent::new(c, KeyModifiers::NONE)
    }

    fn mouse(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
        MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        }
    }

    #[test]
    fn completed_copy_reveals_actual_name_and_skipped_copies_keep_focus() {
        use crate::fold::ops::ConflictPolicy;
        for case in ["normal", "renamed", "skipped", "nested", "hidden", "failed"] {
            let mut cfg = Config::default();
            cfg.ops.conflicts = if case == "skipped" {
                ConflictPolicy::Skip
            } else {
                ConflictPolicy::RenameNew
            };
            let (core, fake) = fake::handle(cfg.core());
            let source = fake.home().join("copy-source");
            let destination = fake.home().join("copy-target");
            std::fs::create_dir(&source).unwrap();
            std::fs::create_dir(&destination).unwrap();
            for i in 0..40 {
                std::fs::write(destination.join(format!("a-{i:02}.txt")), b"existing").unwrap();
            }
            let target_dir = if case == "nested" {
                let dir = destination.join("nested");
                std::fs::create_dir(&dir).unwrap();
                dir
            } else {
                destination.clone()
            };
            let name = if case == "hidden" {
                ".arrived.txt"
            } else {
                "zz-arrived.txt"
            };
            let input = source.join(name);
            if case != "failed" {
                std::fs::write(&input, b"copied payload").unwrap();
            }
            if matches!(case, "renamed" | "skipped") {
                std::fs::write(target_dir.join(name), b"original destination").unwrap();
            }
            let mut app = App::new(
                core,
                cfg,
                fake.home().join("config.toml"),
                None,
                Graphics::disabled(),
            );
            app.core.send(Command::RestoreCommander {
                dirs: [source, destination],
                active: 1,
                enabled: true,
            });
            fake.pump();
            app.tick();
            app.core.send(Command::SetFilter("does-not-match".into()));
            app.core.send(Command::FocusPane(0));
            app.layout.focus_set(ModuleId::Operations);
            app.core.send(Command::QueueDrop {
                kind: OpKind::Copy,
                sources: vec![input],
                dest: target_dir.clone(),
            });
            fake.pump();
            app.tick();
            fake.pump();
            app.tick();
            if matches!(case, "skipped" | "failed") {
                assert_eq!(app.active_pane, 0, "{case}");
                assert_eq!(app.layout.focus(), ModuleId::Operations, "{case}");
            } else {
                let expected = target_dir.join(if case == "renamed" {
                    "zz-arrived (1).txt"
                } else {
                    name
                });
                assert_eq!(std::fs::read(&expected).unwrap(), b"copied payload");
                assert_eq!(app.active_pane, 1, "{case}");
                assert_eq!(app.view.cursor_path, Some(expected), "{case}");
                assert_eq!(app.layout.focus(), ModuleId::Stack, "{case}");
                assert!(app.core.state().active_frame().filter.is_empty());
            }
        }
    }

    fn app() -> (App, fake::Fake, tempfile::TempDir) {
        let cfg = Config::default();
        let (core, fk) = fake::handle(cfg.core());
        let dir = tempfile::tempdir().expect("a temporary directory");
        let cfg_path = dir.path().join("config.toml");
        let app = App::new(core, cfg, cfg_path, None, Graphics::disabled());
        (app, fk, dir)
    }

    #[test]
    fn cell_preview_border_drag_resizes_without_changing_focus_or_starting_file_drag() {
        let (mut app, _fake, _temp) = app();
        let area = Rect::new(0, 0, 100, 50);
        let draw = |app: &mut App| app.draw(area, &mut Buffer::empty(area));
        draw(&mut app);
        let before = app.layout.last.clone().unwrap();
        let preview = before.rect_of(ModuleId::Preview);
        let focus = app.layout.focus();
        app.mouse(mouse(
            MouseEventKind::Down(MouseButton::Left),
            preview.x + 10,
            preview.y,
        ));
        assert!(app.layout.preview_resize.is_some());
        for _ in 0..2 {
            app.mouse(mouse(
                MouseEventKind::Drag(MouseButton::Left),
                0,
                preview.y - 4,
            ));
            draw(&mut app);
            let resized = app.layout.last.as_ref().unwrap().rect_of(ModuleId::Preview);
            assert_eq!(resized.height, preview.height + 4);
            assert_eq!(resized.bottom(), preview.bottom());
        }
        app.mouse(mouse(
            MouseEventKind::Up(MouseButton::Left),
            0,
            preview.y - 4,
        ));
        assert!(app.layout.preview_resize.is_none());
        assert_eq!(app.layout.focus(), focus);
        assert!(!app.dnd.drag_active);
        assert!(app.core.state().queue.is_empty());
        let top = app
            .layout
            .last
            .as_ref()
            .unwrap()
            .rect_of(ModuleId::Preview)
            .y;
        app.mouse(mouse(
            MouseEventKind::Down(MouseButton::Left),
            preview.x + 10,
            top,
        ));
        app.mouse(mouse(MouseEventKind::Drag(MouseButton::Left), 0, 0));
        draw(&mut app);
        assert!(
            app.layout
                .last
                .as_ref()
                .unwrap()
                .rect_of(ModuleId::Stack)
                .height
                >= layout::STACK_MIN_ROWS
        );
        app.key(code(KeyCode::Esc));
        assert!(app.layout.preview_resize.is_none());
        app.mouse(mouse(
            MouseEventKind::Down(MouseButton::Left),
            preview.x + 10,
            app.layout
                .last
                .as_ref()
                .unwrap()
                .rect_of(ModuleId::Preview)
                .y,
        ));
        let smaller = Rect::new(0, 0, 100, 40);
        app.draw(smaller, &mut Buffer::empty(smaller));
        assert!(app.layout.preview_resize.is_none());
    }

    #[test]
    fn leaving_a_raster_preview_invalidates_terminal_image_rows() {
        for document in [false, true] {
            let (mut app, fake, temp) = app();
            let path = temp.path().join("plain.txt");
            std::fs::write(&path, b"plain text after image").unwrap();
            app.core.send(Command::Push(temp.path().to_path_buf()));
            fake.pump();
            app.refresh();
            let source = Arc::new(RgbaImage::new(64, 48));
            app.view.preview = Some(Arc::new(if document {
                let mut pdf = crate::fold::preview::model::Document::new("PDF");
                pdf.image = Some(source);
                Preview::Document(pdf)
            } else {
                Preview::Image {
                    data: source,
                    width: 64,
                    height: 48,
                    format: "png",
                }
            }));
            app.graphics.set_mode(Mode::Kitty);
            let area = Rect::new(0, 0, 100, 30);
            app.draw(area, &mut Buffer::empty(area));
            assert!(!app.picture_ids.is_empty(), "raster must have been painted");
            app.repaint = false;

            app.core.send(Command::Preview(path));
            fake.pump();
            app.refresh();
            assert!(matches!(
                app.view.preview.as_deref(),
                Some(Preview::Text { .. })
            ));
            assert!(app.picture_ids.is_empty());
            assert!(app.repaint, "text must erase the terminal's old image rows");
        }
    }

    #[test]
    fn members_inside_archive_preview_text_image_and_binary_contents() {
        use std::io::Write;
        let (app, fake, temp) = app();
        let archive = temp.path().join("members.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
        for (name, bytes) in [
            ("hello.txt", &b"hello from inside"[..]),
            ("game.RES", &b"\x00\x01Game\xff"[..]),
        ] {
            zip.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.start_file("picture.png", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&std::fs::read(fake.fixture.path("pictures/harbour.png")).unwrap())
            .unwrap();
        zip.finish().unwrap();
        let root = crate::fold::location::Location::Filesystem(archive)
            .enter_archive()
            .unwrap()
            .key();
        app.core.send(Command::Push(root));
        fake.pump();
        let entries = app.core.state().active_listing().unwrap().entries.clone();
        for entry in entries {
            app.core.send(Command::Preview(entry.path.clone()));
            fake.pump();
            let state = app.core.state();
            let (path, preview) = state.preview.as_ref().expect("member preview");
            assert_eq!(path, &entry.path);
            assert!(state.archive_materialized.contains_key(path));
            if entry.display == "hello.txt" {
                assert!(
                    matches!(preview.as_ref(), Preview::Text { head, .. } if head == "hello from inside")
                );
            } else if entry.display == "picture.png" {
                assert!(matches!(
                    preview.as_ref(),
                    Preview::Image {
                        width: 64,
                        height: 48,
                        ..
                    }
                ));
            } else {
                let Preview::Document(document) = preview.as_ref() else {
                    panic!("binary preview");
                };
                assert_eq!(document.kind, "Binary data");
                let crate::fold::preview::model::Content::Pages(pages) = &document.content else {
                    panic!("hex page");
                };
                assert!(pages[0].text.contains("00 01 47 61 6d 65 ff"));
                assert!(document
                    .fields
                    .iter()
                    .any(|f| f.label == "Member" && f.value == "game.RES"));
                assert!(!document.fields.iter().any(|f| f.label == "Modified"));
            }
        }
    }

    #[test]
    fn generic_archive_editor_follows_until_input_and_survives_tab_guards() {
        let (mut app, _fake, temp) = app();
        let file = temp.path().join("working.txt");
        std::fs::write(&file, b"text").unwrap();
        let origin = crate::fold::location::Location::Archive {
            source: crate::fold::location::ArchiveSource {
                file: temp.path().join("archive.zip"),
                nested: vec![],
            },
            directory: PathBuf::new(),
            member: Some(crate::fold::location::Member {
                index: 0,
                name: "working.txt".into(),
            }),
        }
        .key();
        let spawn = || {
            let mut e = Editor::spawn(
                file.clone(),
                (80, 12),
                vec!["sh".into(), "-c".into(), "cat >/dev/null".into()],
            )
            .unwrap();
            e.origin = Some(origin.clone());
            e
        };
        app.layout.preview_open = true;
        app.editor = Some(spawn());
        app.view.cursor_path = Some(file.clone());
        app.follow_preview_editor();
        assert!(
            app.editor.is_none(),
            "Untouched preview follows the new selection"
        );
        let mut e = spawn();
        e.key(KeyEvent::new(
            KeyCode::Char('i'),
            starcore::crossterm::event::KeyModifiers::NONE,
        ))
        .unwrap();
        app.editor = Some(e);
        app.follow_preview_editor();
        assert!(app.editor.is_some(), "Input pins the generic editor");
        let original_tab = app.core.state().tabs.active().id;
        app.change_tab(Command::NewTab { duplicate: false });
        assert!(app.editor.is_none());
        app.act(Action::Quit);
        assert!(!app.quit);
        assert_eq!(app.core.state().tabs.active().id, original_tab);
        assert!(app.editor.is_some());
        app.act(Action::CloseTab);
        assert_eq!(app.core.state().tabs.tabs.len(), 2);
    }

    #[test]
    fn read_only_archive_member_never_starts_configured_editor() {
        let (app, fake, temp) = app();
        let source = temp.path().join("read-only.tar");
        let file = temp.path().join("settings.cfg");
        std::fs::write(&file, b"setting=true\n").unwrap();
        crate::fold::archive::service::request(
            starfold_archive_protocol::Request::Create {
                format: starfold_archive_protocol::Format::Tar,
                output: source.clone(),
                options: Default::default(),
                items: vec![starfold_archive_protocol::Item {
                    from: file,
                    to: Some("settings.cfg".into()),
                    kind: starfold_archive_protocol::ItemKind::File(13),
                }],
            },
            &crate::fold::ops::progress::Progress::new(0),
            None,
        )
        .unwrap();
        let root = crate::fold::location::Location::Filesystem(source)
            .enter_archive()
            .unwrap()
            .key();
        app.core.send(Command::Push(root));
        fake.pump();
        let member = app.core.state().active_listing().unwrap().entries[0]
            .path
            .clone();
        app.core.send(Command::Preview(member.clone()));
        fake.pump();
        let state = app.core.state();
        assert!(!state.archive_editable.contains(&member));
        let Preview::Document(document) = state.preview.as_ref().unwrap().1.as_ref() else {
            panic!("readonly document");
        };
        assert!(document.extension.is_none());
        assert!(document.notice.as_ref().unwrap().contains("Extract"));
        let crate::fold::preview::model::Content::Pages(pages) = &document.content else {
            panic!("text page");
        };
        assert_eq!(pages[0].text, "setting=true");
    }

    #[test]
    fn renamed_archive_opens_by_content_without_audio_interception() {
        use std::io::Write;
        let (mut app, fake, temp) = app();
        let file = temp.path().join("archive.data");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&file).unwrap());
        zip.start_file("note.cfg", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"option=yes").unwrap();
        zip.finish().unwrap();
        app.core.send(Command::Push(temp.path().into()));
        fake.pump();
        app.refresh();
        app.activate_entry();
        fake.pump();
        app.refresh();
        assert!(crate::fold::location::is_archive(
            &app.core.state().active_frame().dir
        ));
        assert_eq!(app.core.state().cursor_entry().unwrap().display, "note.cfg");
        assert!(app.audio_path.is_none());
    }

    #[test]
    fn focused_archive_preview_opens_from_enter_and_browse_click() {
        use std::io::Write;
        for pointer in [false, true] {
            let (mut app, fake, temp) = app();
            let file = temp.path().join("book.zip");
            let mut zip = zip::ZipWriter::new(std::fs::File::create(&file).unwrap());
            zip.start_file("hello.txt", zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(b"hello").unwrap();
            zip.finish().unwrap();
            app.core.send(Command::Push(temp.path().into()));
            fake.pump();
            // The fake controller cannot spawn main's private preview worker.
            // Read the real provider directly, then supply its presentation.
            let document = crate::fold::preview::providers::build(
                &file,
                b"PK\x03\x04",
                1,
                &app.cfg.core().preview,
            )
            .unwrap();
            {
                let mut state = fake.state_mut();
                state.preview = Some((file, Arc::new(Preview::Document(document))));
                state.version += 1;
            }
            app.refresh();
            app.layout.preview_open = true;
            app.layout.focus_set(ModuleId::Preview);
            assert!(app.archive_preview_available());
            let area = Rect::new(0, 0, 100, 40);
            let mut buffer = Buffer::empty(area);
            app.draw(area, &mut buffer);
            assert!(dump(&buffer, area).contains("Browse"));
            if pointer {
                let rect = app.layout.last.as_ref().unwrap().rect_of(ModuleId::Preview);
                let (_, slot) = header::slots(rect, &app.panel_words(ModuleId::Preview))
                    .into_iter()
                    .find(|(word, _)| *word == panels::Word::BrowseArchive)
                    .unwrap();
                app.mouse(mouse(
                    MouseEventKind::Down(MouseButton::Left),
                    slot.x,
                    slot.y,
                ));
            } else {
                app.key(code(KeyCode::Enter));
            }
            assert!(crate::fold::location::is_archive(
                &app.core.state().active_frame().dir
            ));
            assert_eq!(app.layout.focus(), ModuleId::Stack);
            fake.pump();
            app.refresh();
            assert_eq!(
                app.core.state().cursor_entry().unwrap().display,
                "hello.txt"
            );
        }
    }
    #[test]
    fn archive_activation_enters_browser_before_audio_capabilities_arrive() {
        use std::io::Write;
        let (mut app, fake, temp) = app();
        let file = temp.path().join("book.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&file).unwrap());
        zip.start_file("hello.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"hello").unwrap();
        zip.finish().unwrap();
        app.core.send(Command::Push(temp.path().into()));
        fake.pump();
        app.refresh();
        assert_eq!(app.audio.supports(&file), None);
        app.activate_entry();
        assert!(crate::fold::location::is_archive(
            &app.core.state().active_frame().dir
        ));
        assert_eq!(app.audio_generation, 0);
        fake.pump();
        app.refresh();
        assert_eq!(
            app.core.state().cursor_entry().unwrap().display,
            "hello.txt"
        );
    }
    #[test]
    fn archive_delete_keeps_original_and_quit_waits_for_save() {
        use std::io::Write;
        let (mut app, fake, temp) = app();
        fake.pump();
        let file = temp.path().join("book.zip");
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&file).unwrap());
        for name in ["one.txt", "two.txt"] {
            writer
                .start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(b"hello").unwrap();
        }
        writer.finish().unwrap();
        let original = std::fs::read(&file).unwrap();
        let root = crate::fold::location::Location::Filesystem(file.clone())
            .enter_archive()
            .unwrap()
            .key();
        app.core.send(Command::Push(root.clone()));
        fake.pump();
        app.refresh();
        let selected = app.core.state().cursor_entry().unwrap().path.clone();
        app.request_delete(vec![selected], true);
        assert!(
            matches!(app.overlays.current(),Some(Overlay::Confirm(c)) if c.title=="remove from ZIP")
        );
        app.key(key('y'));
        fake.pump();
        app.refresh();
        assert_eq!(std::fs::read(&file).unwrap(), original);
        assert!(app.core.state().listings[&root].archive_changes > 0);
        app.act(Action::Quit);
        assert!(!app.quit);
        assert!(matches!(app.overlays.current(), Some(Overlay::Unsaved(_))));
        app.key(key('s'));
        assert!(!app.quit);
        fake.pump();
        let area = Rect::new(0, 0, 100, 30);
        app.refresh();
        app.draw(area, &mut Buffer::empty(area));
        assert!(app.quit);
        let archive = zip::ZipArchive::new(std::fs::File::open(file).unwrap()).unwrap();
        assert_eq!(archive.len(), 1);
    }

    #[cfg(feature = "terminal-graphics")]
    #[test]
    fn gif_playback_falls_back_for_older_graphical_frontends() {
        let (mut app, _, _dir) = app();
        app.enable_graphical();
        assert!(!app.native_animation_playback());
        app.graphical.as_mut().unwrap().animated_images = true;
        assert!(app.native_animation_playback());
        app.graphical.as_mut().unwrap().cell_mode = true;
        assert!(!app.native_animation_playback());
    }

    #[test]
    fn gif_preview_tick_advances_cell_image_and_keeps_scaling() {
        let (mut app, _, _dir) = app();
        let delay = Duration::from_millis(100);
        let sequence = Arc::new(starcore::anim::FrameSequence {
            frames: vec![
                starcore::anim::Frame {
                    img: Arc::new(RgbaImage::from_pixel(
                        2,
                        2,
                        starcore::image::Rgba([255, 0, 0, 255]),
                    )),
                    delay,
                },
                starcore::anim::Frame {
                    img: Arc::new(RgbaImage::from_pixel(
                        2,
                        2,
                        starcore::image::Rgba([0, 255, 0, 255]),
                    )),
                    delay,
                },
            ],
            total: delay * 2,
            id: 0,
            plays: 0,
            truncated: false,
        });
        let frames = sequence
            .frames
            .iter()
            .map(|f| {
                Ok(starcore::image::Frame::from_parts(
                    (*f.img).clone(),
                    0,
                    0,
                    starcore::image::Delay::from_numer_denom_ms(f.delay.as_millis() as u32, 1),
                ))
            })
            .collect::<Vec<_>>();
        let sequence = Arc::new(
            starcore::animation::Animation::collect(
                starcore::image::Frames::new(Box::new(frames.into_iter())),
                0,
                64_000_000,
                || false,
            )
            .unwrap(),
        );
        app.layout.preview_open = true;
        app.cfg.preview.image_scale = crate::config::Scale::Pixels;
        app.preview_animation = Some((
            Arc::clone(&sequence),
            Instant::now() - Duration::from_millis(110),
            0,
        ));
        app.advance_preview_animation();
        let Some(Preview::Image { data, format, .. }) = app.view.preview.as_deref() else {
            panic!("image frame missing")
        };
        assert!(Arc::ptr_eq(data, &sequence.frame(1).unwrap()));
        assert_eq!(*format, "gif");
        assert!(matches!(
            app.cfg.preview.image_scale,
            crate::config::Scale::Pixels
        ));
        app.layout.preview_open = false;
        app.preview_animation.as_mut().unwrap().1 = Instant::now();
        app.advance_preview_animation();
        assert_eq!(
            app.preview_animation.as_ref().unwrap().2,
            1,
            "hidden preview does not animate"
        );
    }

    #[test]
    fn operation_row_keeps_a_space_failure_visible() {
        let mut queue = crate::fold::ops::Queue::new();
        let id = queue.enqueue(
            OpKind::Copy,
            vec!["/source/movie.mkv".into()],
            Some("/target".into()),
            crate::fold::ops::ConflictPolicy::Ask,
        );
        let op = queue.get_mut(id).unwrap();
        op.status = OpStatus::Failed;
        op.failure = Some("not enough space: need 20.0 GB, 7.0 GB free".into());
        let row = build_op_row(op, Path::new("/home"), false);
        assert_eq!(
            row.status,
            "failed: not enough space: need 20.0 GB, 7.0 GB free"
        );
    }

    #[test]
    fn operation_row_names_the_item_and_reason_for_a_partial_delete() {
        let mut queue = crate::fold::ops::Queue::new();
        let id = queue.enqueue(
            OpKind::Delete(DeleteHow::Permanent),
            vec!["/home/gone".into(), "/home/still-here".into()],
            None,
            crate::fold::ops::ConflictPolicy::Ask,
        );
        let op = queue.get_mut(id).unwrap();
        op.status = OpStatus::Failed;
        op.failed = vec![(
            "/home/still-here".into(),
            "/home/still-here: Permission denied (os error 13)".into(),
        )];
        op.failure = Some(op.failed[0].1.clone());

        let row = build_op_row(op, Path::new("/home"), false);
        assert_eq!(row.title, "DELETE 2 items: ~/still-here");
        assert_eq!(row.status, "1/2 failed: Permission denied (os error 13)");
    }

    #[test]
    fn operations_report_keeps_full_paths_and_all_failures() {
        let mut queue = crate::fold::ops::Queue::new();
        assert!(operations_report(&queue, Path::new("/home/bstar")).is_none());
        let id = queue.enqueue(
            OpKind::Delete(DeleteHow::Permanent),
            vec!["/media/archive/one".into(), "/media/archive/two".into()],
            None,
            crate::fold::ops::ConflictPolicy::Ask,
        );
        let op = queue.get_mut(id).unwrap();
        op.status = OpStatus::Failed;
        op.failure = Some("Permission denied".into());
        op.failed = vec![
            ("/media/archive/one".into(), "one: Permission denied".into()),
            ("/media/archive/two".into(), "two: Permission denied".into()),
        ];

        let report = operations_report(&queue, Path::new("/home/bstar")).unwrap();
        assert!(report.contains("DELETE 2 items — 2/2 failed"));
        assert!(report.contains("source: /media/archive/one"));
        assert!(report.contains("source: /media/archive/two"));
        assert!(report.contains("failed: /media/archive/one — one: Permission denied"));
        assert!(report.contains("failed: /media/archive/two — two: Permission denied"));
    }

    #[test]
    fn recursive_search_results_mark_and_restore_the_original_cursor() {
        let (mut app, fake, _dir) = app();
        fake.pump();
        app.tick();
        let original_dir = app.view.active_dir.clone();
        let original_cursor = app.view.cursor_path.clone();
        app.key(code(KeyCode::F(3)));
        assert!(matches!(app.overlays.current(), Some(Overlay::Search(_))));
        for area in [Rect::new(0, 0, 100, 30), Rect::new(0, 0, 60, 21)] {
            let mut buf = Buffer::empty(area);
            app.draw(area, &mut buf);
            assert!(dump(&buf, area).to_lowercase().contains("search filenames"));
        }
        for ch in "README".chars() {
            app.key(key(ch));
        }
        app.key(code(KeyCode::Enter));
        assert!(app.core.state().search.is_some());
        fake.pump();
        app.tick();
        assert!(app.view.search_active);
        assert_eq!(app.view.rows.len(), 1);
        assert_eq!(
            app.view.cursor_path,
            Some(fake.fixture.path("projects/starwire/README.md"))
        );
        for area in [Rect::new(0, 0, 100, 30), Rect::new(0, 0, 60, 21)] {
            let mut buf = Buffer::empty(area);
            app.draw(area, &mut buf);
            let frame = dump(&buf, area);
            assert!(frame.contains("SEARCH"));
            assert!(frame.contains("starwire/README.md"));
        }
        app.key(key(' '));
        assert!(app
            .core
            .state()
            .selection
            .is_marked(&fake.fixture.path("projects/starwire/README.md")));
        app.key(key('c'));
        let Some(Overlay::Context(menu)) = app.overlays.current() else {
            panic!("search result should have file actions")
        };
        assert_eq!(
            menu.target.clicked,
            fake.fixture.path("projects/starwire/README.md")
        );
        app.key(code(KeyCode::Esc));
        app.key(key('d'));
        app.key(key('d'));
        app.key(key('y'));
        assert_eq!(
            app.core.state().queue.iter().next().unwrap().expected.len(),
            1
        );
        app.key(key('h'));
        app.tick();
        assert!(!app.view.search_active);
        assert_eq!(app.view.active_dir, original_dir);
        assert_eq!(app.view.cursor_path, original_cursor);
        app.key(key('d'));
        app.key(key('d'));
        app.key(key('y'));
        assert_eq!(
            app.core.state().queue.iter().nth(1).unwrap().expected.len(),
            1
        );
    }

    #[test]
    fn commander_search_restores_both_panes() {
        let (mut app, fake, _dir) = app();
        fake.pump();
        app.key(key('v'));
        app.tick();
        let before: Vec<_> = app.panes.iter().map(|pane| pane.dir.clone()).collect();
        let active = app.active_pane;
        app.key(code(KeyCode::F(3)));
        for ch in "README".chars() {
            app.key(key(ch));
        }
        app.key(code(KeyCode::Enter));
        fake.pump();
        app.tick();
        assert!(app.view.search_active);
        assert!(!app.commander);
        app.key(key('h'));
        app.tick();
        assert!(app.commander);
        assert_eq!(app.active_pane, active);
        assert_eq!(
            app.panes
                .iter()
                .map(|pane| pane.dir.clone())
                .collect::<Vec<_>>(),
            before
        );
    }

    #[test]
    fn commander_storage_bars_follow_each_panes_directory() {
        let (mut app, fake, _dir) = app();
        app.key(key('v'));
        fake.pump();
        let left = fake.home().to_path_buf();
        let right = fake.fixture.path("projects");
        app.core.send(Command::FocusPane(1));
        app.core.send(Command::Push(right.clone()));
        fake.pump();
        {
            let mut state = fake.state_mut();
            Arc::make_mut(state.listings.get_mut(&left).unwrap()).space =
                Some((500_000_000_000, 100_000_000_000));
            Arc::make_mut(state.listings.get_mut(&right).unwrap()).space =
                Some((1_000_000_000_000, 800_000_000_000));
            state.version += 1;
        }
        app.tick();
        assert_eq!(
            app.pane_view(0).space,
            Some((500_000_000_000, 100_000_000_000))
        );
        assert_eq!(
            app.pane_view(1).space,
            Some((1_000_000_000_000, 800_000_000_000))
        );
    }

    #[test]
    fn hidden_toggle_reruns_an_open_search() {
        let (mut app, fake, _dir) = app();
        fake.pump();
        app.key(code(KeyCode::F(3)));
        for ch in "gitignore".chars() {
            app.key(key(ch));
        }
        app.key(code(KeyCode::Enter));
        fake.pump();
        app.tick();
        assert!(app.view.rows.is_empty());
        app.key(key('n'));
        fake.pump();
        app.tick();
        assert_eq!(app.view.rows.len(), 1);
        assert_eq!(
            app.view.cursor_path,
            Some(fake.fixture.path("projects/starwire/.gitignore"))
        );
    }

    #[test]
    fn escape_cancels_a_search_then_closes_results() {
        let (mut app, fake, _dir) = app();
        fake.pump();
        app.key(code(KeyCode::F(3)));
        app.key(key('x'));
        app.key(code(KeyCode::Enter));
        app.key(code(KeyCode::Esc));
        assert!(app
            .core
            .state()
            .search
            .as_ref()
            .unwrap()
            .progress
            .cancel
            .load(std::sync::atomic::Ordering::Relaxed));
        fake.pump();
        app.tick();
        assert_eq!(
            app.core.state().search.as_ref().unwrap().status,
            crate::fold::search::Status::Cancelled
        );
        app.key(code(KeyCode::Esc));
        app.tick();
        assert!(!app.view.search_active);
    }

    fn dump(buf: &Buffer, area: Rect) -> String {
        (0..area.height)
            .map(|y| {
                (0..area.width)
                    .map(|x| buf[(x, y)].symbol().to_string())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn header_letter_color(app: &mut App, module: ModuleId, word: panels::Word) -> Color {
        let area = Rect::new(0, 0, 100, 30);
        let mut buf = Buffer::empty(area);
        app.draw(area, &mut buf);
        let rect = app.layout.last.as_ref().unwrap().rect_of(module);
        let words = if module == ModuleId::Operations {
            panels::operations::header_words(
                app.core.state().queue.is_paused(),
                app.running_op_id().is_some(),
                app.layout.focus() == ModuleId::Operations,
            )
        } else {
            app.panel_words(module)
        };
        let (_, slot) = header::slots(rect, &words)
            .into_iter()
            .find(|(w, _)| *w == word)
            .expect("header word is visible");
        let (_, offset) = word.mnemonic().expect("header word has a key");
        buf[(slot.x + offset, slot.y)].fg
    }

    #[test]
    fn heading_actions_and_c_open_a_centered_modal() {
        let (mut app, fk, _dir) = app();
        fk.pump();
        app.tick();
        for width in [100, 60] {
            let area = Rect::new(0, 0, width, 30);
            app.draw(area, &mut Buffer::empty(area));
            let regions = app.layout.last.as_ref().unwrap();
            let stack = regions.rect_of(ModuleId::Stack);
            let overlay_area = regions.area;
            let (_, slot) = header::slots(stack, &panels::words(ModuleId::Stack))
                .into_iter()
                .find(|(word, _)| *word == panels::Word::Actions)
                .expect("actions is visible in the stack heading");
            app.mouse(mouse(
                MouseEventKind::Down(MouseButton::Left),
                slot.x,
                slot.y,
            ));
            let Some(Overlay::Context(menu)) = app.overlays.current() else {
                panic!("expected file actions modal")
            };
            assert_eq!(menu.target.clicked, app.view.cursor_path.clone().unwrap());
            assert!(menu
                .actions
                .contains(&overlays::context::Action::CreateFile));
            assert!(menu.actions.contains(&overlays::context::Action::Delete));
            assert_eq!(
                menu.rect(overlay_area).x,
                overlay_area.x + (width - menu.rect(overlay_area).width) / 2
            );
            app.key(code(KeyCode::Esc));
        }
        app.key(key('c'));
        assert!(matches!(app.overlays.current(), Some(Overlay::Context(_))));
        app.key(code(KeyCode::Esc));
        assert_eq!(panels::Word::Actions.mnemonic(), Some(('c', 1)));
        assert_eq!(
            keymap::module(keymap::Module::Stack, key('c')),
            Some(Action::FileActions)
        );
        assert_eq!(
            keymap::module(keymap::Module::Preview, key('c')),
            Some(Action::TogglePreview)
        );
        assert_eq!(
            keymap::module(keymap::Module::Operations, key('c')),
            Some(Action::ClearQueue)
        );
        assert_eq!(keymap::module(keymap::Module::Stack, key('N')), None);
        assert_eq!(
            keymap::module(keymap::Module::Stack, code(KeyCode::F(7))),
            None
        );
    }

    #[test]
    fn operations_copy_header_click_reaches_the_copy_action() {
        let (mut app, fk, _dir) = app();
        fk.pump();
        app.layout.focus_set(ModuleId::Operations);
        let area = Rect::new(0, 0, 100, 30);
        app.draw(area, &mut Buffer::empty(area));
        let rect = app
            .layout
            .last
            .as_ref()
            .unwrap()
            .rect_of(ModuleId::Operations);
        let words = panels::operations::header_words(false, false, true);
        let (_, slot) = header::slots(rect, &words)
            .into_iter()
            .find(|(word, _)| *word == panels::Word::Copy)
            .unwrap();
        app.mouse(mouse(
            MouseEventKind::Down(MouseButton::Left),
            slot.x,
            slot.y,
        ));
        assert_eq!(app.note.as_ref().unwrap().0, "no operations to copy");
    }

    #[test]
    fn heading_actions_use_the_clicked_commander_pane() {
        let (mut app, fk, _dir) = app();
        fk.pump();
        app.key(key('v'));
        app.focus_pane(1);
        let empty = fk.fixture.path("empty");
        app.core.send(Command::Push(empty.clone()));
        fk.pump();
        app.tick();
        app.focus_pane(0);

        let area = Rect::new(0, 0, 60, 21);
        app.draw(area, &mut Buffer::empty(area));
        let stack = app.layout.last.as_ref().unwrap().rect_of(ModuleId::Stack);
        let right = pane_rect(stack, 1);
        let (_, slot) = header::slots(right, &panels::words(ModuleId::Stack))
            .into_iter()
            .find(|(word, _)| *word == panels::Word::Actions)
            .expect("actions is visible in a narrow commander pane");
        app.mouse(mouse(
            MouseEventKind::Down(MouseButton::Left),
            slot.x,
            slot.y,
        ));
        assert_eq!(app.active_pane, 1);
        let Some(Overlay::Context(menu)) = app.overlays.current() else {
            panic!("expected directory actions modal")
        };
        assert_eq!(menu.target.create_dir, empty);
        assert_eq!(
            menu.actions,
            vec![
                overlays::context::Action::CopyCurrentPath,
                overlays::context::Action::CreateFile,
                overlays::context::Action::CreateDirectory,
                overlays::context::Action::Tabs,
            ]
        );
    }

    #[test]
    fn copy_to_clipboard_offers_the_menu_files_but_not_archive_members() {
        let (mut app, fk, _dir) = app();
        let file = fk.home().join("blob.bin");
        let target = |sources: Vec<PathBuf>| overlays::context::Target {
            clicked: sources[0].clone(),
            directory: false,
            sources,
            destination: fk.home().to_path_buf(),
            create_dir: fk.home().to_path_buf(),
            editable: false,
            archive_writable: None,
        };
        crate::ui::clipboard::COPIED_FILES.with(|c| c.borrow_mut().clear());
        app.context_action(
            target(vec![file.clone()]),
            overlays::context::Action::CopyToClipboard,
        );
        assert_eq!(
            crate::ui::clipboard::COPIED_FILES.with(|c| c.borrow().clone()),
            vec![vec![file.clone()]]
        );
        assert!(app
            .note
            .as_ref()
            .is_some_and(|(n, ..)| n == "1 item copied to clipboard"));

        let member = crate::fold::location::Location::from_key(&fk.home().join("a.zip"))
            .and_then(|l| l.enter_archive())
            .unwrap()
            .key();
        app.context_action(
            target(vec![member]),
            overlays::context::Action::CopyToClipboard,
        );
        assert_eq!(
            crate::ui::clipboard::COPIED_FILES.with(|c| c.borrow().len()),
            1
        );
        assert!(app
            .note
            .as_ref()
            .is_some_and(|(n, ..)| n.starts_with("could not copy to clipboard")));
    }

    #[test]
    fn context_menu_hover_and_outside_click_do_not_act_on_the_files_below() {
        let (mut app, fk, _dir) = app();
        fk.pump();
        app.tick();
        let area = Rect::new(0, 0, 100, 30);
        app.draw(area, &mut Buffer::empty(area));
        app.open_file_menu(3, 3);
        let original = app.core.state().cursor_entry().unwrap().path.clone();
        let Some(Overlay::Context(menu)) = app.overlays.current() else {
            panic!("expected context popup")
        };
        let r = menu.rect(area);
        let mut before = Buffer::empty(area);
        app.draw(area, &mut before);
        app.repaint = false;
        app.mouse(mouse(MouseEventKind::Moved, r.x + 3, r.y + 2));
        assert!(!app.repaint);
        assert_eq!(app.core.state().cursor_entry().unwrap().path, original);
        let mut after = Buffer::empty(area);
        app.draw(area, &mut after);
        assert_ne!(before, after);
        app.mouse(mouse(MouseEventKind::Down(MouseButton::Left), 90, 7));
        assert!(!app.overlays.is_open());
        assert_eq!(app.core.state().cursor_entry().unwrap().path, original);
    }
    #[test]
    fn control_click_opens_actions_when_physical_right_click_is_disabled() {
        let (mut app, fk, _dir) = app();
        app.cfg.ui.right_click = false;
        fk.pump();
        app.tick();
        let area = Rect::new(0, 0, 100, 30);
        app.draw(area, &mut Buffer::empty(area));
        let stack = app.layout.last.as_ref().unwrap().rect_of(ModuleId::Stack);
        let list = panels::stack::split(
            header::body(stack),
            app.view.crumbs.len(),
            app.layout.fold_rows,
        )
        .list;
        let x = list.x + 2;
        let y = list.y;

        app.mouse(mouse(MouseEventKind::Down(MouseButton::Right), x, y));
        assert!(!app.overlays.is_open());

        let mut control = mouse(MouseEventKind::Down(MouseButton::Left), x, y);
        control.modifiers = KeyModifiers::CONTROL;
        app.mouse(control);
        assert!(matches!(app.overlays.current(), Some(Overlay::Context(_))));
        app.key(code(KeyCode::Esc));

        control.row = list.y + app.view.rows.len() as u16 + 1;
        app.mouse(control);
        let Some(Overlay::Context(menu)) = app.overlays.current() else {
            panic!("expected actions for the current directory")
        };
        assert_eq!(
            menu.actions,
            vec![
                overlays::context::Action::CopyCurrentPath,
                overlays::context::Action::CreateFile,
                overlays::context::Action::CreateDirectory,
                overlays::context::Action::Tabs,
            ]
        );
        app.key(code(KeyCode::Esc));

        app.cfg.ui.right_click = true;
        app.mouse(mouse(MouseEventKind::Down(MouseButton::Right), x, y));
        assert!(matches!(app.overlays.current(), Some(Overlay::Context(_))));
    }

    #[test]
    fn header_letters_follow_focus_and_filter_typing() {
        let (mut app, fk, _dir) = app();
        fk.pump();
        app.tick();
        let bright = panels::rgb(
            app.theme
                .panel_bg
                .best_contrast_against(&[starcore::theme::WHITE, starcore::theme::BLACK]),
        );
        let dim = panels::rgb(app.theme.dim);
        assert_eq!(
            header_letter_color(&mut app, ModuleId::Stack, panels::Word::Hidden),
            bright
        );
        assert_eq!(
            header_letter_color(&mut app, ModuleId::Preview, panels::Word::Close),
            dim
        );

        app.key(key('f'));
        assert!(app.filter.is_some());
        assert_eq!(
            header_letter_color(&mut app, ModuleId::Stack, panels::Word::Hidden),
            dim
        );
        let shown = app.view.show_hidden;
        app.key(key('n'));
        assert_eq!(app.filter.as_ref().unwrap().text(), "n");
        assert_eq!(app.view.show_hidden, shown);
        app.key(code(KeyCode::Enter));

        app.layout.focus_set(ModuleId::Preview);
        assert_eq!(
            header_letter_color(&mut app, ModuleId::Preview, panels::Word::Close),
            bright
        );
        app.layout.focus_set(ModuleId::Operations);
        assert_eq!(
            header_letter_color(&mut app, ModuleId::Preview, panels::Word::Close),
            dim
        );
    }

    fn row_index(app: &App, name: &str) -> usize {
        app.view
            .rows
            .position(name)
            .unwrap_or_else(|| panic!("{name} is not listed: {:?}", app.view.rows))
    }

    /// A fresh directory under the fixture's home, with more files in it
    /// than a 60x21 frame's stack listing has rows for -- see
    /// `dragging_the_stack_scrollbar_scrolls_and_keeps_the_cursor_in_view`'s
    /// own comment for the arithmetic that makes that true.
    fn many_files(fk: &fake::Fake, n: usize) -> std::path::PathBuf {
        let dir = fk.home().join("many");
        std::fs::create_dir(&dir).expect("a fresh directory");
        for i in 0..n {
            std::fs::write(dir.join(format!("file{i:02}.txt")), b"x").expect("a small file");
        }
        dir
    }

    /// `App::new` over the fake core draws a whole frame -- the heading, a
    /// fixture name and the help hint -- without panicking.
    #[test]
    fn app_new_draws_a_frame_with_the_heading_a_fixture_name_and_the_help_hint() {
        let (mut app, _fk, _dir) = app();
        let area = Rect::new(0, 0, 100, 30);
        let mut buf = Buffer::empty(area);
        app.draw(area, &mut buf);
        let text = dump(&buf, area);
        assert!(text.contains("S T A R / F O L D"), "{text}");
        assert!(text.contains("projects/"), "{text}");
        assert!(text.contains("? help"), "{text}");
    }

    #[test]
    fn pressing_j_moves_the_cursor_down_one_row() {
        let (mut app, fk, _dir) = app();
        let before = app.view.cursor;
        app.key(key('j'));
        fk.pump();
        app.tick();
        assert_eq!(app.view.cursor, before + 1);
    }

    #[test]
    fn commander_tabbing_cycles_both_panes_and_preview_in_both_directions() {
        let (mut app, fake, _) = app();
        app.key(key('v'));
        fake.pump();
        app.tick();
        assert!(app.commander);
        for (module, pane) in [
            (ModuleId::Preview, 0),
            (ModuleId::Stack, 1),
            (ModuleId::Stack, 0),
        ] {
            app.key(code(KeyCode::Tab));
            app.tick();
            assert_eq!((app.layout.focus(), app.active_pane), (module, pane));
        }
        for (module, pane) in [
            (ModuleId::Stack, 1),
            (ModuleId::Preview, 1),
            (ModuleId::Stack, 0),
        ] {
            app.key(code(KeyCode::BackTab));
            app.tick();
            assert_eq!((app.layout.focus(), app.active_pane), (module, pane));
        }
    }

    #[test]
    fn commander_focus_preserves_preview_until_deliberate_navigation() {
        let (mut app, fake, _) = app();
        let left = fake.home().join("left-preview");
        let right = fake.home().join("right-preview");
        std::fs::create_dir(&left).unwrap();
        std::fs::create_dir(&right).unwrap();
        let source = left.join("source.txt");
        std::fs::write(&source, "left preview\n").unwrap();
        std::fs::write(right.join("a.txt"), "right first\n").unwrap();
        std::fs::write(right.join("b.txt"), "right second\n").unwrap();
        app.core.send(Command::RestoreCommander {
            dirs: [left, right.clone()],
            active: 0,
            enabled: true,
        });
        fake.pump();
        app.tick();
        fake.pump();
        app.tick();
        let generation = app.core.state().preview_generation;
        assert_eq!(app.core.state().preview.as_ref().unwrap().0, source);
        app.key(code(KeyCode::Tab));
        app.tick();
        assert_eq!(app.layout.focus(), ModuleId::Preview);
        assert_eq!(app.active_pane, 0);
        assert_eq!(app.core.state().preview_generation, generation);
        assert_eq!(app.core.state().preview.as_ref().unwrap().0, source);
        app.key(code(KeyCode::BackTab));
        app.tick();
        assert_eq!(app.layout.focus(), ModuleId::Stack);
        assert_eq!(app.active_pane, 0);
        app.key(code(KeyCode::BackTab));
        fake.pump();
        app.tick();
        assert_eq!(app.active_pane, 1);
        assert_eq!(app.core.state().preview_generation, generation);
        assert_eq!(app.core.state().preview.as_ref().unwrap().0, source);
        app.key(code(KeyCode::BackTab));
        app.tick();
        assert_eq!(app.layout.focus(), ModuleId::Preview);
        assert_eq!(app.core.state().preview.as_ref().unwrap().0, source);
        app.key(code(KeyCode::Tab));
        app.key(key('j'));
        app.tick();
        fake.pump();
        app.tick();
        assert_eq!(
            app.core.state().preview.as_ref().unwrap().0,
            right.join("b.txt")
        );
        app.key(code(KeyCode::F(7)));
        assert_eq!(app.layout.focus(), ModuleId::Preview);
    }

    #[test]
    fn commander_focus_keeps_inflight_preview_when_other_pane_finishes_listing() {
        let (mut app, fake, _) = app();
        let source = fake.fixture.path("projects/starwire/src/main.rs");
        app.core.send(Command::RestoreCommander {
            dirs: [
                fake.fixture.path("projects/starwire/src"),
                fake.fixture.path("projects/starwire"),
            ],
            active: 0,
            enabled: true,
        });
        app.core.send(Command::Preview(source.clone()));
        app.last_preview_for = Some(source.clone());
        app.refresh();
        let generation = app.core.state().preview_generation;
        app.key(code(KeyCode::BackTab));
        // Both the preview and the new pane's nonempty listing complete later.
        fake.pump();
        app.tick();
        assert!(!app.panes[1].rows.is_empty());
        assert_eq!(app.core.state().preview_generation, generation);
        assert_eq!(app.core.state().preview.as_ref().unwrap().0, source);
        app.key(code(KeyCode::BackTab));
        app.tick();
        assert_eq!(app.layout.focus(), ModuleId::Preview);
        assert_eq!(app.core.state().preview.as_ref().unwrap().0, source);
    }

    #[test]
    fn cells_studio_routes_clicks_and_recovers_after_a_small_terminal() {
        let (mut app, fake, _dir) = app();
        std::fs::write(fake.home().join("example.txt"), "example").unwrap();
        app.core.send(Command::Reload);
        fake.pump();
        app.key(key('v'));
        app.tick();
        app.key(key('V'));
        for width in [140, 80, 140] {
            let area = Rect::new(0, 0, width, 48);
            app.draw(area, &mut Buffer::empty(area));
            let r = app.layout.last.as_ref().unwrap().clone();
            let preview = r.rect_of(ModuleId::Preview);
            assert!(preview.y >= r.pane(0).bottom());
            assert_eq!(preview.x, r.pane(0).x);
            assert_eq!(preview.right(), r.pane(1).right());
            assert_eq!(r.studio, width == 140);
            assert!(app.layout.studio);
            if r.studio {
                assert_eq!(r.pane(0).y, r.pane(1).y);
                assert!(r.pane(0).right() <= r.pane(1).x);
                for i in [1, 0] {
                    let list = panels::stack::split(header::body(r.pane(i)), 0, 0).list;
                    app.mouse(mouse(MouseEventKind::Down(MouseButton::Left), list.x + 4, list.y));
                    app.mouse(mouse(MouseEventKind::Up(MouseButton::Left), list.x + 4, list.y));
                    app.tick();
                    assert_eq!(app.active_pane, i);
                }
            }
        }
        app.key(key('V'));
        assert!(!app.layout.studio);
    }

    #[test]
    fn commander_scroll_and_mouse_focus_are_independent() {
        let (mut app, fk, _dir) = app();
        for i in 0..60 {
            std::fs::write(fk.home().join(format!("file-{i:02}")), b"content").unwrap();
        }
        app.core.send(Command::Reload);
        fk.pump();
        app.key(key('v'));
        app.tick();
        let area = Rect::new(0, 0, 100, 30);
        let mut buf = Buffer::empty(area);
        app.draw(area, &mut buf);
        app.key(code(KeyCode::End));
        app.tick();
        let left_key = app.panes[0].key;
        let left_scroll = app.scroll[&left_key];
        assert!(left_scroll > 0);
        app.key(code(KeyCode::BackTab));
        app.tick();
        assert_eq!(app.active_pane, 1);
        assert_eq!(app.panes[1].cursor, 0);
        assert_eq!(app.scroll[&app.panes[1].key], 0);
        assert_eq!(app.scroll[&left_key], left_scroll);
        app.draw(area, &mut buf);
        let left = pane_rect(
            app.layout.last.as_ref().unwrap().rect_of(ModuleId::Stack),
            0,
        );
        let list = panels::stack::split(header::body(left), 0, 0).list;
        let mut context_click = mouse(MouseEventKind::Down(MouseButton::Left), list.x + 4, list.y);
        context_click.modifiers = KeyModifiers::CONTROL;
        app.mouse(context_click);
        app.tick();
        assert_eq!(app.active_pane, 0);
        assert_eq!(fk.state().selection.len(), 0);
        assert!(matches!(app.overlays.current(), Some(Overlay::Context(_))));
        // Mark/unmark is now an explicit menu action.
        app.key(code(KeyCode::Down));
        app.key(code(KeyCode::Down));
        app.key(code(KeyCode::Down));
        app.key(code(KeyCode::Enter));
        assert_eq!(fk.state().selection.len(), 1);
        assert!(fk.state().selection_for_stack(2).is_empty());
    }

    #[test]
    fn bookmark_shortcut_preserves_existing_name_and_places_opens_active_pane() {
        let (mut app, fk, dir) = app();
        fk.pump();
        let path = fk.home().to_path_buf();
        app.core.send(Command::SaveBookmark {
            path: path.clone(),
            name: "My home".into(),
        });
        fk.pump();
        app.tick();
        app.key(key('B'));
        app.key(code(KeyCode::Enter));
        fk.pump();
        app.tick();
        assert_eq!(
            crate::fold::places::load_bookmarks(&dir.path().join("bookmarks.toml")).unwrap()[0]
                .name,
            "My home"
        );
        app.key(code(KeyCode::Esc));
        app.key(key('v'));
        app.key(code(KeyCode::BackTab));
        app.place_action(super::super::places::PlaceAction::Open(
            fk.home().join("pictures"),
        ));
        fk.pump();
        app.tick();
        assert_eq!(app.panes[0].dir, path);
        assert_eq!(app.panes[1].dir, fk.home().join("pictures"));
    }

    #[test]
    fn unmount_activity_survives_closing_places_and_clears_on_failure() {
        use crate::fold::places::{Location, LocationKind};

        let (mut app, fk, _dir) = app();
        fk.pump();
        app.tick();
        let path: PathBuf = "/mnt/starfold-test-camera".into();
        let source: PathBuf = "/dev/starfold-test-camera".into();
        {
            let mut state = fk.state_mut();
            state.places.locations.push(Location {
                name: "Camera".into(),
                path: path.clone(),
                kind: LocationKind::Device,
                unmount_source: Some(source.clone()),
                info: None,
            });
            state.version += 1;
        }
        app.tick();
        app.core.send(Command::UnmountPlace { path, source });
        app.tick();
        assert_eq!(app.view.unmounting.as_deref(), Some("Camera"));

        let area = Rect::new(0, 0, 100, 30);
        let mut buf = Buffer::empty(area);
        app.draw(area, &mut buf);
        assert!(dump(&buf, area).contains("UNMOUNT Camera"));

        app.open_places(false);
        let mut buf = Buffer::empty(area);
        app.draw(area, &mut buf);
        assert!(dump(&buf, area).contains("Unmounting Camera"));
        app.place_action(super::super::places::PlaceAction::Close);
        let mut buf = Buffer::empty(area);
        app.draw(area, &mut buf);
        assert!(dump(&buf, area).contains("UNMOUNT Camera"));

        fk.pump();
        app.tick();
        assert!(app.view.unmounting.is_none());
    }

    #[test]
    fn l_enters_the_directory_under_the_cursor_and_the_home_crumb_appears() {
        let (mut app, fk, _dir) = app();
        let idx = row_index(&app, "projects");
        for _ in 0..idx {
            app.key(key('j'));
        }
        fk.pump();
        app.tick();

        app.key(key('l'));
        fk.pump();
        app.tick();

        assert!(
            app.view.crumbs.iter().any(|c| c.name == "~"),
            "{:?}",
            app.view.crumbs
        );
        assert!(app
            .view
            .rows
            .cached
            .iter()
            .any(|r| r.name.trim_end_matches('/') == "starwire"));
    }

    #[test]
    fn space_marks_the_cursor_entry_and_the_status_shows_one_marked() {
        let (mut app, fk, _dir) = app();
        app.key(key(' '));
        fk.pump();
        app.tick();
        assert!(app.view.marked.contains("1 marked"), "{}", app.view.marked);
    }

    #[test]
    fn slash_then_typing_and_enter_filters_the_rows() {
        let (mut app, fk, _dir) = app();
        fake::open(&app.core, &fk, "projects/starwire");
        app.tick();
        assert!(row_index(&app, "Cargo.toml") < usize::MAX);

        app.key(key('/'));
        for c in "car".chars() {
            app.key(key(c));
        }
        fk.pump();
        app.tick();
        app.key(code(KeyCode::Enter));

        assert!(!app.view.rows.is_empty(), "{:?}", app.view.rows);
        for row in &app.view.rows.cached {
            assert!(
                row.name.to_lowercase().contains("car"),
                "{:?} does not match the filter",
                row.name
            );
        }
        assert!(app.view.rows.cached.iter().any(|r| r.name == "Cargo.toml"));
        assert!(!app.view.rows.cached.iter().any(|r| r.name == "README.md"));
    }

    #[test]
    fn question_mark_opens_help_and_escape_closes_it() {
        let (mut app, _fk, _dir) = app();
        app.key(key('?'));
        assert!(app.overlays.is_open());
        app.key(code(KeyCode::Esc));
        assert!(!app.overlays.is_open());
    }

    #[test]
    fn trash_fallback_is_offered_from_state_once_even_without_an_event() {
        let (mut app, fake, _dir) = app();
        let path = fake.fixture.path("blob.bin");
        app.core
            .send(Command::QueueDeleteSources(vec![path.clone()]));
        {
            let mut state = fake.state_mut();
            let op = state.queue.iter().next().unwrap().id;
            let entry = state.queue.get_mut(op).unwrap();
            entry.status = OpStatus::Failed;
            entry.trash_failure = Some("trash path is a file".into());
            state.version += 1;
        }
        app.tick();
        assert!(matches!(
            app.overlays.current(),
            Some(Overlay::Confirm(confirm))
                if matches!(&confirm.pending, Pending::DeletePermanently(paths) if paths == &vec![path.clone()])
        ));
        app.key(code(KeyCode::Esc));
        app.tick();
        assert!(!app.overlays.is_open());
    }

    #[test]
    fn permission_denied_delete_prompts_once_and_remains_reachable_in_operations() {
        let (mut app, fake, _dir) = app();
        let path = fake.fixture.path("blob.bin");
        let id = {
            let mut state = fake.state_mut();
            let id = state.queue.enqueue(
                OpKind::Delete(DeleteHow::Permanent),
                vec![path.clone()],
                None,
                crate::fold::ops::ConflictPolicy::Ask,
            );
            let op = state.queue.get_mut(id).unwrap();
            op.status = OpStatus::Failed;
            op.failed = vec![(path.clone(), "Permission denied (os error 13)".into())];
            op.failure = Some(op.failed[0].1.clone());
            state.version += 1;
            id
        };
        app.tick();
        assert!(matches!(
            app.overlays.current(),
            Some(Overlay::Confirm(confirm)) if confirm.pending == Pending::ElevatedDelete(id)
        ));
        app.key(code(KeyCode::Esc));
        app.tick();
        assert!(!app.overlays.is_open());

        app.layout.focus_set(ModuleId::Operations);
        assert_eq!(
            app.operations_view().hint,
            "s retry as admin · enter details · x remove"
        );
        app.key(key('s'));
        assert!(matches!(
            app.overlays.current(),
            Some(Overlay::Confirm(confirm)) if confirm.pending == Pending::ElevatedDelete(id)
        ));
    }

    #[test]
    fn yank_then_paste_and_run_copies_the_marked_file_to_the_destination() {
        let (mut app, fk, _dir) = app();
        let idx = row_index(&app, "blob.bin");
        for _ in 0..idx {
            app.key(key('j'));
        }
        fk.pump();
        app.tick();
        app.key(key(' '));
        fk.pump();
        app.tick();

        crate::ui::clipboard::COPIED_FILES.with(|c| c.borrow_mut().clear());
        app.key(key('y'));
        fk.pump();
        app.tick();
        // The yank is offered to the desktop clipboard too, for pasting there.
        assert_eq!(
            crate::ui::clipboard::COPIED_FILES.with(|c| c.borrow().clone()),
            vec![vec![fk.home().join("blob.bin")]]
        );
        fake::open(&app.core, &fk, "empty");
        app.tick();
        app.key(key('p'));
        fk.pump();
        app.tick();
        app.key(key('X'));
        fk.pump();
        app.tick();
        fk.pump();
        app.tick();

        assert!(fk.home().join("empty/blob.bin").exists());
    }

    #[test]
    fn dd_confirms_the_captured_file_before_queueing_deletion() {
        let (mut app, fk, _dir) = app();
        // This input/queue test must not touch the user's platform Trash.
        fk.state_mut().trash = crate::fold::TrashMode::Never;
        let source = fk.home().join("blob.bin");
        let idx = row_index(&app, "blob.bin");
        app.core.send(Command::CursorTo(idx));
        fk.pump();
        app.tick();

        app.key(key('d'));
        assert!(app.d_pending);
        assert!(app.core.state().queue.iter().next().is_none());
        app.key(key('d'));
        assert!(matches!(
            app.overlays.current(),
            Some(Overlay::Confirm(confirm))
                if matches!(&confirm.pending, Pending::QueueDelete(paths) if paths == &vec![source.clone()])
        ));
        app.key(key('n'));
        fk.pump();
        assert!(app.core.state().queue.iter().next().is_none());

        app.key(key('d'));
        app.key(key('d'));
        app.key(key('y'));
        fk.pump();
        let state = app.core.state();
        let op = state
            .queue
            .iter()
            .next()
            .expect("confirmed delete is queued");
        assert!(matches!(op.kind, OpKind::Delete(_)));
        assert_eq!(op.sources, vec![source.clone()]);
        assert!(!source.exists(), "confirmed deletion starts without Run");
    }

    /// A 60x21 frame gives the stack listing exactly `LIST_ROWS_MIN` (7)
    /// rows once a level is pushed under the fixture's home (one crumb row,
    /// one rule row, both floors -- see `layout`'s own doc for the
    /// arithmetic): forty files overflow that by a wide margin, so the bar
    /// dragged here is never in doubt about having something to scroll.
    #[test]
    fn wheel_scroll_survives_refresh_and_reverses_without_snapping_back() {
        let (mut app, fk, _dir) = app();
        many_files(&fk, 100);
        fake::open(&app.core, &fk, "many");
        app.tick();
        let area = Rect::new(0, 0, 60, 21);
        let mut buffer = Buffer::empty(area);
        app.draw(area, &mut buffer);
        let track = app.bars.track_of(Bar::Stack).unwrap();
        for expected in [3, 6, 9, 12] {
            app.mouse(mouse(MouseEventKind::ScrollDown, track.x - 3, track.y + 1));
            fk.pump();
            app.tick();
            app.draw(area, &mut buffer);
            assert_eq!(app.scroll[&app.view.frame_id], expected);
        }
        app.mouse(mouse(MouseEventKind::ScrollUp, track.x - 3, track.y + 1));
        fk.pump();
        app.tick();
        app.draw(area, &mut buffer);
        assert_eq!(app.scroll[&app.view.frame_id], 9);
    }

    #[test]
    fn dragging_the_stack_scrollbar_scrolls_and_keeps_the_cursor_in_view() {
        let (mut app, fk, _dir) = app();
        many_files(&fk, 40);
        fake::open(&app.core, &fk, "many");
        app.tick();
        assert_eq!(app.view.rows.len(), 40, "{:?}", app.view.rows);

        let area = Rect::new(0, 0, 60, 21);
        let mut buf = Buffer::empty(area);
        app.draw(area, &mut buf);

        let track = app
            .bars
            .track_of(Bar::Stack)
            .expect("an overflowing list has a thumb to press");

        // The thumb starts flush with the track's own top -- scroll is
        // still 0 -- so a press there takes hold of it rather than jumping
        // it.
        app.mouse(mouse(
            MouseEventKind::Down(MouseButton::Left),
            track.x,
            track.y,
        ));
        assert_eq!(app.bars.held(), Some(Bar::Stack));

        let bottom = track.y + track.height - 1;
        app.mouse(mouse(
            MouseEventKind::Drag(MouseButton::Left),
            track.x,
            bottom,
        ));

        let max_scroll = app.view.rows.len() - usize::from(track.height);
        let scroll = *app
            .scroll
            .get(&app.view.frame_id)
            .expect("the active frame has a scroll entry");
        assert_eq!(
            scroll, max_scroll,
            "dragging to the track's bottom scrolls to the end"
        );
        assert!(
            app.view.cursor >= scroll && app.view.cursor < scroll + usize::from(track.height),
            "cursor {} is not inside the dragged-to viewport {scroll}..{}",
            app.view.cursor,
            scroll + usize::from(track.height)
        );

        // A fresh draw re-records the same bar with the value the drag just
        // applied, so `clamp_scrolls` -- which every real mouse event calls,
        // but a bare `draw` never does -- has nothing left to pull back.
        app.draw(area, &mut buf);
        app.clamp_scrolls();
        assert_eq!(
            *app.scroll.get(&app.view.frame_id).unwrap(),
            max_scroll,
            "clamp_scrolls must leave a value the drag already kept in range alone"
        );

        app.mouse(mouse(
            MouseEventKind::Up(MouseButton::Left),
            track.x,
            bottom,
        ));
        assert_eq!(app.bars.held(), None, "releasing lets go of the grab");
    }

    #[test]
    fn scrollbar_gesture_cannot_offer_a_file_drag() {
        let (mut app, fk, _dir) = app();
        many_files(&fk, 40);
        fake::open(&app.core, &fk, "many");
        app.tick();
        app.dnd.enabled = true;

        let area = Rect::new(0, 0, 60, 21);
        let mut buf = Buffer::empty(area);
        app.draw(area, &mut buf);
        let track = app.bars.track_of(Bar::Stack).unwrap();
        app.mouse(mouse(
            MouseEventKind::Down(MouseButton::Left),
            track.x,
            track.y,
        ));
        assert_eq!(app.bars.held(), Some(Bar::Stack));

        // A terminal may report its OSC offer after the ordinary press.
        app.dnd_message(&format!("t=o:x={}:y={};", track.x, track.y));
        assert!(app.dnd.offer.is_none());
        app.dnd_message(&format!(
            "t=m:x={}:y={}:o=1:i=1;text/uri-list",
            track.x.saturating_sub(4),
            track.y
        ));
        assert!(app.dnd.hover_coords.is_none());
        app.mouse(mouse(
            MouseEventKind::Drag(MouseButton::Left),
            track.x.saturating_sub(4),
            track.bottom() - 1,
        ));
        assert_eq!(app.bars.held(), Some(Bar::Stack));
        app.mouse(mouse(
            MouseEventKind::Up(MouseButton::Left),
            track.x.saturating_sub(4),
            track.bottom() - 1,
        ));
        assert_eq!(app.bars.held(), None);

        // Even if no ordinary press was seen, the track is not a file row.
        app.dnd_message(&format!("t=o:x={}:y={};", track.x, track.y));
        assert!(app.dnd.offer.is_none());
        let file_x = track.x.saturating_sub(4);
        app.dnd_message(&format!("t=o:x={file_x}:y={};", track.y));
        assert!(
            app.dnd.offer.is_none(),
            "a late offer still belongs to the bar"
        );
        app.mouse(mouse(
            MouseEventKind::Down(MouseButton::Left),
            file_x,
            track.y,
        ));
        app.dnd_message(&format!("t=o:x={}:y={};", file_x, track.y));
        assert!(app.dnd.offer.is_some(), "file rows still start drags");
    }

    #[test]
    fn drag_hover_updates_without_forcing_a_full_terminal_repaint() {
        let (mut app, fk, _dir) = app();
        fk.pump();
        app.tick();
        let area = Rect::new(0, 0, 60, 21);
        let mut buf = Buffer::empty(area);
        app.draw(area, &mut buf);
        let stack = app.layout.last.as_ref().unwrap().rect_of(ModuleId::Stack);
        let x = stack.x + 4;
        let y = stack.bottom() - 3;
        app.dnd.enabled = true;
        app.repaint = false;

        app.dnd_message(&format!("t=m:x={x}:y={y}:o=1:i=1;text/uri-list"));
        assert!(app.dnd.hover.is_some());
        assert!(!app.repaint);
        let mut hovered = Buffer::empty(area);
        app.draw(area, &mut hovered);
        let row: String = (stack.x..stack.right())
            .map(|cell_x| hovered[(cell_x, y)].symbol().to_string())
            .collect();
        assert!(row.contains("COPY"));
        assert!(row.contains("incoming files"));
        app.dnd_message(&format!("t=m:x={x}:y={}:o=1:i=1;text/uri-list", y + 1));
        assert!(!app.repaint);
    }

    #[test]
    fn remote_drop_progress_spans_receipt_and_placement_in_one_row() {
        let (mut app, fake, _dir) = app();
        app.core.send(Command::BeginImport {
            sources: vec![PathBuf::from("/remote/photo.jpg")],
            dest: fake.home().to_path_buf(),
        });
        fake.pump();
        app.tick();
        let op = app.core.state().queue.iter().last().unwrap().id;
        assert!(app.view.ops.last().unwrap().bar.is_some());
        assert!(app
            .view
            .running_bar
            .as_deref()
            .unwrap()
            .starts_with("RECEIVING"));

        app.core
            .state()
            .queue
            .iter()
            .last()
            .unwrap()
            .progress
            .add(100);
        app.tick();
        assert!(app.view.ops.last().unwrap().status.contains("receiving"));
        assert!(app
            .view
            .ops
            .last()
            .unwrap()
            .bar
            .as_deref()
            .unwrap()
            .contains("100"));

        app.core.send(Command::CompleteImport {
            op,
            sources: vec![fake.home().join(".starfold-drop/photo.jpg")],
        });
        app.tick();
        let row = app.view.ops.last().unwrap();
        assert!(row.title.contains("/remote/photo.jpg"), "{}", row.title);
        assert!(row.bar.as_deref().unwrap().contains("50.0%"));
        assert!(app
            .view
            .running_bar
            .as_deref()
            .unwrap()
            .starts_with("COPYING"));
        assert_eq!(app.core.state().queue.len(), 1);
    }

    #[test]
    fn external_drop_shows_receipt_before_its_uri_list_arrives() {
        let (mut app, fk, _dir) = app();
        fk.pump();
        app.tick();
        let area = Rect::new(0, 0, 80, 25);
        app.draw(area, &mut Buffer::empty(area));
        let stack = app.layout.last.as_ref().unwrap().rect_of(ModuleId::Stack);
        let x = stack.x + 4;
        let y = stack.bottom() - 3;
        app.dnd.enabled = true;

        app.dnd_message(&format!("t=M:x={x}:y={y}:o=1:i=1;text/uri-list"));
        assert!(app.dnd.receiving_uri);
        assert!(app.core.state().queue.is_empty());

        let mut buf = Buffer::empty(area);
        app.draw(area, &mut buf);
        let rendered = dump(&buf, area);
        assert!(rendered.contains("waiting for file list"), "{rendered}");
        assert!(app.layout.ops_active);

        app.dnd_cancel_choice();
        let mut buf = Buffer::empty(area);
        app.draw(area, &mut buf);
        assert!(!dump(&buf, area).contains("waiting for file list"));
    }

    #[cfg(feature = "terminal-graphics")]
    #[test]
    fn external_drop_requests_metadata_before_choice_and_defers_file_work() {
        use base64::Engine as _;
        for early in [false, true] {
            for (kind, cancel) in [
                (OpKind::Copy, false),
                (OpKind::Move, false),
                (OpKind::Copy, true),
            ] {
                let (mut app, fake, _dir) = app();
                let source_dir = tempfile::tempdir().unwrap();
                let source = source_dir.path().join("external.txt");
                std::fs::write(&source, b"external bytes").unwrap();
                fake.pump();
                app.tick();
                let area = Rect::new(0, 0, 100, 30);
                app.draw(area, &mut Buffer::empty(area));
                let stack = app.layout.last.as_ref().unwrap().rect_of(ModuleId::Stack);
                let (tx, rx) = crossbeam_channel::bounded(32);
                wire_dnd::graphical_output(tx);
                app.dnd.enabled = true;
                app.dnd_message(&format!(
                    "t=M:x={}:y={}:o=3:i=1;text/uri-list",
                    stack.x + 4,
                    stack.bottom() - 3
                ));
                assert_eq!(rx.try_recv().unwrap().meta, "t=r:x=1:i=1");
                assert!(app.overlays.is_open());
                assert!(app.dnd.choice.as_ref().unwrap().terminal_drop_open);
                let uri = format!("{}\r\n", wire_dnd::file_uri(&source).unwrap());
                let data = base64::engine::general_purpose::STANDARD.encode(uri);
                if early {
                    app.dnd_message(&format!("t=r:x=1:m=1:i=1;{data}"));
                    app.dnd_message("t=r:x=1:m=0:i=1;");
                    if cfg!(target_os = "linux") {
                        assert_eq!(rx.try_recv().unwrap().meta, "t=r:o=0:i=1");
                        assert!(!app.dnd.choice.as_ref().unwrap().terminal_drop_open);
                        assert_eq!(
                            app.dnd.choice.as_ref().unwrap().own_sources,
                            Some(vec![source.clone()])
                        );
                    } else {
                        assert!(app.dnd.prepared_paths.is_some());
                    }
                }
                assert!(
                    app.core.state().queue.is_empty(),
                    "metadata must not start an operation"
                );
                app.draw(area, &mut Buffer::empty(area));
                assert!(
                    !app.layout.ops_active,
                    "metadata must not shift pane heights"
                );
                if cancel {
                    app.dnd_cancel_choice();
                    if early && cfg!(target_os = "linux") {
                        assert!(rx.is_empty(), "the desktop gesture already ended");
                    } else {
                        assert_eq!(rx.try_recv().unwrap().meta, "t=r:o=0:i=1");
                    }
                    app.dnd_message(&format!("t=r:x=1:m=1:i=1;{data}"));
                    app.dnd_message("t=r:x=1:m=0:i=1;");
                    assert!(app.core.state().queue.is_empty());
                    assert!(app.dnd.prepared_paths.is_none());
                } else {
                    app.dnd_choose(kind);
                    assert!(rx.is_empty(), "choice must not request metadata twice");
                    if !early {
                        app.dnd_message(&format!("t=r:x=1:m=1:i=1;{data}"));
                        app.dnd_message("t=r:x=1:m=0:i=1;");
                        if cfg!(target_os = "linux") {
                            assert_eq!(rx.try_recv().unwrap().meta, "t=r:o=0:i=1");
                        }
                    }
                    fake.pump();
                    app.tick();
                    fake.pump();
                    app.tick();
                    assert_eq!(
                        std::fs::read(fake.home().join("external.txt")).unwrap(),
                        b"external bytes"
                    );
                }
                assert_eq!(
                    source.exists(),
                    cancel || kind != OpKind::Move || !cfg!(target_os = "linux")
                );
            }
        }
    }

    #[cfg(all(feature = "terminal-graphics", target_os = "linux"))]
    #[test]
    fn kitty_downloaded_drop_files_keep_their_offer_alive() {
        use base64::Engine as _;
        let (mut app, fake, _dir) = app();
        fake.pump();
        app.tick();
        let area = Rect::new(0, 0, 100, 30);
        app.draw(area, &mut Buffer::empty(area));
        let stack = app.layout.last.as_ref().unwrap().rect_of(ModuleId::Stack);
        let (tx, rx) = crossbeam_channel::bounded(32);
        wire_dnd::graphical_output(tx);
        app.dnd.enabled = true;
        app.dnd_message(&format!(
            "t=M:x={}:y={}:o=3:i=1;text/uri-list",
            stack.x + 4,
            stack.bottom() - 3
        ));
        assert_eq!(rx.try_recv().unwrap().meta, "t=r:x=1:i=1");
        let data = base64::engine::general_purpose::STANDARD
            .encode(b"file:///home/test/.cache/kitty/dnd-drag-test/0/photo.png\r\n");
        app.dnd_message(&format!("t=r:x=1:m=1:i=1;{data}"));
        app.dnd_message("t=r:x=1:m=0:i=1;");
        assert!(app.dnd.choice.as_ref().unwrap().terminal_drop_open);
        assert!(app.dnd.choice.as_ref().unwrap().own_sources.is_none());
        assert!(app.dnd.prepared_paths.is_some());
        assert!(app.core.state().queue.is_empty());
        assert!(
            rx.is_empty(),
            "downloaded files must not be released before consumption"
        );
        app.dnd_cancel_choice();
        assert_eq!(rx.try_recv().unwrap().meta, "t=r:o=0:i=1");
    }

    #[cfg(feature = "terminal-graphics")]
    #[test]
    fn external_remote_metadata_keeps_drop_alive_until_chosen_import() {
        use base64::Engine as _;
        let (mut app, fake, _dir) = app();
        fake.pump();
        app.tick();
        let area = Rect::new(0, 0, 100, 30);
        app.draw(area, &mut Buffer::empty(area));
        let stack = app.layout.last.as_ref().unwrap().rect_of(ModuleId::Stack);
        let (tx, rx) = crossbeam_channel::bounded(32);
        wire_dnd::graphical_output(tx);
        app.dnd.enabled = true;
        app.dnd_message(&format!(
            "t=M:x={}:y={}:o=3:i=1;text/uri-list",
            stack.x + 4,
            stack.bottom() - 3
        ));
        assert_eq!(rx.try_recv().unwrap().meta, "t=r:x=1:i=1");
        let data =
            base64::engine::general_purpose::STANDARD.encode(b"file:///remote/photo.jpg\r\n");
        app.dnd_message(&format!("t=r:x=1:X=1:m=1:i=1;{data}"));
        app.dnd_message("t=r:x=1:m=0:i=1;");
        assert!(app.core.state().queue.is_empty());
        assert!(app.dnd.choice.as_ref().unwrap().remote);
        assert!(app.dnd.choice.as_ref().unwrap().terminal_drop_open);
        assert!(rx.is_empty(), "metadata must not finish the desktop drop");
        app.dnd_choose(OpKind::Move);
        assert_eq!(app.dnd.result_kind, Some(OpKind::Move));
        assert_eq!(
            app.dnd.pending_paths,
            Some(vec![PathBuf::from("/remote/photo.jpg")])
        );
        assert!(app.dnd.import_op.is_some());
        assert!(app.dnd.choice.as_ref().unwrap().terminal_drop_open);
        assert!(
            rx.is_empty(),
            "SSH handles must remain available to the import worker"
        );
        app.dnd_cancel_choice();
        assert_eq!(rx.try_recv().unwrap().meta, "t=r:o=0:i=1");
    }

    #[test]
    fn internal_move_survives_copy_only_desktop_export_restriction() {
        for internal in [false, true] {
            let (mut app, fake, _dir) = app();
            fake.pump();
            app.tick();
            let source_dir = tempfile::tempdir().unwrap();
            let source = source_dir.path().join("file");
            std::fs::write(&source, b"bytes").unwrap();
            app.dnd.choice = Some(wire_dnd::Choice {
                dest: fake.home().to_path_buf(),
                own_sources: Some(vec![source.clone()]),
                internal,
                allowed: 1,
                mime_index: Some(1),
                remote: false,
                terminal_drop_open: false,
            });
            app.dnd_choose(OpKind::Move);
            if internal {
                fake.pump();
                app.tick();
                assert!(!source.exists());
                assert_eq!(std::fs::read(fake.home().join("file")).unwrap(), b"bytes");
            } else {
                assert!(source.exists());
                assert!(app.core.state().queue.is_empty());
            }
        }
    }

    #[test]
    fn remote_cleanup_failure_persists_in_operation_history() {
        let (mut app, fake, _dir) = app();
        fake.pump();
        app.tick();
        app.core.send(Command::BeginImport {
            sources: vec![PathBuf::from("/local/source")],
            dest: fake.home().to_path_buf(),
        });
        let op = app.core.state().queue.iter().last().unwrap().id;
        app.core.send(Command::FinishImport { op, success: true });
        app.dnd.source_cleanup.push(op);
        app.dnd_message(&format!(
            "t=L:C={}:o=0:i=1;EIO:Permission denied",
            op.0 + 100
        ));
        assert_eq!(
            app.core
                .state()
                .queue
                .iter()
                .find(|entry| entry.id == op)
                .unwrap()
                .status,
            OpStatus::Done
        );
        app.dnd_message(&format!("t=L:C={}:o=0:i=1;EIO:Permission denied", op.0));
        app.note = None;
        let state = app.core.state();
        let entry = state.queue.iter().find(|entry| entry.id == op).unwrap();
        assert_eq!(entry.status, OpStatus::Failed);
        assert!(entry
            .failure
            .as_ref()
            .unwrap()
            .contains("Permission denied"));
        assert_eq!(entry.failed[0].0, PathBuf::from("/local/source"));
        assert!(app.dnd.source_cleanup.is_empty());
    }

    #[test]
    fn internal_drop_label_names_source_action_and_destination() {
        let offer = wire_dnd::Offer {
            source_tab: crate::fold::tab::TabId(0),
            sources: vec![PathBuf::from("/source/movie.mkv")],
            uri_text: String::new(),
            source_stack: 1,
        };
        assert_eq!(
            drop_target_hint(Some(&offer), Path::new("/destination/videos"), 1, 80),
            "⇢ COPY / MOVE  movie.mkv  →  videos/"
        );
        assert!(
            drop_target_hint(Some(&offer), Path::new("/destination/videos"), 1, 32)
                .ends_with("→  videos/")
        );
    }

    #[cfg(feature = "terminal-graphics")]
    #[test]
    fn own_drop_releases_terminal_before_mouse_choice_and_keeps_captured_sources() {
        for kind in [OpKind::Copy, OpKind::Move] {
            let (mut app, fake, _dir) = app();
            let source_dir = tempfile::tempdir().unwrap();
            let source = source_dir.path().join("drop.txt");
            std::fs::write(&source, b"captured bytes").unwrap();
            fake.pump();
            app.tick();
            let area = Rect::new(0, 0, 100, 30);
            app.draw(area, &mut Buffer::empty(area));
            let stack = app.layout.last.as_ref().unwrap().rect_of(ModuleId::Stack);
            let x = stack.x + 4;
            let y = stack.bottom() - 3;
            let (tx, rx) = crossbeam_channel::bounded(32);
            wire_dnd::graphical_output(tx);
            app.dnd.enabled = true;
            app.dnd.offer = Some(wire_dnd::Offer {
                source_tab: app.core.state().tabs.active().id,
                sources: vec![source.clone()],
                uri_text: String::new(),
                source_stack: 0,
            });
            app.dnd_message(&format!("t=M:x={x}:y={y}:o=1:i=1;text/uri-list"));
            assert_eq!(rx.try_recv().unwrap().meta, "t=r:o=0:i=1");
            assert!(app.overlays.is_open());
            assert!(app.core.state().queue.is_empty());
            assert!(!app.dnd.choice.as_ref().unwrap().terminal_drop_open);
            // Kitty acknowledges the completed desktop gesture before the user chooses.
            app.dnd_message("t=e:x=4:y=1:i=1");
            assert!(app.dnd.offer.is_none());
            let label = if kind == OpKind::Copy { "Copy" } else { "Move" };
            let mut buf = Buffer::empty(area);
            app.draw(area, &mut buf);
            let hit = (0..area.height)
                .find_map(|row| {
                    (0..area.width).find_map(|col| {
                        let text: String =
                            (col..area.width).map(|x| buf[(x, row)].symbol()).collect();
                        text.starts_with(label).then_some((col, row))
                    })
                })
                .expect("mouse action is visible");
            app.mouse(mouse(MouseEventKind::Down(MouseButton::Left), hit.0, hit.1));
            fake.pump();
            app.tick();
            fake.pump();
            app.tick();
            assert_eq!(
                std::fs::read(fake.home().join("drop.txt")).unwrap(),
                b"captured bytes"
            );
            assert_eq!(source.exists(), kind == OpKind::Copy);
            assert!(app.dnd.active.is_none());
            assert!(
                !rx.try_iter()
                    .any(|message| message.meta.starts_with("t=r:o=")),
                "do not finish the desktop drop twice"
            );
        }
    }

    #[test]
    fn dropping_back_into_the_source_pane_is_rejected() {
        let (mut app, fk, _dir) = app();
        let source = fk.home().join("self-copy.txt");
        std::fs::write(&source, b"source").unwrap();
        app.core.send(Command::Reload);
        fk.pump();
        app.key(key('v'));
        app.tick();

        let area = Rect::new(0, 0, 100, 30);
        let mut buf = Buffer::empty(area);
        app.draw(area, &mut buf);
        let stack = app.layout.last.as_ref().unwrap().rect_of(ModuleId::Stack);
        let left = pane_rect(stack, 0);
        let x = left.x + 4;
        let y = left.bottom() - 2;
        app.dnd.offer = Some(wire_dnd::Offer {
            source_tab: crate::fold::tab::TabId(0),
            sources: vec![source],
            uri_text: String::new(),
            source_stack: 1,
        });
        app.dnd.enabled = true;
        app.dnd.drag_active = true;

        assert!(app.dnd_target(i32::from(x), i32::from(y)).is_none());
        app.dnd_message(&format!("t=m:x={x}:y={y}:o=1:i=1;text/uri-list"));
        assert!(app.dnd.hover.is_none());
        app.dnd_message(&format!("t=M:x={x}:y={y}:o=1:i=1;text/uri-list"));
        assert!(app.dnd.choice.is_none());
    }

    #[test]
    fn a_file_drag_freezes_its_source_and_scrolls_only_the_destination_edge() {
        let (mut app, fk, _dir) = app();
        let left_dir = fk.home().join("drag-source");
        let right_dir = fk.home().join("drag-destination");
        std::fs::create_dir(&left_dir).unwrap();
        std::fs::create_dir(&right_dir).unwrap();
        for i in 0..60 {
            std::fs::write(left_dir.join(format!("file-{i:02}")), b"x").unwrap();
            std::fs::write(right_dir.join(format!("file-{i:02}")), b"x").unwrap();
        }
        app.core.send(Command::RestoreCommander {
            dirs: [left_dir.clone(), right_dir],
            active: 0,
            enabled: true,
        });
        fk.pump();
        app.tick();

        let area = Rect::new(0, 0, 100, 30);
        let mut buf = Buffer::empty(area);
        app.draw(area, &mut buf);
        let stack = app.layout.last.as_ref().unwrap().rect_of(ModuleId::Stack);
        let left = pane_rect(stack, 0);
        let right = pane_rect(stack, 1);
        let source_track = app.bars.track_of(Bar::Commander(0)).unwrap();
        let destination_track = app.bars.track_of(Bar::Commander(1)).unwrap();
        let source_key = app.panes[0].key;
        let destination_key = app.panes[1].key;
        let source_scroll = app.scroll.get(&source_key).copied().unwrap_or(0);
        let destination_scroll = app.scroll.get(&destination_key).copied().unwrap_or(0);
        app.dnd.offer = Some(wire_dnd::Offer {
            source_tab: crate::fold::tab::TabId(0),
            sources: vec![left_dir.join("file-00")],
            uri_text: String::new(),
            source_stack: 1,
        });
        app.dnd.enabled = true;
        app.dnd.drag_active = true;

        let x = right.x + 4;
        let y = destination_track.bottom() - 1;
        app.dnd.hover_coords = Some((x, y));
        app.dnd.hover = app.dnd_target(i32::from(x), i32::from(y));
        assert!(app.dnd.hover.is_some());
        app.tick();
        assert_eq!(app.scroll[&destination_key], destination_scroll + 1);
        assert_eq!(app.scroll[&source_key], source_scroll);
        assert_eq!(app.dnd.hover, app.dnd_target(i32::from(x), i32::from(y)));

        // Continued edge hover advances on its timer, without new motion.
        app.dnd_edge = Some((
            Bar::Commander(1),
            1,
            Instant::now() - Duration::from_millis(121),
        ));
        fk.pump();
        app.tick();
        assert!(app.scroll[&destination_key] >= destination_scroll + 2);

        let after_down = app.scroll[&destination_key];
        app.dnd.hover_coords = Some((x, destination_track.y));
        app.tick();
        assert_eq!(app.scroll[&destination_key], after_down - 1);
        app.dnd.hover_coords = Some((x, destination_track.y + destination_track.height / 2));
        app.tick();
        assert!(app.dnd_edge.is_none());
        assert_eq!(app.scroll[&destination_key], after_down - 1);

        app.mouse(mouse(
            MouseEventKind::ScrollDown,
            left.x + 4,
            source_track.y + 2,
        ));
        app.mouse(mouse(
            MouseEventKind::Down(MouseButton::Left),
            destination_track.x,
            destination_track.y,
        ));
        assert_eq!(app.scroll[&source_key], source_scroll);
        assert_eq!(app.bars.held(), None);

        let source_y = source_track.bottom() - 1;
        app.dnd.hover_coords = Some((left.x + 4, source_y));
        app.tick();
        assert_eq!(app.scroll[&source_key], source_scroll);
        app.dnd.hover_coords = None;
        app.tick();
        assert!(app.dnd_edge.is_none());
        app.dnd_message("t=e:x=4:y=1:i=1;");
        assert!(!app.dnd.drag_active);
        assert!(app.dnd.hover_coords.is_none());
    }

    #[test]
    fn an_incoming_file_drag_can_edge_scroll_the_fold_destination() {
        let (mut app, fk, _dir) = app();
        many_files(&fk, 40);
        fake::open(&app.core, &fk, "many");
        app.tick();
        let area = Rect::new(0, 0, 60, 21);
        let mut buf = Buffer::empty(area);
        app.draw(area, &mut buf);
        let track = app.bars.track_of(Bar::Stack).unwrap();
        let x = track.x - 4;
        let y = track.bottom() - 1;
        app.dnd.hover_coords = Some((x, y));
        app.dnd.hover = app.dnd_target(i32::from(x), i32::from(y));
        assert!(app.dnd.hover.is_some());
        app.tick();
        assert_eq!(app.scroll[&app.view.frame_id], 1);

        let max = app.view.rows.len() - usize::from(track.height);
        app.scroll_bar_to(Bar::Stack, max as u32);
        fk.pump();
        app.tick();
        assert_eq!(app.scroll[&app.view.frame_id], max);
    }

    #[test]
    fn dragging_the_preview_scrollbar_scrolls_it() {
        let (mut app, fk, _dir) = app();
        let text: String = (0..200).map(|n| format!("line {n}\n")).collect();
        std::fs::write(fk.home().join("long.txt"), text).expect("a long text file");
        app.core.send(Command::Reload);
        fk.pump();
        app.tick();

        let idx = row_index(&app, "long.txt");
        for _ in 0..idx {
            app.key(key('j'));
        }
        fk.pump();
        app.tick();
        // The cursor landing on `long.txt` is what asks the core to build
        // its preview; a second pump-and-tick picks the answer up.
        fk.pump();
        app.tick();
        assert!(
            matches!(app.view.preview.as_deref(), Some(Preview::Text { .. })),
            "{:?}",
            app.view.preview
        );

        let area = Rect::new(0, 0, 100, 30);
        let mut buf = Buffer::empty(area);
        app.draw(area, &mut buf);

        let track = app
            .bars
            .track_of(Bar::Preview)
            .expect("a 200-line file overflows the preview");

        app.mouse(mouse(
            MouseEventKind::Down(MouseButton::Left),
            track.x,
            track.y,
        ));
        assert_eq!(app.bars.held(), Some(Bar::Preview));

        let bottom = track.y + track.height - 1;
        app.mouse(mouse(
            MouseEventKind::Drag(MouseButton::Left),
            track.x,
            bottom,
        ));
        assert!(
            app.preview_scroll > 0,
            "dragging the preview's thumb down should scroll it"
        );

        app.mouse(mouse(
            MouseEventKind::Up(MouseButton::Left),
            track.x,
            bottom,
        ));
        assert_eq!(app.bars.held(), None);
    }

    #[test]
    fn a_press_beside_the_thumb_jumps_there() {
        let (mut app, fk, _dir) = app();
        many_files(&fk, 40);
        fake::open(&app.core, &fk, "many");
        app.tick();

        let area = Rect::new(0, 0, 60, 21);
        let mut buf = Buffer::empty(area);
        app.draw(area, &mut buf);

        let track = app.bars.track_of(Bar::Stack).expect("the list overflows");
        assert_eq!(*app.scroll.get(&app.view.frame_id).unwrap_or(&0), 0);

        // The thumb sits at the track's top; a press at its bottom is a
        // press beside it, which jumps it there in this same call rather
        // than waiting for a drag.
        let bottom = track.y + track.height - 1;
        app.mouse(mouse(
            MouseEventKind::Down(MouseButton::Left),
            track.x,
            bottom,
        ));

        let scroll = *app
            .scroll
            .get(&app.view.frame_id)
            .expect("the active frame has a scroll entry");
        assert!(scroll > 0, "a press beside the thumb should jump it");
        assert_eq!(
            app.bars.held(),
            Some(Bar::Stack),
            "the jumped-to thumb is now held"
        );
    }

    #[test]
    fn q_quits() {
        let (mut app, _fk, _dir) = app();
        assert!(!app.quit);
        app.key(key('q'));
        assert!(app.quit);
    }

    #[test]
    fn drawing_below_the_floor_writes_the_size_message() {
        let (mut app, _fk, _dir) = app();
        let area = Rect::new(0, 0, 40, 10);
        let mut buf = Buffer::empty(area);
        app.draw(area, &mut buf);
        let text = dump(&buf, area);
        assert!(text.contains("STAR/FOLD needs at least"), "{text}");
    }

    mod proptests {
        use super::*;
        use proptest::prelude::*;

        fn arb_key() -> impl Strategy<Value = KeyEvent> {
            let code = prop_oneof![
                Just(KeyCode::Esc),
                Just(KeyCode::Enter),
                Just(KeyCode::Up),
                Just(KeyCode::Down),
                Just(KeyCode::Left),
                Just(KeyCode::Right),
                Just(KeyCode::PageUp),
                Just(KeyCode::PageDown),
                Just(KeyCode::Home),
                Just(KeyCode::End),
                Just(KeyCode::Tab),
                Just(KeyCode::Backspace),
                Just(KeyCode::Delete),
                prop_oneof![
                    Just('j'),
                    Just('k'),
                    Just('h'),
                    Just('l'),
                    Just('g'),
                    Just(' '),
                    Just('a'),
                    Just('A'),
                    Just('u'),
                    Just('y'),
                    Just('m'),
                    Just('d'),
                    Just('X'),
                    Just('x'),
                    Just('i'),
                    Just('.'),
                    Just('s'),
                    Just('S'),
                    Just('/'),
                    Just('t'),
                    Just('T'),
                    Just('o'),
                    Just('r'),
                    Just('v'),
                    Just('b'),
                    Just('B'),
                    Just('?'),
                    Just('q'),
                ]
                .prop_map(KeyCode::Char),
            ];
            let modifiers = prop_oneof![
                Just(KeyModifiers::NONE),
                Just(KeyModifiers::SHIFT),
                Just(KeyModifiers::ALT),
                Just(KeyModifiers::CONTROL),
            ];
            (code, modifiers).prop_map(|(code, modifiers)| KeyEvent::new(code, modifiers))
        }

        proptest! {
            /// Whatever keys arrive, in whatever order, the window never
            /// panics -- pressing, draining the fake core and drawing a
            /// frame in between, the way a real session interleaves them.
            #[test]
            fn random_keys_never_panic(keys in proptest::collection::vec(arb_key(), 0..40)) {
                let (mut app, fk, _dir) = app();
                let area = Rect::new(0, 0, 100, 30);
                for k in keys {
                    if app.quit {
                        break;
                    }
                    app.key(k);
                    // Parent navigation can leave the fixture now. Never
                    // let later random copy/move/delete keys reach real files;
                    // pure core tests cover climbing beyond the start directory.
                    if app.core.state().tabs.active().stacks.iter()
                        .any(|stack| !stack.active().dir.starts_with(fk.home())) {
                        break;
                    }
                    fk.pump();
                    app.tick();
                    let mut buf = Buffer::empty(area);
                    app.draw(area, &mut buf);
                }
            }
        }
    }
}
