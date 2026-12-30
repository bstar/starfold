//! Shared graphical scene adapter over the established controller and hit geometry.
use super::*;
use starcore::terminal_graphics::{
    protocol::{Component, Input, Scene, ServerMessage, Span, Viewport},
    session::Controller,
};
#[path = "rack_scene.rs"]
mod rack_scene;
#[path = "gallery.rs"]
mod gallery;
#[path = "rail.rs"]
mod rail;
use rack_scene::RackHit;

#[derive(Default)]
pub(super) struct State {
    rail: rail::Rail,
    grid: [bool; 3],
    tiles: Vec<(Rect, u16)>,
    gallery: std::cell::RefCell<Option<gallery::Gallery>>,
    /// How long a disposable session may run with no window before it ends,
    /// and since when it has had none. Only unnamed launches are disposable:
    /// no other window can attach to them, so once theirs is gone for longer
    /// than a reconnect takes, the session and every child it owns is waste.
    unattached_grace: Option<Duration>,
    unattached_since: Option<Instant>,
    pub effects: Vec<ServerMessage>,
    pub output_pending: bool,
    pub(super) cell_mode: bool,
    pub(super) animated_images: bool,
    pub(super) list_pages: bool,
    last_mode: Option<bool>,
    mode_start: Option<Instant>,
    pub(super) surface_mode: bool,
    pub(super) skin_mode: bool,
    padded_chrome: bool,
    pub(super) pixel_layout: bool,
    pub(super) base_buffer: Option<Buffer>,
    pub(super) base_scrollbars: Vec<Component>,
    placements: Vec<starcore::terminal_graphics::placement::Placement>,
    rack_hits: Vec<(Rect, RackHit)>,
    swap_hovered: bool,
    breadcrumb_hits: Vec<(Rect, usize, PathBuf)>,
    pub(super) preview_close: Option<starcore::native_surface::PixelRect>,
    /// The word buttons a desk pane's strip draws, where they are drawn.
    strip_words: Vec<(starcore::native_surface::PixelRect, panels::Word)>,
    /// The panes whose strip words are hit by pixels, and their words: a
    /// press on such a word's cell slot is not a press on the word.
    strip_panes: Vec<(Rect, Vec<panels::Word>)>,
    pub(super) viewport: Option<Viewport>,
    preserved_preview: Option<(u16, u16)>,
    pointer_capture: Option<starcore::terminal_graphics::placement::Placement>,
    pub(super) audio_pointer_held: bool,
    video_capable: bool,
    video_player: bool,
    original_media: bool,
    video_mode: u8,
    video_fullscreen: Option<bool>,
    video_overlay_at: Option<Instant>,
    video_overlay_visible: bool,
    video_picker: Option<bool>,
    video_picker_index: usize,
    video_picker_rect: Option<Rect>,
    video_picker_controls: Option<crate::video_transport::Client>,
    video_picker_request: Option<crate::video_transport::Request>,
    video_subtitle_input: Option<String>,
    direct_play: Option<PathBuf>,
    direct_fullscreen: bool,
    local_media: bool,
    pub(super) audio_relay_capable: bool,
    pub(super) audio_local: bool,
    pub(super) audio_epoch: Option<u64>,
    video: Option<starcore::terminal_graphics::media::Host>,
    video_sequence: u64,
    loading_phase: Option<usize>,
    video_unmuted_volume: Option<u8>,
    video_scrub: Option<VideoScrub>,
    video_path: Option<PathBuf>,
    video_pending: Option<PathBuf>,
    video_expanded: Option<Option<u16>>,
    video_timeline: Option<Rect>,
    video_controls: Option<crate::video_transport::Client>,
    video_control_rect: Option<Rect>,
    video_control_request: Option<crate::video_transport::Request>,
    image_source: Option<Arc<RgbaImage>>,
    image_document: Option<(String, u64)>,
    image_sequence: u64,
    pub(super) image_zoom: Option<u16>,
    image_id: Option<String>,
    thumbnail: Option<starcore::terminal_graphics::assets::Thumbnailer>,
    image: Option<(String, String)>,
    audio_images: std::collections::HashMap<String, String>,
    rendered_version: u64,
    drag: Option<Drag>,
    resize_handle: Option<starcore::native_surface::PixelRect>,
    authorization: Option<Authorization>,
    pub(super) wire: Option<crossbeam_channel::Receiver<wire_dnd::Outgoing>>,
}
impl State {
    pub(super) fn can_play_video(&self) -> bool {
        self.video_capable
    }
    pub(super) fn drag_sources(&self) -> Option<(usize, Vec<PathBuf>)> {
        self.drag.as_ref().map(|d| (d.stack, d.sources.clone()))
    }
    pub(super) fn drag_regions(&self) -> Option<&Regions> {
        self.drag.as_ref().and_then(|drag| drag.regions.as_ref())
    }
    pub(super) fn supports_dropdown(&self) -> bool {
        self.uses_pixel_layout() && self.authorization.is_none()
            && self.viewport.is_some_and(|v| v.width >= 180 && v.height >= 232)
    }
    pub(super) fn uses_pixel_layout(&self) -> bool {
        self.pixel_layout && self.padded_chrome && self.surface_mode && !self.cell_mode
    }
}
struct Drag {
    regions: Option<Regions>,
    origin: (u16, u16),
    stack: usize,
    sources: Vec<PathBuf>,
    started: bool,
    desktop: bool,
}
struct Authorization {
    op: OpId,
    child: std::process::Child,
    input: std::process::ChildStdin,
    secret: Vec<u8>,
}
impl Drop for Authorization {
    fn drop(&mut self) {
        self.secret.fill(0);
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct VideoScrub {
    track: Rect,
    position: f64,
    paused: bool,
}

fn hex(rgb: starcore::theme::color::Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb.r, rgb.g, rgb.b)
}
fn color(c: starcore::ratatui::style::Color, fallback: &str) -> String {
    match c {
        starcore::ratatui::style::Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
        _ => fallback.into(),
    }
}
/// The pixels between a desktop pane's title row and its contents.
const DESK_TITLE_GAP: u16 = 4;

/// Pixel presentation keeps controller cells as logical coordinates only. The
/// renderer and pointer adapter share these placements, including modal layers.
fn pixel_placements(
    regions: &Regions,
    commander: bool,
    v: Viewport,
    desk: bool,
    outline: bool,
    bottom_inset: u16,
) -> Vec<starcore::terminal_graphics::placement::Placement> {
    use starcore::native_surface::{Metrics, PixelRect as R};
    use starcore::terminal_graphics::placement::{self, Placement};
    let cw = (v.width / u32::from(v.columns)).max(1) as u16;
    let ch = (v.height / u32::from(v.rows)).max(1) as u16;
    let metrics = Metrics::from_cell(cw, ch);
    // Desktop chrome draws its own bevels and wants them close together; the
    // rack's roomier insets would leave bands of bare window face.
    let (inset, gap, sidebar, status) = if desk {
        (4, crate::ui::desk::GUTTER, crate::ui::desk::SIDEBAR, 28)
    } else {
        (metrics.inset, metrics.gap, 164, 28)
    };
    let gap = if regions.adaptive { 1 } else { gap };
    let status = if regions.adaptive {
        40
    } else if outline || !desk {
        40 - bottom_inset
    } else {
        status
    };
    // Kitty owns the space outside the terminal grid. Use the full app
    // background, keeping padding inside panels rather than around the frame.
    let sidebar_width = if regions.workspace_sidebar { sidebar } else { 0 };
    let sidebar_gap = if regions.workspace_sidebar { gap } else { 0 };
    let area = R::new(
        sidebar_width + sidebar_gap,
        0,
        (v.width as u16).saturating_sub(sidebar_width + sidebar_gap),
        v.height as u16,
    );
    let mut sources = Vec::new();
    if let Some(tabs) = regions.tabs.filter(|_| !regions.workspace_sidebar) {
        sources.push(tabs);
    }
    let flexible = sources.len();
    let preview = regions.rect_of(ModuleId::Preview);
    let operations = regions.rect_of(ModuleId::Operations);
    let stack = regions.rect_of(ModuleId::Stack);
    sources.push(stack);
    if !preview.is_empty() {
        sources.push(preview);
    }
    if !operations.is_empty() {
        sources.push(operations);
    }
    sources.push(regions.status);
    let mut heights: Vec<_> = sources
        .iter()
        .map(|r| {
            if *r == regions.status {
                if r.height == 4 { 39 + status } else { status }
            } else if Some(*r) == regions.tabs {
                // Comfortable label/control height without an extra outer top margin.
                if r.height >= 5 {
                    r.height.saturating_mul(ch)
                } else if outline {
                    48
                } else {
                    28
                }
            } else if r.height == 2 {
                metrics.control
            } else {
                r.height.saturating_mul(ch)
            }
        })
        .collect();
    let mut player = None;
    if regions.audio_active {
        if let Some(index) = sources.iter().position(|r| *r == preview) {
            let body = audio_body_with(preview, desk);
            if preview.height >= 6 && body.height > 0 {
                // AMP's full player is 230 logical pixels tall (460 at 2x).
                // Logical terminal rows are not physical rack rows: reserving
                // nine of them used to force AMP into its compact fallback.
                // Include the host title/insets using the same row projection
                // as Placement::row_edge, rather than stretching AMP's output.
                let density = if ch >= 32 && area.width >= 1472 && area.height >= 600 {
                    2
                } else {
                    1
                };
                let player_height = 230u32 * density;
                let requested = (player_height * u32::from(preview.height - 3))
                    .div_ceil(u32::from(body.height)) as u16
                    + 2 * inset
                    + gap;
                let other_rows: u16 = heights
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i != index && *i != flexible)
                    .map(|(_, h)| *h)
                    .sum();
                // Small windows keep a usable browser and AMP's supported
                // compact player; normal windows get the standalone artwork.
                let available = area
                    .height
                    .saturating_sub(other_rows + gap * (sources.len() as u16 - 1) + 200);
                heights[index] = requested.min(available.max(metrics.control));
                player = Some(index);
            }
        }
    }
    // Share one row pitch across panes so resizing Preview doesn't change
    // the toolbar. Period desktops distribute whole-row rounding into gaps.
    // Outline keeps fixed dividers and rounds at the pane boundaries.
    let mut gaps = vec![gap; sources.len().saturating_sub(1)];
    let tab_divider = outline && flexible == 1;
    if tab_divider {
        gaps[0] = 1;
    }
    let mut toolbar_room = 0;
    let mut gridded = false;
    if desk {
        let pad = 2 * inset + DESK_TITLE_GAP;
        let grid: Vec<usize> = (0..sources.len())
            .filter(|i| {
                let r = sources[*i];
                r.height >= 6 && Some(r) != regions.tabs && r != regions.status
                    && Some(*i) != player
            })
            .collect();
        let weight = |i: usize| {
            u32::from(sources[i].height - 3)
                + if i == flexible { u32::from(regions.browser_spare) } else { 0 }
        };
        let rows: u32 = grid
            .iter()
            .map(|i| weight(*i))
            .sum();
        let fixed: u32 = (0..sources.len())
            .filter(|i| !grid.contains(i))
            .map(|i| u32::from(heights[i]))
            .sum::<u32>()
            + gaps.iter().copied().map(u32::from).sum::<u32>()
            + u32::from(pad) * grid.len() as u32;
        // Reserve a stable toolbar height before distributing whole list rows.
        let extra = if outline && grid.contains(&flexible) && area.height >= 360 { if regions.studio { 42 } else { 26 } } else { 0 };
        let room = u32::from(area.height).saturating_sub(fixed + extra);
        if rows > 0 && room / rows >= 12 {
            let unit = room / rows;
            let mut slack = (room - unit * rows) as u16;
            // Outline keeps its gutters fixed. Round cumulative row edges
            // so leftover pixels stay in the lists, even in very tall windows.
            let mut row = 0;
            for i in &grid {
                let count = weight(*i);
                let pixels = if outline {
                    (row + count) * room / rows - row * room / rows
                } else {
                    count * unit
                };
                heights[*i] = pad + pixels as u16;
                row += count;
            }
            if outline {
                slack = 0;
            }
            if grid.contains(&flexible) {
                toolbar_room = (slack / 3).min(12);
                slack -= toolbar_room;
                toolbar_room += extra as u16;
                heights[flexible] += toolbar_room;
            }
            // Balance changes the number of file rows, never their scale.
            // Reserve a usable Preview even at the bottom of the drag. Small
            // windows choose a tighter pitch once, using the largest file grid.
            if let Some(max_rows) = regions.balance_max_rows.filter(|_| {
                grid.contains(&flexible)
                    && grid.contains(&(flexible + 1))
                    && sources[flexible + 1] == preview
            }) {
                let total = heights[flexible] + heights[flexible + 1];
                let chrome = pad + toolbar_room;
                const MIN_PREVIEW_PX: u16 = 80;
                let pitch = (total.saturating_sub(chrome + MIN_PREVIEW_PX) / (max_rows - 3))
                    .min(layout::BALANCE_ROW_PX);
                if pitch >= 12 {
                    heights[flexible] = chrome + (stack.height - 3) * pitch;
                    heights[flexible + 1] = total - heights[flexible];
                }
            }
            let count = gaps.len() as u16;
            for (i, g) in gaps.iter_mut().enumerate() {
                *g += slack / count + u16::from((i as u16) < slack % count);
            }
            gridded = true;
        }
    }
    let mut targets = if gridded {
        let mut y = area.y;
        heights
            .iter()
            .enumerate()
            .map(|(i, height)| {
                let target = R::new(area.x, y, area.width, *height);
                y += height + gaps.get(i).copied().unwrap_or(0);
                target
            })
            .collect()
    } else {
        placement::column(area, gap, &heights, flexible)
    };
    if tab_divider && !gridded {
        // Compact fallback also joins the two rows without moving the list.
        let top = (targets[0].y + heights[0] + 1).min(targets[1].y);
        targets[0].height = top.saturating_sub(targets[0].y + 1);
        targets[1].height += targets[1].y - top;
        targets[1].y = top;
    }
    let mut result = Vec::new();
    if let Some(sidebar) = regions.tabs.filter(|_| regions.workspace_sidebar) {
        let bottom = targets
            .last()
            .map_or(area.height, |r| r.y.saturating_sub(gap));
        // The desktop's menu bar runs across the sidebar and the file pane, so
        // the sidebar's surface also covers the gap between them.
        let width = sidebar_width + if desk { sidebar_gap } else { 0 };
        result.push(Placement::new(sidebar.into(), R::new(0, 0, width, bottom)));
        if let Some(status) = targets.last_mut() {
            status.x = 0;
            status.width = v.width as u16;
        }
    }
    for (source, target) in sources.into_iter().zip(targets) {
        if source.width == 0 || source.height == 0 || target.width == 0 || target.height == 0 {
            continue;
        }
        if commander && regions.compact_pane.is_none() && source == stack {
            // Outline draws the divider inside the file area. The shared
            // menu bar and its pointer mapping run across the entire width.
            let pane_gap = if outline { 0 } else { gap };
            for (pane, target) in placement::split(target, pane_gap)
                .into_iter()
                .enumerate()
            {
                result.push(Placement::new(pane_rect(source, pane).into(), target));
            }
        } else {
            result.push(Placement::new(source.into(), target));
        }
    }
    for p in &mut result {
        if p.source.height >= 6
            && Some(p.source) != regions.tabs.map(Into::into)
            && p.source != regions.status.into()
        {
            p.padding = Some(placement::PanelPadding {
                inset,
                // The row between a title strip and its contents.
                gap: if !desk {
                    gap
                } else if p.source.y == stack.y && p.source.height == stack.height && p.source.x < stack.right() {
                    DESK_TITLE_GAP + toolbar_room
                } else if outline && p.source == preview.into() && !regions.audio_active {
                    26
                } else {
                    DESK_TITLE_GAP
                },
            });
        }
    }
    result
}

fn append_modal_placements(
    placements: &mut Vec<starcore::terminal_graphics::placement::Placement>,
    v: Viewport,
    modals: &[Rect],
    overlay: &[Span],
) {
    use starcore::native_surface::PixelRect as R;
    use starcore::terminal_graphics::placement::Placement;
    let cw = (v.width / u32::from(v.columns)).max(1) as u16;
    let ch = (v.height / u32::from(v.rows)).max(1) as u16;
    for source in modals {
        if source.width == 0 || source.height == 0 {
            continue;
        }
        let parent = placements
            .iter()
            .rev()
            .find(|p| p.source.contains(source.x, source.y));
        let (x, y) = parent
            .map(|p| {
                (
                    p.target.x
                        + (u32::from(source.x - p.source.x) * u32::from(p.target.width)
                            / u32::from(p.source.width)) as u16,
                    p.target.y + p.row_edge(source.y - p.source.y).round() as u16,
                )
            })
            .unwrap_or((source.x.saturating_mul(cw), source.y.saturating_mul(ch)));
        let width = source.width.saturating_mul(cw).min(v.width as u16);
        let height = source.height.saturating_mul(ch).min(v.height as u16);
        placements.push(Placement {
            source: (*source).into(),
            target: R::new(
                // Mouse reports identify terminal cells. A menu row straddling
                // two cells can otherwise make its visible Copy action hit Move.
                (x.min(v.width as u16 - width) / cw) * cw,
                (y.min(v.height as u16 - height) / ch) * ch,
                width,
                height,
            ),
            padding: None,
            overlay: Some(
                overlay
                    .iter()
                    .filter(|s| s.y >= source.y && s.y < source.bottom())
                    .cloned()
                    .collect(),
            ),
        });
    }
}

pub(super) fn scrollbar(track: Rect, thumb: starcore::chrome::scrollbar::Thumb) -> Component {
    Component::Scrollbar {
        rect: track.into(),
        thumb: starcore::terminal_graphics::Rect {
            x: track.x,
            y: track.y.saturating_add(thumb.start),
            width: track.width,
            height: thumb.len,
        },
    }
}

fn key_code(code: &str) -> Option<KeyCode> {
    if let Some(text) = code.strip_prefix("char:") {
        let mut chars = text.chars();
        let c = chars.next()?;
        return chars.next().is_none().then_some(KeyCode::Char(c));
    }
    if let Some(number) = code.strip_prefix("f:") {
        return number.parse().ok().map(KeyCode::F);
    }
    Some(match code {
        "enter" => KeyCode::Enter,
        "escape" => KeyCode::Esc,
        "tab" => KeyCode::Tab,
        "backtab" => KeyCode::BackTab,
        "backspace" => KeyCode::Backspace,
        "delete" => KeyCode::Delete,
        "insert" => KeyCode::Insert,
        "left" => KeyCode::Left,
        "right" => KeyCode::Right,
        "up" => KeyCode::Up,
        "down" => KeyCode::Down,
        "home" => KeyCode::Home,
        "end" => KeyCode::End,
        "pageup" => KeyCode::PageUp,
        "pagedown" => KeyCode::PageDown,
        _ => return None,
    })
}
impl App {
    fn native_preview_close_pointer(
        &mut self,
        action: &str,
        button: u8,
        x: u16,
        y: u16,
        pixel: Option<[u32; 2]>,
        modifiers: u8,
    ) -> bool {
        if action != "down"
            || button != 0
            || modifiers != 0
            || self.overlays.is_open()
            || self.places.is_some()
            || self.tab_picker.is_some()
        {
            return false;
        }
        let state = self.graphical.as_ref().unwrap();
        if !state.uses_pixel_layout() {
            return false;
        }
        let Some(viewport) = state.viewport else {
            return false;
        };
        let [px, py] = pixel.unwrap_or([
            ((u32::from(x) * 2 + 1) * viewport.width) / (2 * u32::from(viewport.columns).max(1)),
            ((u32::from(y) * 2 + 1) * viewport.height) / (2 * u32::from(viewport.rows).max(1)),
        ]);
        let inside = |r: &starcore::native_surface::PixelRect| {
            px >= u32::from(r.x)
                && px < u32::from(r.x + r.width)
                && py >= u32::from(r.y)
                && py < u32::from(r.y + r.height)
        };
        if state.preview_close.as_ref().is_some_and(|close| inside(close)) {
            self.word_click(panels::Word::Close);
            self.repaint = true;
            return true;
        }
        if let Some(word) = state
            .strip_words
            .iter()
            .find(|(r, _)| inside(r))
            .map(|(_, word)| *word)
        {
            self.word_click(word);
            self.repaint = true;
            return true;
        }
        // A strip's words are drawn where its pixels put them, not over the
        // cells of their slots: a press on a slot alone only focuses.
        let slot = state.strip_panes.iter().find_map(|(rect, words)| {
            state
                .placements
                .iter()
                .find(|p| p.source == (*rect).into())
                .and_then(|p| p.pointer_pixels(px, py, false))
                .filter(|(sx, sy)| starcore::chrome::header::hit(*rect, words, *sx, *sy).is_some())
                .map(|_| *rect)
        });
        if let Some(rect) = slot {
            let regions = self.layout.last.as_ref().unwrap();
            if let Some(module) = regions.hit(rect.x, rect.y) {
                self.layout.focus_set(module);
            }
            return true;
        }
        if state.preview_close.is_none() {
            return false;
        }
        // The former cell-word slot is now empty header space. Do not leave
        // an invisible second Close target after moving the physical button.
        let regions = self.layout.last.as_ref().unwrap();
        let preview = regions.rect_of(ModuleId::Preview);
        let old_slot = state
            .placements
            .iter()
            .find(|p| p.source == preview.into())
            .and_then(|p| p.pointer_pixels(px, py, false))
            .is_some_and(|(sx, sy)| {
                starcore::chrome::header::hit(preview, &self.panel_words(ModuleId::Preview), sx, sy)
                    == Some(panels::Word::Close)
            });
        if old_slot {
            self.layout.focus_set(ModuleId::Preview);
        }
        old_slot
    }

    /// The player's physical canvas follows the painted pane, including its
    /// insets. AMP receives this allocation and owns every pixel inside it.
    pub(super) fn native_audio_target(
        &self,
        body: Rect,
    ) -> Option<starcore::native_surface::PixelRect> {
        use starcore::native_surface::PixelRect as R;
        let state = self.graphical.as_ref()?;
        if !state.uses_pixel_layout() || body.width == 0 || body.height == 0 {
            return None;
        }
        let regions = self.layout.last.as_ref()?;
        let viewport = state.viewport?;
        let placements = pixel_placements(regions, self.commander, viewport, self.theme.desktop_chrome(), self.layout.outline, self.graphical.as_ref().unwrap().rail.inset);
        let p = placements
            .iter()
            .find(|p| p.source == regions.rect_of(ModuleId::Preview).into())?;
        // Activation begins with a provisional origin-relative canvas. It is
        // not the painted preview allocation yet and must not be projected.
        if body.x < p.source.x
            || body.y < p.source.y
            || u32::from(body.right()) > u32::from(p.source.x) + u32::from(p.source.width)
            || u32::from(body.bottom()) > u32::from(p.source.y) + u32::from(p.source.height)
        {
            return None;
        }
        let x = |column: u16| {
            p.target.x
                + (u32::from(column - p.source.x) * u32::from(p.target.width)
                    / u32::from(p.source.width)) as u16
        };
        let y = |row: u16| p.target.y + p.row_edge(row - p.source.y).round() as u16;
        let (left, top) = (x(body.x), y(body.y));
        Some(R::new(
            left,
            top,
            (x(body.right()) - left).min(8192),
            (y(body.bottom()) - top).min(2048),
        ))
    }

    fn native_audio_pointer(
        &mut self,
        action: &str,
        button: u8,
        x: u16,
        y: u16,
        pixel: Option<[u32; 2]>,
    ) -> bool {
        if !self.audio_here()
            || !self.layout.preview_open
            || self.overlays.is_open()
            || self.places.is_some()
            || self.tab_picker.is_some()
        {
            return false;
        }
        let Some(state) = self.graphical.as_ref() else {
            return false;
        };
        let Some(viewport) = state.viewport else {
            return false;
        };
        let Some(regions) = self.layout.last.as_ref() else {
            return false;
        };
        let body = self.audio_body(regions.rect_of(ModuleId::Preview));
        let Some(placement) = state.placements.iter().find(|p| p.source == body.into()) else {
            return false;
        };
        let target = placement.target;
        let [px, py] = pixel.unwrap_or([
            (u32::from(x) * 2 + 1) * viewport.width / (u32::from(viewport.columns).max(1) * 2),
            (u32::from(y) * 2 + 1) * viewport.height / (u32::from(viewport.rows).max(1) * 2),
        ]);
        let inside = px >= u32::from(target.x)
            && py >= u32::from(target.y)
            && px < u32::from(target.x) + u32::from(target.width)
            && py < u32::from(target.y) + u32::from(target.height);
        let held = state.audio_pointer_held;
        if !inside && !(held && matches!(action, "drag" | "up")) {
            return false;
        }
        let local = [
            px.saturating_sub(u32::from(target.x))
                .min(u32::from(target.width.saturating_sub(1))) as u16,
            py.saturating_sub(u32::from(target.y))
                .min(u32::from(target.height.saturating_sub(1))) as u16,
        ];
        let pointer = match (action, button) {
            ("down", 0) => Some("left"),
            ("down", 2) => Some("right"),
            ("drag", 0) if held => Some("drag"),
            ("scroll_up", _) => Some("scroll_up"),
            ("scroll_down", _) => Some("scroll_down"),
            _ => None,
        };
        if action == "down" && button == 0 {
            self.graphical.as_mut().unwrap().audio_pointer_held = true;
        }
        if action == "up" {
            self.graphical.as_mut().unwrap().audio_pointer_held = false;
        }
        if let Some(button) = pointer {
            self.layout.focus_set(ModuleId::Preview);
            let sx = (u32::from(local[0]) * u32::from(body.width) / u32::from(target.width.max(1)))
                as u16;
            let sy = (u32::from(local[1]) * u32::from(body.height)
                / u32::from(target.height.max(1))) as u16;
            if let Err(error) = self.audio.pointer_at(sx, sy, button, Some(local)) {
                self.audio_error = Some(error);
            }
            self.repaint = true;
        }
        true
    }

    fn native_header_hotkeys(&self, module: ModuleId) -> bool {
        self.filter.is_none()
            && self.places.is_none()
            && self.tab_picker.is_none()
            && !self.overlays.is_open()
            && !self.g_pending
            && self.editor.is_none()
            && (module == ModuleId::Stack || self.layout.focus() == module)
    }
    #[cfg(feature = "native-window")]
    pub(crate) fn desktop_paste(&mut self) {
        let text = self.picker.is_some()
            || self.overlays.is_open()
            || self.filter.is_some()
            || self.places.is_some()
            || self.tab_picker.is_some()
            || self.layout.focus() != ModuleId::Stack
            || self.graphical.as_ref().is_some_and(|g| {
                g.authorization.is_some() || g.video_subtitle_input.is_some()
            });
        if text {
            if let Ok(text) = arboard::Clipboard::new().and_then(|mut c| c.get_text()) {
                self.input(Input::Paste { text });
            }
            return;
        }
        match arboard::Clipboard::new().and_then(|mut c| c.get().file_list()) {
            Ok(paths) if !paths.is_empty() && paths.iter().all(|p| p.is_absolute()) => {
                if self.core.state().yanked == paths {
                    self.core.send(Command::PasteHere);
                } else {
                    let dest = self.core.state().active_frame().dir.clone();
                    self.core.send(Command::QueueDrop { kind: OpKind::Copy, sources: paths, dest });
                }
            }
            _ => {
                self.note = Some(("No files on clipboard".into(), NoteLevel::Warning, Instant::now()));
                self.repaint = true;
            }
        }
    }

    pub(crate) fn enable_graphical(&mut self) {
        let (tx, rx) = crossbeam_channel::bounded(256);
        wire_dnd::graphical_output(tx);
        self.graphical = Some(State {
            wire: Some(rx),
            surface_mode: true,
            ..State::default()
        });
    }
    /// End this session once it has had no window for `grace`, counting from
    /// now: a window that never attaches does not keep it alive either.
    pub(crate) fn end_when_unattached(&mut self, grace: Duration) {
        let state = self.graphical.as_mut().unwrap();
        state.unattached_grace = Some(grace);
        state.unattached_since = Some(Instant::now());
    }
    /// Capture divider gestures before row, scrollbar, or file-drop hit testing.
    fn graphical_preview_resize(
        &mut self,
        action: &str,
        button: u8,
        pixel: Option<[u32; 2]>,
        x: u16,
        y: u16,
    ) -> bool {
        let state = self.graphical.as_ref().unwrap();
        if !state.uses_pixel_layout() {
            return false;
        }
        let Some(v) = state.viewport else {
            return false;
        };
        let [px, py] = pixel.unwrap_or([
            (u32::from(x) * 2 + 1) * v.width / (u32::from(v.columns).max(1) * 2),
            (u32::from(y) * 2 + 1) * v.height / (u32::from(v.rows).max(1) * 2),
        ]);
        if self.layout.preview_resize.is_some() {
            if matches!(action, "drag" | "up") {
                if self.layout.resize_preview(py as i32) {
                    self.repaint = true;
                }
                if action == "up" {
                    self.layout.preview_resize = None;
                }
            }
            return true;
        }
        if action != "down"
            || button != 0
            || state.drag.is_some()
            || self.bars.held().is_some()
            || self.overlays.is_open()
            || self.places.is_some()
            || self.tab_picker.is_some()
        {
            return false;
        }
        let hit = state.resize_handle.is_some_and(|r| {
            px >= u32::from(r.x)
                && px < u32::from(r.x) + u32::from(r.width)
                && py >= u32::from(r.y)
                && py < u32::from(r.y) + u32::from(r.height)
        });
        if !hit {
            return false;
        }
        self.layout.begin_preview_resize(
            py as i32,
            (v.height / u32::from(v.rows.max(1))).max(1) as i32,
        )
    }

    fn graphical_pointer(&mut self, action: &str, button: u8, x: u16, y: u16, modifiers: u8) {
        if let Some(g) = &mut self.graphical {
            let hovered = self.commander && !self.overlays.is_open()
                && self.places.is_none() && self.tab_picker.is_none()
                && g.rack_hits.iter().any(|(r, hit)| matches!(hit, RackHit::SwapPanes)
                    && r.contains((x, y).into()));
            if hovered != g.swap_hovered {
                g.swap_hovered = hovered;
                self.repaint = true;
            }
        }
        if action == "down" && self.video_words().is_some() {
            tracing::debug!(x, y, button, preview = ?self.layout.last.as_ref().map(|r| r.rect_of(ModuleId::Preview)), words = ?self.layout.last.as_ref().map(|r| starcore::chrome::header::slots(r.rect_of(ModuleId::Preview), &self.panel_words(ModuleId::Preview))), "Video preview pointer");
        }
        if self.video_pointer(action, button, x, y) {
            return;
        }
        if action == "down"
            && button == 0
            && modifiers == 0
            && !self.overlays.is_open()
            && self.places.is_none()
            && self.tab_picker.is_none()
            && self
                .graphical
                .as_ref()
                .is_some_and(|g| g.uses_pixel_layout())
        {
            let hit = self
                .graphical
                .as_ref()
                .unwrap()
                .rack_hits
                .iter()
                .find(|(r, _)| r.contains((x, y).into()))
                .map(|(_, hit)| *hit);
            if let Some(hit) = hit {
                if self.commander && matches!(hit, RackHit::Word(_)) {
                    if let Some(regions) = self
                        .layout
                        .last
                        .as_ref()
                        .filter(|r| r.rect_of(ModuleId::Stack).contains((x, y).into()))
                    {
                        self.focus_pane(regions.pane_at(x, y));
                    }
                }
                self.rack_click(hit);
                self.repaint = true;
                return;
            }
            let breadcrumb = self
                .graphical
                .as_ref()
                .unwrap()
                .breadcrumb_hits
                .iter()
                .find(|(rect, _, _)| rect.contains((x, y).into()))
                .cloned();
            if let Some((_, pane, target)) = breadcrumb {
                let current = if self.commander {
                    &self.panes[pane].dir
                } else {
                    &self.view.active_dir
                };
                let navigate = *current != target;
                if self.commander {
                    self.focus_pane(pane);
                }
                if navigate {
                    self.core.send(Command::Push(target));
                }
                self.repaint = true;
                return;
            }
            if self.rack_background_click(x, y) {
                self.repaint = true;
                return;
            }
        }
        if modifiers == starcore::crossterm::event::KeyModifiers::CONTROL.bits()
            && matches!(action, "scroll_up" | "scroll_down")
            && self
                .layout
                .last
                .as_ref()
                .is_some_and(|r| r.hit(x, y) == Some(ModuleId::Preview))
            && matches!(self.view.preview.as_deref(), Some(Preview::Image { .. }))
            && !self.overlays.is_open()
            && self.places.is_none()
            && self.tab_picker.is_none()
        {
            self.zoom_preview_image(if action == "scroll_up" { 1 } else { -1 });
            return;
        }
        let button = match button {
            1 => MouseButton::Right,
            2 => MouseButton::Middle,
            _ => MouseButton::Left,
        };
        let modifiers = starcore::crossterm::event::KeyModifiers::from_bits_truncate(modifiers);
        if action == "down"
            && button == MouseButton::Left
            && modifiers.is_empty()
            && self.places.is_none()
            && self.tab_picker.is_none()
            && !self.overlays.is_open()
            && self.bars.held().is_none()
        {
            if let Some((stack, sources)) = self.dnd_sources(i32::from(x), i32::from(y)) {
                self.graphical.as_mut().unwrap().drag = Some(Drag {
                    regions: self.layout.last.clone(),
                    origin: (x, y),
                    stack,
                    sources,
                    started: false,
                    desktop: false,
                });
            }
        }
        if self.dnd.drag_active && matches!(action, "scroll_up" | "scroll_down") {
            self.dnd_scroll_destination(x, y, if action == "scroll_down" { 3 } else { -3 });
            return;
        }
        // Once Kitty takes ownership, its OSC 72 release is authoritative.
        // A parallel ordinary mouse release must not queue another copy.
        if self
            .graphical
            .as_ref()
            .unwrap()
            .drag
            .as_ref()
            .is_some_and(|d| d.desktop)
        {
            return;
        }
        if action == "drag" || action == "up" || action.starts_with("scroll") {
            if let Some(mut drag) = self.graphical.as_mut().unwrap().drag.take() {
                if matches!(action, "drag" | "up") && (drag.started || drag.origin != (x, y)) {
                    drag.started = true;
                    self.dnd.drag_active = true;
                    self.dnd.offer = Some(wire_dnd::Offer {
                        sources: drag.sources.clone(),
                        uri_text: String::new(),
                        source_stack: drag.stack,
                        source_tab: self.core.state().tabs.active().id,
                    });
                    self.dnd.hover = self.dnd_target(i32::from(x), i32::from(y));
                    self.dnd.hover_coords = Some((x, y));
                    self.dnd.hover_allowed = 1;
                }
                if action == "up" {
                    if drag.started {
                        if let Some(dest) = self.dnd_target(i32::from(x), i32::from(y)) {
                            self.dnd.choice = Some(wire_dnd::Choice {
                                dest,
                                own_sources: Some(drag.sources),
                                internal: true,
                                allowed: 3,
                                mime_index: None,
                                remote: false,
                                terminal_drop_open: false,
                            });
                            self.overlays.open_drop((x, y));
                            self.repaint = true;
                        }
                        self.dnd.drag_active = false;
                        self.dnd.offer = None;
                        self.dnd.hover = None;
                        self.dnd.hover_coords = None;
                        self.dnd_edge = None;
                        return;
                    }
                } else {
                    let consumed = drag.started;
                    self.graphical.as_mut().unwrap().drag = Some(drag);
                    if consumed {
                        return;
                    }
                }
            }
        }
        let kind = match action {
            "down" => MouseEventKind::Down(button),
            "up" => MouseEventKind::Up(button),
            "drag" => MouseEventKind::Drag(button),
            "move" => MouseEventKind::Moved,
            "scroll_up" => MouseEventKind::ScrollUp,
            "scroll_down" => MouseEventKind::ScrollDown,
            "scroll_left" => MouseEventKind::ScrollLeft,
            "scroll_right" => MouseEventKind::ScrollRight,
            _ => return,
        };
        self.mouse(MouseEvent {
            kind,
            column: x,
            row: y,
            modifiers,
        });
    }
    fn graphical_tree(
        &mut self,
        scene: &mut Scene,
        regions: &Regions,
        viewport: Viewport,
        modal: bool,
    ) {
        if !self.graphical.as_ref().unwrap().uses_pixel_layout()
            || !self.layout.preview_open
            || self.editor.is_some()
        {
            return;
        }
        let Some(Preview::Dir(tree)) = self.view.preview.as_deref() else {
            return;
        };
        let rows = panels::preview::dir_lines(tree);
        let outer = regions.rect_of(ModuleId::Preview);
        let content = panels::preview::content_rect(outer);
        if content.width == 0 || content.height == 0 {
            return;
        }
        let placements = pixel_placements(regions, self.commander, viewport, self.theme.desktop_chrome(), self.layout.outline, self.graphical.as_ref().unwrap().rail.inset);
        let Some(p) = placements.iter().find(|p| p.source == outer.into()) else {
            return;
        };
        let height = (p.row_edge(content.bottom() - outer.y) - p.row_edge(content.y - outer.y))
            .floor()
            .max(1.) as u16;
        let width = (f32::from(content.width) * f32::from(p.target.width)
            / f32::from(p.source.width))
        .floor()
        .max(1.) as u16;
        let cell = (
            (viewport.width / u32::from(viewport.columns).max(1)).max(1) as u16,
            (viewport.height / u32::from(viewport.rows).max(1)).max(1) as u16,
        );
        let (surface, scroll, visible) = match self.theme.rack.desk() {
            Some(d) => rack_scene::desk_tree(&rows, self.preview_scroll, (width, height), &d),
            None => native_tree_surface(
                &rows,
                self.preview_scroll,
                (width, height),
                cell,
                &self.theme,
            ),
        };
        self.preview_scroll = scroll;
        scene.components.push(Component::Surface {
            rect: content.into(),
            surface,
        });
        if !modal {
            if let Some(track) = self.bars.track_of(Bar::Preview) {
                self.bars.record_viewport(
                    Bar::Preview,
                    track,
                    rows.len() as u32,
                    scroll as u32,
                    visible as u32,
                );
            }
        }
    }

    fn graphical_image(&mut self, scene: &mut Scene, regions: &Regions) {
        if self.editor.is_some() || self.audio_here() || !self.layout.preview_open {
            return;
        }
        if self
            .graphical
            .as_ref()
            .is_some_and(|state| state.video_pending.is_some() || state.direct_play.is_some())
        {
            // Retire the previous movie/poster while the next file is opening,
            // so its live image layer cannot obscure the storage indicator.
            return;
        }
        let details = self.movie_details_preview();
        let showing_details = details.is_some();
        let pdf = matches!(self.view.preview.as_deref(), Some(Preview::Document(d)) if matches!(d.kind.as_str(), "PDF" | "Comic book"));
        let document = match self.view.preview.as_deref() {
            Some(Preview::Document(d)) if matches!(d.kind.as_str(), "PDF" | "Comic book") => d
                .extension
                .as_ref()
                .map(|info| (info.provider.clone(), info.session)),
            _ => None,
        };
        let source = match details.as_ref().or(self.view.preview.as_deref()) {
            Some(Preview::Video { poster, .. }) => Some(Arc::clone(&poster.pixels)),
            Some(Preview::Image { data, .. }) => Some(Arc::clone(data)),
            Some(Preview::Document(d)) => d.image.clone(),
            _ => None,
        };
        let mut movie_body = video_image_body(
            regions.rect_of(ModuleId::Preview),
            self.graphical.as_ref().unwrap().uses_pixel_layout(),
        );
        // Keep the crop independent of transport visibility. CORE composites
        // the controls above the live layer using a separate placement.
        if self.layout.outline && !regions.studio && self.graphical.as_ref()
            .is_some_and(|state| state.video.is_some())
        {
            movie_body = video_body(regions.rect_of(ModuleId::Preview), true);
        }
        let mut movie_zoom = 100;
        if self.layout.outline && !showing_details && !movie_body.is_empty() {
            if let Some(Preview::Video { poster, metadata, .. }) = self.view.preview.as_deref() {
                if let Some(mut placement) = scene.placements.iter()
                    .find(|p| p.source == regions.rect_of(ModuleId::Preview).into()).cloned()
                {
                    balance_video_padding(&mut placement);
                    let bounds = |rect| rack_scene::pixel_bounds(rect, (1, 1), std::slice::from_ref(&placement));
                    let source = f64::from(poster.width.max(1)) / f64::from(poster.height.max(1));
                    if regions.studio && movie_body.height >= 18 {
                        use starcore::native_surface::{PixelRect as R, Surface};
                        use crate::ui::desk::{label, FONT};
                        let available = bounds(movie_body);
                        let spare = f64::from(available.height) - f64::from(available.width) / source;
                        let rows = (spare * f64::from(movie_body.height) / f64::from(available.height.max(1)))
                            .round().clamp(5., f64::from(movie_body.height / 2)) as u16;
                        movie_body.height -= rows;
                        let info = Rect::new(movie_body.x, movie_body.bottom(), movie_body.width, rows);
                        let area = bounds(info);
                        let (w, h) = (area.width.max(1), area.height.max(1));
                        let mut surface = Surface::new(w, h, hex(self.theme.panel_bg)).with_bundled_ui_text();
                        let secs = poster.duration as u64;
                        let mut lines = vec![
                            ("Picture", format!("{} × {}", poster.width, poster.height)),
                            ("Duration", format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)),
                            ("Audio", if poster.audio { "Available" } else { "None" }.to_owned()),
                        ];
                        lines.extend(metadata.fields.iter().take(5).map(|f| (f.label.as_str(), f.value.clone())));
                        let pitch = (h / (lines.len() as u16 + 1)).clamp(18, 32);
                        if w > 160 && h >= pitch {
                            label(&mut surface, R::new(14, 0, w - 28, pitch), "Media details", self.theme.accent, FONT, true);
                            for (i, (key, value)) in lines.into_iter().enumerate() {
                                let y = (i as u16 + 1) * pitch;
                                if y + pitch > h { break; }
                                label(&mut surface, R::new(14, y, 100, pitch), key, self.theme.dim, FONT, false);
                                label(&mut surface, R::new(120, y, w - 134, pitch), value, self.theme.panel_fg, FONT, false);
                            }
                        }
                        scene.components.push(Component::Surface { rect: info.into(), surface });
                    }
                    // Centre-crop only the embedded Playtronics preview. Fullscreen
                    // continues to present the entire frame.
                    let target = bounds(movie_body);
                    // Live Kitty layers round both edges inward to whole
                    // terminal cells. Measure the crop on that same target.
                    let v = scene.viewport;
                    let extent = |start: u16, size: u16, pixels: u32, cells: u16| {
                        let pitch = f64::from(pixels) / f64::from(cells.max(1));
                        let first = (f64::from(start) / pitch).ceil();
                        let last = ((f64::from(start) + f64::from(size)) / pitch).floor();
                        ((last - first) * pitch).max(1.)
                    };
                    let ratio = if self.graphical.as_ref().unwrap().video.is_some() {
                        extent(target.x, target.width, v.width, v.columns)
                            / extent(target.y, target.height, v.height, v.rows) / source
                    } else {
                        f64::from(target.width.max(1)) / f64::from(target.height.max(1)) / source
                    };
                    movie_zoom = (100. * ratio.max(1. / ratio)).ceil().clamp(100., 400.) as u16;
                }
            }
        }
        let rack_image = !self.layout.outline
            && self.graphical.as_ref().unwrap().uses_pixel_layout()
            && layout::rack_browser(regions)
            && regions.rect_of(ModuleId::Preview).height >= 14
            && matches!(self.view.preview.as_deref(), Some(Preview::Image { .. }));
        let state = self.graphical.as_mut().unwrap();
        if let Some((id, png)) = state
            .thumbnail
            .as_ref()
            .and_then(|worker| worker.output.try_iter().last())
        {
            if state.image_id.as_ref() == Some(&id) {
                state.image = Some((id, png));
            }
        }
        let changed = match (&state.image_source, &source) {
            (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
            (None, None) => false,
            _ => true,
        };
        if changed {
            // Older frontends receive individual frames. Keep the last ready
            // frame visible while its replacement is encoded on the worker.
            let same_document = document.is_some() && document == state.image_document;
            if source.is_none()
                || (!same_document && (state.animated_images || self.preview_animation.is_none()))
            {
                state.image = None;
            }
            state.image_document = document;
            state.image_id = None;
            state.image_source = source.clone();
            if let Some(source) = source {
                state.image_sequence += 1;
                let id = format!("preview-{}", state.image_sequence);
                state.image_id = Some(id.clone());
                let worker = state.thumbnail.get_or_insert_with(Default::default);
                if let Some((animation, _, _)) = &self.preview_animation {
                    if state.animated_images {
                        worker.request_animation(id, Arc::clone(animation));
                    } else {
                        worker.request(id, source);
                    }
                } else if pdf {
                    worker.request_raster(id, source);
                } else {
                    worker.request(id, source);
                }
            }
        }

        if let Some(video) = &state.video {
            let rect = movie_body;
            scene.components.push(Component::Image {
                rect: rect.into(),
                id: format!("video-{}-{}", video.session, video.generation),
                png: None,
                zoom: movie_zoom,
                scale: starcore::terminal_graphics::protocol::ImageScale::Smooth,
            });
            return;
        }
        if let Some((id, png)) = &state.image {
            let mut rect = panels::preview::content_rect(regions.rect_of(ModuleId::Preview));
            if rack_image {
                rect = rack_scene::image_rect(regions.rect_of(ModuleId::Preview));
            } else if pdf {
                // Start at the top of the document body; reserve only the
                // bottom caption row, matching the cell reader's placement.
                rect = panels::preview::body(regions.rect_of(ModuleId::Preview));
                rect.height = rect.height.saturating_sub(1);
            } else if showing_details {
                rect = panels::preview::movie_card_rects(rect).0;
            } else if matches!(self.view.preview.as_deref(), Some(Preview::Video { .. })) {
                rect = movie_body;
            }
            scene.components.push(Component::Image {
                rect: rect.into(),
                id: id.clone(),
                png: Some(png.clone()),
                zoom: if matches!(self.view.preview.as_deref(), Some(Preview::Video { .. })) {
                    movie_zoom
                } else if showing_details || pdf {
                    100
                } else {
                    state.image_zoom.unwrap_or(100)
                },
                scale: match if showing_details || pdf {
                    crate::config::Scale::Smooth
                } else {
                    self.cfg.preview.image_scale
                } {
                    crate::config::Scale::One => {
                        starcore::terminal_graphics::protocol::ImageScale::One
                    }
                    crate::config::Scale::Pixels => {
                        starcore::terminal_graphics::protocol::ImageScale::Pixels
                    }
                    crate::config::Scale::Smooth => {
                        starcore::terminal_graphics::protocol::ImageScale::Smooth
                    }
                },
            });
        }
    }
}
fn native_tree_surface(
    rows: &[String],
    scroll: usize,
    size: (u16, u16),
    cell: (u16, u16),
    theme: &Theme,
) -> (starcore::native_surface::Surface, usize, usize) {
    use starcore::native_surface::{Metrics, PixelRect as R, Primitive, Surface};
    let (width, height) = size;
    // The file list above is drawn at twelve pixels; a tree that followed the
    // terminal's cell size would be visibly larger than the list it previews.
    let font = Metrics::from_cell(cell.0, cell.1).font.min(12);
    let row_height = ((f32::from(font) * 1.2).ceil() as u16 + 1).max(1);
    let visible = usize::from(height / row_height).clamp(1, 128);
    let scroll = scroll.min(rows.len().saturating_sub(visible));
    let mut surface = Surface::new(width, height, hex(theme.panel_bg));
    let branch_color = hex(theme.dim);
    for (index, line) in rows.iter().skip(scroll).take(visible).enumerate() {
        let y = index as u16 * row_height;
        let h = row_height.min(height.saturating_sub(y));
        if h == 0 {
            break;
        }
        let mut x = 0u16;
        let mut prefix = 0;
        for c in line.chars() {
            if !matches!(c, '│' | '├' | '└' | '─' | ' ') || x + cell.0 > width {
                break;
            }
            let center = x + cell.0 / 2;
            let middle = y + h / 2;
            if matches!(c, '│' | '├' | '└') {
                surface.fill(
                    R::new(center, y, 1, if c == '└' { h / 2 + 1 } else { h }),
                    &branch_color,
                    0,
                );
            }
            if matches!(c, '├' | '└' | '─') {
                let start = if c == '─' { x } else { center };
                surface.fill(
                    R::new(start, middle, x + cell.0 - start, 1),
                    &branch_color,
                    0,
                );
            }
            prefix += c.len_utf8();
            x += cell.0;
        }
        if x < width {
            surface.nodes.push(Primitive::Text {
                rect: R::new(x, y, width - x, h),
                text: line[prefix..].into(),
                color: hex(theme.row_fg),
                size: font,
                bold: false,
                mono: true,
            });
        }
    }
    (surface, scroll, visible)
}

fn breadcrumb_detail(view: &panels::stack::View<'_>) -> String {
    format!(
        "{}{}",
        if view.truncated { " (truncated)" } else { "" },
        view.filter.map(|f| format!("  /{f}")).unwrap_or_default()
    )
}
fn breadcrumb_detail_width(view: &panels::stack::View<'_>) -> u16 {
    starcore::wrap::width_of(&breadcrumb_detail(view))
}

/// Breadcrumb layout is shared by painting and pointer hit testing.
fn breadcrumb_slots(
    area: Rect,
    path: &std::path::Path,
    home: &std::path::Path,
) -> Vec<(Rect, String, PathBuf)> {
    let mut parts = if crate::fold::location::is_archive(path) {
        let mut locations = vec![];
        let mut location = crate::fold::location::Location::from_key(path).ok();
        while let Some(current) = location {
            let key = current.key();
            let label = if key == home {
                "~".into()
            } else {
                key.file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "/".into())
            };
            locations.push((label, key.clone()));
            if key == home {
                break;
            }
            location = current.parent();
        }
        locations.reverse();
        locations
    } else {
        let (mut target, first, rest) = if let Ok(rest) = path.strip_prefix(home) {
            (home.to_path_buf(), "~".to_owned(), rest)
        } else {
            (
                PathBuf::from("/"),
                "/".to_owned(),
                path.strip_prefix("/").unwrap_or(path),
            )
        };
        let mut parts = vec![(first, target.clone())];
        for part in rest.components() {
            target.push(part.as_os_str());
            parts.push((
                part.as_os_str().to_string_lossy().into_owned(),
                target.clone(),
            ));
        }
        parts
    };
    let width = |parts: &[(String, PathBuf)]| -> usize {
        parts
            .iter()
            .map(|(label, _)| usize::from(starcore::wrap::width_of(label)))
            .sum::<usize>()
            + parts
                .iter()
                .take(parts.len().saturating_sub(1))
                .map(|(label, _)| if label == "/" { 1 } else { 3 })
                .sum::<usize>()
    };
    let mut collapsed = false;
    while parts.len() > 1 && width(&parts) + usize::from(collapsed) * 4 > usize::from(area.width) {
        parts.remove(0);
        collapsed = true;
    }
    if collapsed && area.width > 4 {
        let parent = crate::fold::location::Location::from_key(&parts[0].1)
            .ok()
            .and_then(|l| l.parent())
            .map(|l| l.key())
            .unwrap_or_else(|| std::path::PathBuf::from("/"));
        parts.insert(0, ("…".into(), parent));
    }
    let mut x = area.x;
    let mut slots = Vec::new();
    for (label, path) in parts {
        let width = starcore::wrap::width_of(&label).min(area.right().saturating_sub(x));
        if width == 0 {
            break;
        }
        let gap = if label == "/" { 1 } else { 3 };
        slots.push((
            Rect::new(x, area.y, width, 1),
            panels::fit(&label, width),
            path,
        ));
        x = x.saturating_add(width).saturating_add(gap);
    }
    slots
}

// Pixel movies have their own details/timeline below the picture.
// Keep the legacy metadata row for clients using cell geometry.
fn video_image_body(area: Rect, pixel_layout: bool) -> Rect {
    let mut body = video_body(area, pixel_layout);
    let controls = body.height >= 6;
    body.height = body.height.saturating_sub(if controls { 4 } else { 2 });
    // Match the header's gap with a row above playback details.
    if pixel_layout && controls {
        body.height = body.height.saturating_sub(1);
    }
    body
}

fn balance_video_padding(p: &mut starcore::terminal_graphics::placement::Placement) {
    if let Some(padding) = &mut p.padding {
        if p.source.height >= 8 {
            // The movie panel adds four pixels to the shared inset, and
            // the controls add another four pixels of border spacing.
            padding.inset = padding.inset.saturating_add(8);
            padding.gap = ((f32::from(p.target.height) - 2. * f32::from(padding.inset))
                / f32::from(p.source.height - 2))
            .round()
            .max(1.) as u16;
        }
    }
}

fn video_body(area: Rect, pixel_layout: bool) -> Rect {
    if pixel_layout {
        let mut body = panels::preview::body(area);
        // Pixel placement already supplies the bottom border inset. The
        // cell frame's extra blank footer row would add a second inset.
        if area.height >= 8 && starcore::chrome::frame::extra_rows() > 0 {
            body.height = body.height.saturating_add(1);
        }
        body
    } else {
        panels::preview::content_rect(area)
    }
}

/// Pixel size of the title-strip words (Places, Filter, Actions, Help) and
/// of the mnemonic drawn over them. Ten was thin and hard to read on light
/// themes.
pub(super) const NAV_TEXT: u16 = 12;

fn native_mnemonic(
    surface: &mut starcore::native_surface::Surface,
    rect: starcore::native_surface::PixelRect,
    label: &str,
    mnemonic: Option<(char, u16)>,
    enabled: bool,
    color: &str,
) {
    let Some((key, offset)) = mnemonic.filter(|_| enabled) else {
        return;
    };
    if !label
        .chars()
        .nth(usize::from(offset))
        .is_some_and(|ch| ch.eq_ignore_ascii_case(&key))
    {
        return;
    }
    // Shape the highlight in the same full rectangle and monospace font as
    // its label. Spaces preserve advances; no terminal-cell or guessed glyph
    // widths are used to position the mnemonic.
    let mask: String = label
        .chars()
        .enumerate()
        .map(|(i, ch)| if i == usize::from(offset) { ch } else { ' ' })
        .collect();
    starcore::native_surface::classic::label(surface, rect, mask, color, NAV_TEXT, true);
}

/// Same 30x24 target and ten-pixel right inset as AMP's rack headers.
fn native_close_rect(width: u16, height: u16) -> starcore::native_surface::PixelRect {
    starcore::native_surface::PixelRect::new(
        width.saturating_sub(40),
        7.min(height),
        30.min(width),
        24.min(height.saturating_sub(7)),
    )
}

fn native_header(
    rect: Rect,
    title: &str,
    words: &[panels::Word],
    theme: &Theme,
    cell: (u16, u16),
    hotkeys: bool,
    title_padding: u16,
) -> Component {
    let (cw, ch) = cell;
    use starcore::chrome::header::{self, Word as _};
    use starcore::native_surface::{PixelRect as R, Surface};
    let area = Rect::new(
        rect.x + 1,
        rect.y + 1,
        rect.width.saturating_sub(2),
        1.min(rect.height.saturating_sub(2)),
    );
    let mut surface = Surface::new(
        area.width * cw,
        area.height.max(1) * ch,
        hex(theme.header_bg),
    );
    let font = 12;
    surface = surface.with_physical_text();
    let slots = header::slots(rect, words);
    let end = slots.iter().map(|(_, r)| r.x).min().unwrap_or(area.right());
    let inset = 12u16
        .saturating_sub(cw)
        .max(4)
        .saturating_add(title_padding);
    let title_width = end
        .saturating_sub(area.x)
        .saturating_mul(cw)
        .saturating_sub(inset + 8);
    surface
        .nodes
        .push(starcore::native_surface::Primitive::Text {
            rect: R::new(inset, 0, title_width, ch),
            text: title.to_string(),
            color: hex(theme.header_fg),
            size: font,
            bold: true,
            mono: true,
        });
    let title_hit_width = title_width;
    if title_hit_width > 0 {
        surface.hits.push(starcore::native_surface::HitRegion {
            rect: R::new(inset, 0, title_hit_width, ch),
            action: "focus".into(),
        });
    }
    for (word, slot) in slots {
        let target = R::new((slot.x - area.x) * cw, 0, slot.width * cw, ch);
        if word == panels::Word::Close {
            starcore::native_surface::style::close_button(
                &mut surface,
                target,
                &theme.rack.style().colors,
                "header",
                false,
            );
        } else {
            starcore::native_surface::classic::label(
                &mut surface,
                target,
                word.word(),
                &hex(theme.rack.muted),
                NAV_TEXT,
                false,
            );
            native_mnemonic(
                &mut surface,
                target,
                &word.word(),
                word.mnemonic(),
                hotkeys,
                &hex(theme
                    .header_bg
                    .best_contrast_against(&[starcore::theme::WHITE, starcore::theme::BLACK])),
            );
            surface.hits.push(starcore::native_surface::HitRegion {
                rect: target,
                action: "header".into(),
            });
        }
    }
    Component::Surface {
        rect: area.into(),
        surface,
    }
}

/// Where AMP's deck leaves room for the host's close box, if it does.
fn amp_close(surface: &starcore::native_surface::Surface) -> Option<starcore::native_surface::PixelRect> {
    surface.hits.iter().find(|h| h.action == "close").map(|h| h.rect)
}

impl App {
    /// The frame, before the desktop's type is pinned to its size.
    fn compose_scene(&mut self, viewport: Viewport) -> Scene {
        {
            let state = self.graphical.as_mut().unwrap();
            state.preview_close = None;
            state.strip_words.clear();
            state.strip_panes.clear();
        }
        let mut strip_panes: Vec<(Rect, Vec<panels::Word>)> = Vec::new();
        if self
            .graphical
            .as_ref()
            .unwrap()
            .viewport
            .is_some_and(|old| old != viewport)
        {
            Controller::input(self, Input::CancelPointer);
        }
        let state = self.graphical.as_mut().unwrap();
        state.placements.clear();
        state.rack_hits.clear();
        state.tiles.clear();
        state.breadcrumb_hits.clear();
        state.resize_handle = None;
        state.viewport = Some(viewport);
        // Never change hit geometry during the short local mode cue.
        if state.list_pages && state.pixel_layout && self.theme.outline()
            && !state.cell_mode && !self.cfg.ui.reduced_motion
            && std::env::var_os("SSH_CONNECTION").is_none()
            && std::env::var_os("SSH_TTY").is_none()
        {
            if state.last_mode.replace(self.commander).is_some_and(|old| old != self.commander) {
                state.mode_start = Some(Instant::now());
            }
        } else {
            state.mode_start = None;
            state.last_mode = None;
        }
        // Keep compact chrome at the established terminal floor. A period
        // desktop has no compact form: it keeps its own chrome down to the
        // smallest window its layout allows.
        let floor = if self.theme.rack.desk().is_some() {
            layout::DESK_MIN_ROWS
        } else {
            (layout::MIN_ROWS + 8).saturating_add(self.cfg.ui.padding_y.max(1).saturating_mul(2))
        };
        state.padded_chrome =
            !state.cell_mode && state.surface_mode && viewport.rows >= floor;
        // Native rows have independent cursor/mark indicators, so their fill
        // can stay subtle while labels retain readable text contrast.
        self.theme
            .set_graphical_palette(self.cfg.ui.graphical_palette);
        self.theme.set_graphical(!state.cell_mode);
        self.theme.rack.set_native_skins(state.skin_mode);
        self.theme.rack.square = self.cfg.ui.pane_radius() == 0;
        let _chrome = starcore::chrome::frame::padding_scope(state.padded_chrome);
        if let Some((height, rows)) = state.preserved_preview.take() {
            self.layout.native_preview_rows = Some(
                ((u32::from(height) * u32::from(viewport.rows) / u32::from(rows.max(1))) as u16)
                    .saturating_sub(layout::COLLAPSED_ROWS + starcore::chrome::frame::extra_rows()),
            );
        }
        self.audio_cell_size = Some((
            (viewport.width / u32::from(viewport.columns)).clamp(1, 64) as u16,
            (viewport.height / u32::from(viewport.rows)).clamp(1, 128) as u16,
        ));
        if self.graphical.as_ref().unwrap().video_fullscreen.is_some() {
            return self.fullscreen_video_scene(viewport);
        }
        if self.picker.is_some() {
            let scene = self.picker_scene(viewport);
            self.graphical.as_mut().unwrap().rendered_version = self.seen_version;
            return scene;
        }
        let area = Rect::new(0, 0, viewport.columns, viewport.rows);
        let mut buffer = Buffer::empty(area);
        self.graphical.as_mut().unwrap().base_buffer = None;
        self.graphical.as_mut().unwrap().base_scrollbars.clear();
        self.draw(area, &mut buffer);
        self.graphical.as_mut().unwrap().rendered_version = self.seen_version;
        let base_buffer = self.graphical.as_mut().unwrap().base_buffer.take();
        let background = base_buffer.as_ref().unwrap_or(&buffer);
        let base_scrollbars = std::mem::take(&mut self.graphical.as_mut().unwrap().base_scrollbars);
        // Only pixel layers carry popup spans separately. Cell/legacy painters
        // still receive the complete foreground buffer, while row styling uses
        // the unoccluded snapshot whenever one is available.
        let pixels = self.graphical.as_ref().unwrap().uses_pixel_layout();
        let mut scene = Scene::from_buffer(if pixels { background } else { &buffer }, viewport, 0);
        scene.accent = hex(self.theme.accent);
        scene.border = hex(self.theme.border);
        let Some(regions) = self.layout.last.clone() else {
            return scene;
        };
        if pixels {
            scene.background = hex(starcore::theme::Resolve::core(&self.theme).bg);
            scene.placements = pixel_placements(&regions, self.commander, viewport, self.theme.desktop_chrome(), self.layout.outline, self.graphical.as_ref().unwrap().rail.inset);
        }
        let _rack = panels::stack::rack_scope(
            pixels && layout::rack_browser(&regions),
            self.theme.desktop_chrome(),
            self.layout.balance_controls(),
        );
        // The preview may have changed the list capacity during this draw.
        // Clamp against that allocation before building native rows and hits.
        self.clamp_scrolls();
        use std::hash::{Hash, Hasher};
        let mut targets = std::collections::hash_map::DefaultHasher::new();
        self.view.active_dir.hash(&mut targets);
        self.view.frame_id.hash(&mut targets);
        self.view.op_ids.hash(&mut targets);
        for pane in &self.panes {
            pane.dir.hash(&mut targets);
            pane.key.hash(&mut targets);
        }
        self.core.state().tabs.active().id.hash(&mut targets);
        // Invalidate old pointer targets after a refresh even if a different
        // file takes the exact same name and position. Do not hash or send paths.
        self.view.rows.listing_revision.hash(&mut targets);
        for pane in &self.panes {
            pane.rows.listing_revision.hash(&mut targets);
        }
        let mut scroll_targets = targets.clone();
        self.audio_path.hash(&mut scroll_targets);
        self.audio_here().hash(&mut scroll_targets);
        let modal = self.overlays.is_open() || self.places.is_some() || self.tab_picker.is_some();
        let dropdown = self.layout.outline && self.graphical.as_ref().unwrap().supports_dropdown()
            && self.places.is_some();
        let mut modal_rects = self.overlays.graphical_rects(area);
        if modal_rects.is_empty() {
            if self.places.is_some() && !dropdown {
                modal_rects.push(super::super::places::rect(area));
            } else if let Some(picker) = self.tab_picker.as_mut() {
                modal_rects = picker.graphical_rects(area);
            }
        }
        let native = !self.graphical.as_ref().unwrap().cell_mode
            && self.graphical.as_ref().unwrap().surface_mode;
        let cw = (viewport.width / u32::from(viewport.columns)).max(1) as u16;
        let ch = (viewport.height / u32::from(viewport.rows)).max(1) as u16;
        if native && self.graphical.as_ref().unwrap().padded_chrome {
            for module in [ModuleId::Stack, ModuleId::Preview, ModuleId::Operations] {
                if module == ModuleId::Stack {
                    continue;
                }
                let rect = regions.rect_of(module);
                if rect.is_empty() {
                    continue;
                }
                if module == ModuleId::Operations && rect.height == 2 {
                    use starcore::native_surface::{Metrics, PixelRect as R, Surface};
                    let mut surface =
                        Surface::new(rect.width * cw, rect.height * ch, hex(self.theme.panel_bg));
                    let text = if let Some(progress) = &self.view.running_bar {
                        let title = self
                            .view
                            .ops
                            .iter()
                            .find(|row| row.tone == panels::operations::Tone::Running)
                            .map(|row| row.title.as_str())
                            .unwrap_or("select to inspect");
                        format!("Operations · {progress} · {title}")
                    } else if let Some(row) = self
                        .view
                        .ops
                        .iter()
                        .find(|row| row.tone == panels::operations::Tone::Running)
                        .or_else(|| {
                            self.view
                                .ops
                                .iter()
                                .rev()
                                .find(|row| row.tone == panels::operations::Tone::Failed)
                        })
                    {
                        format!(
                            "Operations · {} · {} · select to inspect",
                            row.status, row.title
                        )
                    } else if self.dnd.receiving_uri {
                        "Operations · receiving file list… · select to inspect".into()
                    } else if let Some(name) = &self.view.unmounting {
                        format!("Operations · unmounting {name} · select to inspect")
                    } else if self.view.ops.is_empty() {
                        "Operations · idle".to_string()
                    } else {
                        format!(
                            "Operations · {} items · select to inspect",
                            self.view.ops.len()
                        )
                    };
                    let text_width = (starcore::wrap::width_of(&text) * cw)
                        .min(surface.width.saturating_sub(24));
                    if text_width > 0 {
                        surface.hits.push(starcore::native_surface::HitRegion {
                            rect: R::new(12.min(surface.width), 0, text_width, surface.height),
                            action: "operations".into(),
                        });
                    }
                    surface.text(
                        R::new(
                            12.min(surface.width),
                            0,
                            surface.width.saturating_sub(24),
                            surface.height,
                        ),
                        text,
                        &hex(self.theme.dim),
                        Metrics::from_cell(cw, ch).font,
                        false,
                    );
                    scene.components.push(Component::Surface {
                        rect: rect.into(),
                        surface,
                    });
                } else {
                    scene.components.push(Component::Panel {
                        rect: rect.into(),
                        active: self.layout.focus() == module,
                    });
                    let title = if module == ModuleId::Preview {
                        if self.audio_here() {
                            "STAR/AMP".to_string()
                        } else {
                            format!(
                                "Preview · {}",
                                self.view.preview_name.as_deref().unwrap_or("")
                            )
                        }
                    } else {
                        "Operations".into()
                    };
                    let words = if module == ModuleId::Operations {
                        let view = self.operations_view();
                        panels::operations::header_words(view.paused, view.active, view.focused)
                    } else {
                        self.panel_words(module)
                    };
                    if !pixels {
                        scene.components.push(native_header(
                            rect,
                            &title,
                            &words,
                            &self.theme,
                            (cw, ch),
                            self.native_header_hotkeys(module),
                            0,
                        ));
                    }
                }
            }
            scene.components.push(Component::Surface {
                rect: regions.status.into(),
                surface: status::native_surface(
                    regions.status,
                    &self.status_view(Instant::now()),
                    cw,
                    ch,
                ),
            });
        }
        if !native || !self.graphical.as_ref().unwrap().padded_chrome {
            for module in [ModuleId::Preview, ModuleId::Operations] {
                if regions.rect_of(module).is_empty() {
                    continue;
                }
                scene.components.push(Component::Panel {
                    rect: regions.rect_of(module).into(),
                    active: self.layout.focus() == module,
                });
            }
        }
        let mut row_hits = Vec::new();
        {
            let pane_count = if self.commander { self.panes.len() } else { 1 };
            for pane in 0..pane_count {
                let rect = if self.commander {
                    regions.pane(pane)
                } else {
                    regions.rect_of(ModuleId::Stack)
                };
                if rect.is_empty() { continue; }
                let view = if self.commander {
                    self.pane_view(pane)
                } else {
                    self.stack_view()
                };
                let body = starcore::chrome::frame::body(rect, &panels::words(ModuleId::Stack));
                let list = panels::stack::split(body, view.crumbs.len(), view.fold_rows).list;
                // Existing column arithmetic determines metadata boundaries.
                let width = panels::stack::graphical_name_width(list.width);
                scene.components.push(Component::Panel {
                    rect: rect.into(),
                    active: view.focused,
                });
                if native && self.graphical.as_ref().unwrap().padded_chrome {
                    // Proportional fonts give spaces a narrower advance than
                    // letters; keep the separator visibly separated as in TUI.
                    let brand = panels::HEADING.replace(" / ", "  /  ");
                    let title = if self.commander && regions.tabs.is_some_and(|r| r.height >= 5) {
                        if pane == 0 {
                            "COMMANDER · LEFT".into()
                        } else {
                            "COMMANDER · RIGHT".into()
                        }
                    } else if self.commander {
                        if pane == 0 {
                            format!("{brand} · Left")
                        } else {
                            "Right".into()
                        }
                    } else {
                        brand
                    };
                    if !pixels {
                        scene.components.push(native_header(
                            rect,
                            &title,
                            &self.panel_words(ModuleId::Stack),
                            &self.theme,
                            (cw, ch),
                            self.native_header_hotkeys(ModuleId::Stack),
                            0,
                        ));
                    }
                    if self.graphical.as_ref().unwrap().uses_pixel_layout() {
                        use starcore::native_surface::{Metrics, PixelRect as R, Surface};
                        let rule =
                            panels::stack::split(body, view.crumbs.len(), view.fold_rows).rule;
                        let mut area = rule;
                        area.x += 2;
                        area.width = area
                            .width
                            .saturating_sub(2 + breadcrumb_detail_width(&view));
                        let path = if self.commander {
                            &self.panes[pane].dir
                        } else {
                            &self.view.active_dir
                        };
                        let slots = breadcrumb_slots(area, path, &self.view.home);
                        let mut surface =
                            Surface::new(rule.width * cw, ch, hex(self.theme.panel_bg));
                        let crumb_font = Metrics::from_cell(cw, ch).font.min(11);
                        for (index, (r, label, target)) in slots.iter().enumerate() {
                            starcore::native_surface::classic::label(
                                &mut surface,
                                R::new((r.x - rule.x) * cw, 0, r.width * cw, ch),
                                label,
                                &hex(if target == path {
                                    self.theme.fg
                                } else {
                                    self.theme.dim
                                }),
                                crumb_font,
                                false,
                            );
                            if index + 1 < slots.len() && label != "/" {
                                surface.text_centered(
                                    R::new((r.right() - rule.x) * cw, 0, 3 * cw, ch),
                                    "/",
                                    &hex(self.theme.dim),
                                    crumb_font,
                                    false,
                                );
                            }
                        }
                        let detail = breadcrumb_detail(&view);
                        let detail_width = starcore::wrap::width_of(&detail).min(rule.width);
                        if detail_width > 0 {
                            surface.text(
                                R::new((rule.width - detail_width) * cw, 0, detail_width * cw, ch),
                                detail,
                                &hex(self.theme.dim),
                                crumb_font,
                                false,
                            );
                        }
                        scene.components.push(Component::Surface {
                            rect: rule.into(),
                            surface,
                        });
                    }
                    if let Some((total, available)) = view.space.filter(|(total, _)| *total > 0) {
                        use starcore::native_surface::{Metrics, PixelRect as R, Surface};
                        let footer = Rect::new(
                            rect.x + 1,
                            rect.bottom() - 2,
                            rect.width.saturating_sub(2),
                            1,
                        );
                        let mut surface =
                            Surface::new(footer.width * cw, ch, hex(self.theme.panel_bg));
                        let inset = 12u16.saturating_sub(cw).max(4);
                        let width = 96.min(surface.width / 4);
                        let top = ch.saturating_sub(4) / 2;
                        surface.fill(
                            R::new(inset, top, width, 4.min(ch)),
                            &hex(self.theme.border),
                            2,
                        );
                        let used = (u128::from(total.saturating_sub(available.min(total)))
                            * u128::from(width)
                            / u128::from(total)) as u16;
                        surface.fill(
                            R::new(inset, top, used, 4.min(ch)),
                            &hex(self.theme.fold.progress_fg),
                            2,
                        );
                        let x = inset + width + 12;
                        let text = format!(
                            "{} free / {} total",
                            crate::fold::format::size(available),
                            crate::fold::format::size(total)
                        );
                        surface.text(
                            R::new(x, 0, surface.width.saturating_sub(x + 8), ch),
                            text,
                            &hex(self.theme.dim),
                            Metrics::from_cell(cw, ch).font,
                            false,
                        );
                        scene.components.push(Component::Surface {
                            rect: footer.into(),
                            surface,
                        });
                    }
                }
                if !view.loading && view.error.is_none() {
                    for (index, row) in view.rows.visible(view.scroll, list.height) {
                        let y = list.y + (index - view.scroll) as u16;
                        let cell = &background[(list.x, y)];
                        let name_cell = &background[(
                            list.x.saturating_add(3).min(list.right().saturating_sub(1)),
                            y,
                        )];
                        let foreground = color(name_cell.fg, &hex(self.theme.fg));
                        let background = color(cell.bg, &hex(self.theme.panel_bg));
                        let icon = match row.kind {
                            panels::stack::Kind::Dir => "folder",
                            panels::stack::Kind::Symlink { .. } => "link",
                            _ => match row.ext.as_str() {
                                "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" => "image",
                                "mp3" | "flac" | "wav" | "ogg" => "audio",
                                "mp4" | "mkv" | "webm" => "video",
                                "zip" | "tar" | "gz" | "rar" | "7z" => "archive",
                                _ => "file",
                            },
                        };
                        row_hits.push(Rect::new(list.x, y, list.width, 1));
                        scene.components.push(Component::ListRow {
                            rect: starcore::terminal_graphics::Rect {
                                x: list.x,
                                y,
                                width,
                                height: 1,
                            },
                            label: row.name.clone(),
                            icon: icon.into(),
                            foreground,
                            background,
                            selected: view.focused && index == view.cursor,
                            marked: row.mark == panels::stack::Mark::Marked,
                            marking: row.mark != panels::stack::Mark::None,
                        });
                    }
                }
            }
            let items = self.tab_items();
            let active = self.core.state().tabs.active().id;
            for (rect, hit) in &self.tab_hits {
                let control = match hit {
                    super::super::tabs::Hit::Previous => Some("‹"),
                    super::super::tabs::Hit::Next => Some("›"),
                    super::super::tabs::Hit::New => Some("+"),
                    super::super::tabs::Hit::Manage => Some("Manage"),
                    super::super::tabs::Hit::NavigationMode => Some("Layout"),
                    _ => None,
                };
                if let Some(label) = control {
                    scene.components.push(Component::Tab {
                        rect: (*rect).into(),
                        label: label.into(),
                        number: None,
                        active: false,
                        close: None,
                    });
                }
                if let super::super::tabs::Hit::Tab(id) = hit {
                    if let Some((index, item)) =
                        items.iter().enumerate().find(|(_, item)| item.id == *id)
                    {
                        scene.components.push(Component::Tab {
                            rect: (*rect).into(),
                            label: item.label.clone(),
                            number: Some(index as u32 + 1),
                            active: *id == active,
                            close: self.tab_hits.iter().find_map(|(rect, hit)| match hit {
                                super::super::tabs::Hit::Close(close_id) if close_id == id => {
                                    Some((*rect).into())
                                }
                                _ => None,
                            }),
                        });
                    }
                }
            }
        }
        if pixels {
            use super::super::rack;
            // Keep the Panel/Tab markers for stable interaction identities;
            // the native chrome paints over their legacy outlines and tabs.
            let components = std::mem::take(&mut scene.components);
            if let Some(tabs) = regions
                .tabs
                .filter(|r| !regions.workspace_sidebar && r.height >= 5)
            {
                let view = if self.commander {
                    self.pane_view(self.active_pane)
                } else {
                    self.stack_view()
                };
                let count = self.core.state().selection.len();
                let mode = if self.commander {
                    if self.active_pane == 0 {
                        "LEFT PANE · COMMANDER"
                    } else {
                        "RIGHT PANE · COMMANDER"
                    }
                } else {
                    "FOLD"
                };
                scene.components.push(rack::workspace(
                    tabs,
                    (cw, ch),
                    &self.theme.rack,
                    rack::Workspace {
                        count,
                        marked: &self.view.marked,
                        location: &home_relative(&self.view.active_dir, &self.view.home),
                        mode,
                        space: view.space,
                    },
                ));
            }
            for component in components {
                match &component {
                    Component::Panel { rect, active } => {
                        let active = *active;
                        let rect = Rect::new(rect.x, rect.y, rect.width, rect.height);
                        let module = if rect == regions.rect_of(ModuleId::Preview) {
                            ModuleId::Preview
                        } else if rect == regions.rect_of(ModuleId::Operations) {
                            ModuleId::Operations
                        } else {
                            ModuleId::Stack
                        };
                        if module == ModuleId::Stack && layout::rack_browser(&regions) {
                            scene.components.push(component);
                            continue;
                        }
                        let title = match module {
                            ModuleId::Preview if self.audio_here() => "STAR/AMP".to_string(),
                            ModuleId::Preview => format!(
                                "PREVIEW · {}",
                                self.view.preview_name.as_deref().unwrap_or("")
                            ),
                            ModuleId::Operations => "OPERATIONS".into(),
                            _ if self.commander => {
                                if rect.x == regions.rect_of(ModuleId::Stack).x {
                                    "FILES · LEFT"
                                } else {
                                    "FILES · RIGHT"
                                }
                                .into()
                            }
                            _ => "FILES".into(),
                        };
                        if rect.is_empty() {
                            continue;
                        }
                        let words = if module == ModuleId::Operations {
                            let view = self.operations_view();
                            panels::operations::header_words(view.paused, view.active, view.focused)
                        } else {
                            self.panel_words(module)
                        };
                        let painted = rack_scene::pane(
                            &scene,
                            rect,
                            &title,
                            &words,
                            &self.theme.rack,
                            (cw, ch),
                            self.native_header_hotkeys(module),
                            active,
                            &hex(self.theme.panel_bg),
                        );
                        if let Component::Surface { surface, .. } = &painted {
                            if surface.hits.iter().any(|h| h.action.starts_with(rack_scene::WORD_HIT)) {
                                strip_panes.push((rect, words.clone()));
                            }
                        }
                        scene.components.push(component);
                        scene.components.push(painted);
                    }
                    Component::Tab {
                        rect,
                        label,
                        number,
                        active,
                        close,
                    } => {
                        if self.layout.native_rack {
                            scene.components.push(component);
                            continue;
                        }
                        let convert = |r: starcore::terminal_graphics::Rect| {
                            Rect::new(r.x, r.y, r.width, r.height)
                        };
                        let painted = rack::tab(
                            convert(*rect),
                            label,
                            *number,
                            *active,
                            close.map(convert),
                            (cw, ch),
                            &self.theme.rack,
                        );
                        scene.components.push(component);
                        scene.components.push(painted);
                    }
                    _ => scene.components.push(component),
                }
            }
        }
        self.graphical_tree(&mut scene, &regions, viewport, modal);
        if pixels {
            self.rack_scene(&mut scene, &regions, (cw, ch));
            if self.layout.native_rack {
                self.footer_scene(&mut scene, &regions, (cw, ch));
                if !self.desk_workspace(&mut scene, &regions, (cw, ch)) {
                    self.workspace_scene(&mut scene, &regions, (cw, ch));
                }
            }
            // Panel markers supply controller identity, not a second frame.
            // Paint focus last, over the pane's content, using CORE chrome.
            // Otherwise the old thick outline leaks through rounded corners.
            // A period desktop shows focus in the pane's title strip instead.
            if !modal && !self.theme.desktop_chrome() {
                let focused: Vec<_> = scene
                    .components
                    .iter()
                    .filter_map(|c| match c {
                        Component::Panel { rect, active: true } => Some(*rect),
                        _ => None,
                    })
                    .collect();
                for rect in focused {
                    let target = rack_scene::pixel_bounds(
                        Rect::new(rect.x, rect.y, rect.width, rect.height),
                        (cw, ch),
                        &scene.placements,
                    );
                    let mut surface = starcore::native_surface::Surface::new(
                        target.width,
                        target.height,
                        "transparent".into(),
                    )
                    .with_physical_text();
                    self.theme.rack.focus(
                        &mut surface,
                        starcore::native_surface::PixelRect::new(0, 0, target.width, target.height),
                    );
                    scene.components.push(Component::Surface { rect, surface });
                }
            }
        }
        if pixels {
            self.rack_drop_target(&mut scene, &regions, (cw, ch));
        }
        // Draw pixel scrollbars from the exact geometry used for pointer grabs.
        // Add before modal chrome so menus can cover the underlying track.
        let desk = self.theme.rack.desk().filter(|_| pixels);
        // A desktop's panes draw their own scrollers; only a bar that belongs
        // to something else (a prompt's list) keeps the shared artwork.
        let owned: Vec<Rect> = [
            Bar::Stack,
            Bar::Commander(0),
            Bar::Commander(1),
            Bar::Preview,
            Bar::Operations,
        ]
        .iter()
        .filter_map(|bar| self.bars.track_of(*bar))
        .collect();
        let mut current_scrollbars = Vec::new();
        for (track, thumb) in self.bars.visible() {
            match &desk {
                Some(d) if owned.contains(&track) => scene.components.push(
                    rack_scene::desk_scroller(track, thumb, d, (cw, ch), &scene.placements),
                ),
                _ => current_scrollbars.push(scrollbar(track, thumb)),
            }
        }
        let base_scrollbars = if desk.is_some() {
            Vec::new()
        } else {
            base_scrollbars
        };
        let overlay_scrollbars: Vec<_> = if base_buffer.is_some() {
            scene.components.extend(base_scrollbars.iter().cloned());
            current_scrollbars
                .into_iter()
                .filter(|bar| !base_scrollbars.contains(bar))
                .collect()
        } else {
            scene.components.extend(current_scrollbars);
            Vec::new()
        };
        for component in &scene.components {
            match component {
                Component::ListRow { rect, label, .. } => {
                    (rect.x, rect.y, rect.width, rect.height).hash(&mut targets);
                    label.hash(&mut targets);
                }
                Component::Tab { rect, label, .. } => {
                    (rect.x, rect.y, rect.width, rect.height).hash(&mut targets);
                    label.hash(&mut targets);
                }
                _ => {}
            }
        }
        if modal {
            for rect in &modal_rects {
                for y in rect.y..rect.bottom().min(area.bottom()) {
                    for x in rect.x..rect.right().min(area.right()) {
                        buffer[(x, y)].symbol().hash(&mut targets);
                    }
                }
            }
        }
        scene.interaction = targets.finish();
        for (rect, hit) in &self.tab_hits {
            (rect.x, rect.y, rect.width, rect.height).hash(&mut targets);
            std::mem::discriminant(hit).hash(&mut targets);
            if let super::super::tabs::Hit::Tab(id) | super::super::tabs::Hit::Close(id) = hit {
                id.hash(&mut targets);
            }
        }
        for (rect, hit) in &self.graphical.as_ref().unwrap().rack_hits {
            (rect.x, rect.y, rect.width, rect.height).hash(&mut targets);
            std::mem::discriminant(hit).hash(&mut targets);
            match hit {
                RackHit::Action(action) => action.hash(&mut targets),
                RackHit::Transfer(kind) => std::mem::discriminant(kind).hash(&mut targets),
                RackHit::Grid(slot, grid) => (slot, grid).hash(&mut targets),
                RackHit::SwapPanes => {}
                RackHit::View(commander) => commander.hash(&mut targets),
                RackHit::Word(word) => std::mem::discriminant(word).hash(&mut targets),
                RackHit::Pane(pane, action) => (pane, action).hash(&mut targets),
                RackHit::FocusTrack(index) | RackHit::Operation(index) => index.hash(&mut targets),
                RackHit::StopActive(id) => id.hash(&mut targets),
            }
        }
        for (rect, row) in &self.graphical.as_ref().unwrap().tiles {
            (rect.x, rect.y, rect.width, rect.height, row).hash(&mut targets);
        }
        for (rect, pane, path) in &self.graphical.as_ref().unwrap().breadcrumb_hits {
            (rect.x, rect.y, rect.width, rect.height, pane, path).hash(&mut targets);
        }
        let extension_rect = panels::preview::content_rect(regions.rect_of(ModuleId::Preview));
        self.extension_viewport(
            extension_rect,
            (
                (viewport.width / u32::from(viewport.columns).max(1)).max(1) as u16,
                (viewport.height / u32::from(viewport.rows).max(1)).max(1) as u16,
            ),
        );
        self.graphical_image(&mut scene, &regions);
        if self.layout.preview_open {
            if let Some(Preview::Document(d)) = self.view.preview.as_deref() {
                if let Some(surface) = d
                    .surface
                    .as_ref()
                    .filter(|_| !self.graphical.as_ref().unwrap().cell_mode)
                {
                    scene.components.push(Component::Surface {
                        rect: extension_rect.into(),
                        surface: surface.as_ref().clone(),
                    });
                }
            }
        }
        if self.audio_graphics_config().is_some() {
            if let Some(frame) = &self.audio_frame {
                use std::hash::{Hash, Hasher};
                let body = self.audio_body(regions.rect_of(ModuleId::Preview));
                if let Some(surface) = &frame.surface {
                    let mut surface = surface.clone();
                    // A desktop deck leaves a slot for the preview's close,
                    // in the same corner as every other preview's.
                    if let Some(d) = self.theme.rack.desk() {
                        if let Some(close) = amp_close(&surface) {
                            d.close(&mut surface, close);
                        }
                    }
                    scene.components.push(Component::Surface {
                        rect: body.into(),
                        surface,
                    });
                }
                let cache = &mut self.graphical.as_mut().unwrap().audio_images;
                let mut retained = std::collections::HashSet::new();
                for image in frame.images.iter().take(5) {
                    if image.x.saturating_add(image.width) > body.width
                        || image.y.saturating_add(image.height) > body.height
                    {
                        continue;
                    }
                    let mut hash = std::collections::hash_map::DefaultHasher::new();
                    image.rgba.hash(&mut hash);
                    (image.pixel_width, image.pixel_height).hash(&mut hash);
                    let id = format!("player-{:x}", hash.finish());
                    if !cache.contains_key(&id) {
                        if let Some(pixels) = RgbaImage::from_raw(
                            u32::from(image.pixel_width),
                            u32::from(image.pixel_height),
                            image.rgba.clone(),
                        ) {
                            if let Ok(png) =
                                starcore::terminal_graphics::assets::encode_png(&pixels)
                            {
                                cache.insert(id.clone(), png);
                            }
                        }
                    }
                    if let Some(png) = cache.get(&id) {
                        scene.components.push(Component::Image {
                            rect: starcore::terminal_graphics::Rect {
                                x: body.x + image.x,
                                y: body.y + image.y,
                                width: image.width,
                                height: image.height,
                            },
                            id: id.clone(),
                            png: Some(png.clone()),
                            scale: Default::default(),
                            zoom: 100,
                        });
                        retained.insert(id);
                    }
                }
                cache.retain(|id, _| retained.contains(id));
            }
        }
        if modal {
            for rect in modal_rects
                .iter()
                .copied()
                .map(starcore::terminal_graphics::Rect::from)
            {
                scene.components.retain(|component| !matches!(component, Component::Panel { rect: r, .. } if *r == rect));
                let menu = matches!(
                    self.overlays.current(),
                    Some(Overlay::Context(_) | Overlay::Drop(_) | Overlay::Sort(_))
                );
                scene.components.push(if menu {
                    Component::Menu { rect }
                } else {
                    Component::Dialog {
                        rect,
                        title: String::new(),
                    }
                });
            }
        }
        scene.components.extend(overlay_scrollbars);
        if let Some(auth) = self.graphical.as_ref().unwrap().authorization.as_ref() {
            let width = viewport.columns.saturating_sub(4).min(64);
            let x = viewport.columns.saturating_sub(width) / 2;
            let y = viewport.rows.saturating_sub(6) / 2;
            scene.components.clear();
            scene.components.push(Component::Panel {
                rect: starcore::terminal_graphics::Rect {
                    x,
                    y,
                    width,
                    height: 6,
                },
                active: true,
            });
            if self.graphical.as_ref().unwrap().cell_mode {
                for line in 0..6 {
                    let text = if line == 0 || line == 5 {
                        format!(
                            "{}{}{}",
                            if line == 0 { '┌' } else { '└' },
                            "─".repeat(usize::from(width.saturating_sub(2))),
                            if line == 0 { '┐' } else { '┘' }
                        )
                    } else {
                        format!("│{}│", " ".repeat(usize::from(width.saturating_sub(2))))
                    };
                    scene.spans.push(Span {
                        x,
                        y: y + line,
                        text,
                        foreground: hex(self.theme.fg),
                        background: hex(self.theme.panel_bg),
                        bold: false,
                        modifiers: 0,
                    });
                }
            }
            for (line, text) in [
                "Administrator password · Esc cancels".to_string(),
                "".into(),
                "•".repeat(
                    std::str::from_utf8(&auth.secret)
                        .map(|s| s.chars().count())
                        .unwrap_or(0)
                        .min(40),
                ),
            ]
            .into_iter()
            .enumerate()
            {
                scene.spans.push(Span {
                    x: x + 2,
                    y: y + 1 + line as u16,
                    text: format!(
                        "{text:width$}",
                        width = usize::from(width.saturating_sub(4))
                    ),
                    foreground: hex(self.theme.fg),
                    background: hex(self.theme.panel_bg),
                    bold: line == 0,
                    modifiers: 0,
                });
            }
        }
        if native && self.graphical.as_ref().unwrap().authorization.is_none() {
            let mut clickable = Vec::new();
            if modal {
                clickable.extend(self.overlays.pointer_regions(area));
                if let Some(places) = self.places.as_ref().filter(|_| !dropdown) {
                    clickable.extend(places.pointer_regions(area));
                }
                if let Some(picker) = self.tab_picker.as_mut() {
                    clickable.extend(picker.pointer_regions(area));
                }
            } else {
                clickable.extend(
                    self.graphical
                        .as_ref()
                        .unwrap()
                        .rack_hits
                        .iter()
                        .map(|(r, _)| *r),
                );
                clickable.extend(
                    self.graphical
                        .as_ref()
                        .unwrap()
                        .breadcrumb_hits
                        .iter()
                        .map(|(rect, _, _)| *rect),
                );
                clickable.extend(self.tab_hits.iter().map(|(rect, _)| *rect));
                clickable.extend(row_hits);
                let status = self.status_view(Instant::now());
                for x in regions.status.x..if self.layout.native_rack {
                    regions.status.x
                } else {
                    regions.status.right()
                } {
                    if super::super::status::native_hit(
                        regions.status,
                        &status,
                        x,
                        regions.status.y,
                    )
                    .is_some()
                    {
                        clickable.push(Rect::new(x, regions.status.y, 1, 1));
                    }
                }
                for module in [ModuleId::Stack, ModuleId::Preview, ModuleId::Operations] {
                    let count = if module == ModuleId::Stack && self.commander {
                        2
                    } else {
                        1
                    };
                    for pane in 0..count {
                        let rect = if count == 2 {
                            regions.pane(pane)
                        } else {
                            regions.rect_of(module)
                        };
                        let words = if module == ModuleId::Operations {
                            let view = self.operations_view();
                            panels::operations::header_words(view.paused, view.active, view.focused)
                        } else {
                            self.panel_words(module)
                        };
                        if !(pixels && layout::rack_browser(&regions)) || module != ModuleId::Stack
                        {
                            clickable.extend(
                                starcore::chrome::header::slots(rect, &words)
                                    .into_iter()
                                    .filter(|(word, _)| !pixels || *word != panels::Word::Close)
                                    .map(|(_, rect)| rect),
                            );
                        }
                    }
                }
            }
            scene.pointer_regions = clickable.into_iter().map(Into::into).collect();
        }
        self.movie_loading_scene(&mut scene, &regions);
        self.video_scene(&mut scene, &regions);
        self.video_picker_scene(&mut scene);
        let audio_placement = self.audio_frame.as_ref().and_then(|frame| {
            let surface = frame.surface.as_ref()?;
            let body = self.audio_body(regions.rect_of(ModuleId::Preview));
            let mut target = self.native_audio_target(body)?;
            if !self.audio_here()
                || !self.layout.preview_open
                || surface.width > target.width
                || surface.height > target.height
            {
                return None;
            }
            // Legacy helpers return whole-cell canvases. Centre those without
            // resampling any of their bitmap artwork or physical type.
            target.x += (target.width - surface.width) / 2;
            target.y += (target.height - surface.height) / 2;
            target.width = surface.width;
            target.height = surface.height;
            Some(starcore::terminal_graphics::placement::Placement::new(
                body.into(),
                target,
            ))
        });
        let desk_audio = (self.theme.rack.desk().is_some()
            && self.audio_here()
            && self.layout.preview_open)
            .then(|| self.audio_body(regions.rect_of(ModuleId::Preview)));
        let state = self.graphical.as_mut().unwrap();
        state.placements.clear();
        state.resize_handle = None;
        state.viewport = Some(viewport);
        if state.uses_pixel_layout() && state.authorization.is_none() {
            let overlay_spans = if modal {
                Scene::from_buffer(&buffer, viewport, 0).spans
            } else {
                Vec::new()
            };
            append_modal_placements(
                &mut scene.placements,
                viewport,
                &modal_rects,
                &overlay_spans,
            );
            if let Some(placement) = audio_placement {
                let index = scene
                    .placements
                    .iter()
                    .position(|p| p.overlay.is_some())
                    .unwrap_or(scene.placements.len());
                scene.placements.insert(index, placement);
            }
            for p in &scene.placements {
                (
                    p.source.x,
                    p.source.y,
                    p.source.width,
                    p.source.height,
                    p.target.x,
                    p.target.y,
                    p.target.width,
                    p.target.height,
                )
                    .hash(&mut targets);
            }
            scene.interaction = targets.finish();
            if let Some(rect) = state
                .video_picker_rect
                .filter(|_| state.video_picker.is_some())
            {
                let mut placement = starcore::terminal_graphics::placement::Placement::new(
                    rect.into(),
                    starcore::native_surface::PixelRect::new(
                        rect.x * cw,
                        rect.y * ch,
                        rect.width * cw,
                        rect.height * ch,
                    ),
                );
                placement.overlay = Some(vec![]);
                scene.placements.push(placement);
            }
            if matches!(self.view.preview.as_deref(), Some(Preview::Video { .. })) {
                if let Some(p) = scene
                    .placements
                    .iter_mut()
                    .find(|p| p.source == regions.rect_of(ModuleId::Preview).into())
                {
                    balance_video_padding(p);
                }
            }
            if dropdown {
                let stack = regions.rect_of(ModuleId::Stack);
                if let Some(p) = scene.placements.iter().find(|p| p.source.x == stack.x && p.source.y == stack.y) {
                    let toolbar = (p.row_edge(3).round() as u16).clamp(8, rack_scene::OUTLINE_MENU_HEIGHT as u16);
                    let anchor = (p.target.x + 8, p.target.y + toolbar);
                    self.places.as_mut().unwrap().mount_dropdown(
                        &mut scene, self.theme.rack.desk().unwrap(), anchor,
                    );
                }
            }
            state.placements = scene.placements.clone();
            if !modal && self.layout.preview_open {
                if let Some(p) = scene
                    .placements
                    .iter()
                    .find(|p| p.source == regions.rect_of(ModuleId::Preview).into())
                {
                    // One terminal mouse row straddles the border and pane gap.
                    // Keep the grab strip clear of header controls below it.
                    let top = p.target.y.saturating_sub(8);
                    let handle = starcore::native_surface::PixelRect::new(
                        p.target.x,
                        top,
                        p.target.width,
                        16,
                    );
                    state.resize_handle = Some(handle);
                    scene.resize_handles.push(handle);
                }
            }
        }
        if let Some(video) = state.video.as_mut() {
            if let Some(p) = state
                .placements
                .iter()
                .find(|p| p.source == regions.rect_of(ModuleId::Preview).into())
            {
                video.set_bounds(
                    u32::from(p.target.width.saturating_sub(24)),
                    u32::from(p.target.height.saturating_sub(80)),
                );
            }
        }
        // Wheel events target panes, not the file currently painted at that row.
        // Keep scrolling through in-flight frames, but invalidate on modal,
        // directory, tab, pane geometry or embedded-controller changes.
        if !modal && state.authorization.is_none() && self.editor.is_none() {
            for component in &scene.components {
                if let Component::Panel { rect, .. } | Component::Tab { rect, .. } = component {
                    (rect.x, rect.y, rect.width, rect.height).hash(&mut scroll_targets);
                }
            }
            for p in &scene.placements {
                (
                    p.source.x,
                    p.source.y,
                    p.source.width,
                    p.source.height,
                    p.target.x,
                    p.target.y,
                    p.target.width,
                    p.target.height,
                )
                    .hash(&mut scroll_targets);
            }
            scene.scroll_interaction = Some(scroll_targets.finish());
        }
        if scene.scroll_interaction.is_none() || state.video_picker.is_some() || dropdown
            || scene.placements.iter().any(|p| p.overlay.is_some())
        {
            scene.list_page = None;
        }
        if pixels && state.authorization.is_none() {
            scene
                .components
                .retain(|c| !matches!(c, Component::Panel { .. } | Component::Tab { .. }));
            let preview = regions.rect_of(ModuleId::Preview);
            state.preview_close = scene.components.iter().find_map(|component| {
                let Component::Surface { rect, surface } = component else {
                    return None;
                };
                if *rect != preview.into() {
                    return None;
                }
                let hit = surface.hits.iter().find(|h| h.action == "close")?;
                let target = rack_scene::pixel_bounds(preview, (cw, ch), &scene.placements);
                Some(starcore::native_surface::PixelRect::new(
                    target.x + hit.rect.x,
                    target.y + hit.rect.y,
                    hit.rect.width,
                    hit.rect.height,
                ))
            });
            for (rect, words) in &strip_panes {
                let target = rack_scene::pixel_bounds(*rect, (cw, ch), &scene.placements);
                let Some(surface) = scene.components.iter().find_map(|component| match component {
                    Component::Surface { rect: r, surface } if *r == (*rect).into() => Some(surface),
                    _ => None,
                }) else {
                    continue;
                };
                for hit in &surface.hits {
                    let Some(word) = hit
                        .action
                        .strip_prefix(rack_scene::WORD_HIT)
                        .and_then(|i| i.parse::<usize>().ok())
                        .and_then(|i| words.get(i))
                    else {
                        continue;
                    };
                    state.strip_words.push((
                        starcore::native_surface::PixelRect::new(
                            target.x + hit.rect.x,
                            target.y + hit.rect.y,
                            hit.rect.width,
                            hit.rect.height,
                        ),
                        *word,
                    ));
                }
            }
            state.strip_panes = std::mem::take(&mut strip_panes);
            // The desk's player has no strip: its close is in AMP's slot,
            // wherever its placement puts the deck.
            if let Some(body) = desk_audio.filter(|_| state.preview_close.is_none()) {
                state.preview_close = scene.components.iter().find_map(|component| {
                    let Component::Surface { rect, surface } = component else {
                        return None;
                    };
                    if *rect != body.into() {
                        return None;
                    }
                    let close = amp_close(surface)?;
                    let target = scene
                        .placements
                        .iter()
                        .find(|p| p.source == body.into() && p.overlay.is_none())?
                        .target;
                    Some(starcore::native_surface::PixelRect::new(
                        target.x + close.x,
                        target.y + close.y,
                        close.width,
                        close.height,
                    ))
                });
            }
        }
        scene
    }
}

impl Controller for App {
    fn frame_interval(&self) -> Duration {
        let graphics = self.graphical.as_ref().unwrap();
        if graphics.rendered_version != self.seen_version
            || (self.layout.preview_open
                && self.editor.is_none()
                && !self.audio_here()
                && graphics
                    .thumbnail
                    .as_ref()
                    .is_some_and(|worker| !worker.output.is_empty()))
        {
            return Duration::ZERO;
        }
        if graphics.mode_start.is_some() {
            return Duration::from_millis(16);
        }
        let busy = (self.layout.preview_open
            && self.preview_animation.is_some()
            && !self.native_animation_playback())
            || self.view.loading
            || self.movie_loading_stage().is_some()
            || self.overlays.is_open()
            || self.places.is_some()
            || self.tab_picker.is_some()
            || self.graphical.as_ref().unwrap().video.is_some()
            || self.audio_path.is_some()
            || self.editor.is_some()
            || self.dnd.drag_active
            || self.graphical.as_ref().unwrap().authorization.is_some()
            || self.view.ops.iter().any(|op| {
                matches!(
                    op.tone,
                    panels::operations::Tone::Running | panels::operations::Tone::Pending
                )
            });
        if busy {
            Duration::from_millis(if std::env::var_os("SSH_CONNECTION").is_some() {
                67
            } else {
                33
            })
        } else {
            Duration::from_secs(1)
        }
    }
    fn output_pending(&mut self, pending: bool) {
        self.graphical.as_mut().unwrap().output_pending = pending;
    }
    fn attached(&mut self) {
        self.graphical.as_mut().unwrap().unattached_since = None;
        self.dnd.enabled = false;
        self.suspend_video();
        self.graphical.as_mut().unwrap().video_capable = false;
        self.graphical.as_mut().unwrap().cell_mode = false;
        self.graphical.as_mut().unwrap().animated_images = false;
        self.graphical.as_mut().unwrap().surface_mode = false;
        self.graphical.as_mut().unwrap().skin_mode = false;
        self.graphical.as_mut().unwrap().pixel_layout = false;
        self.graphics.set_mode(Mode::Off);
    }
    fn capabilities(
        &mut self,
        capabilities: starcore::terminal_graphics::capabilities::Capabilities,
    ) {
        if (!capabilities.audio_relay || capabilities.local_media)
            && self.graphical.as_ref().is_some_and(|s| s.audio_local)
        {
            let _ = self.audio.set_audio_local(false);
            self.close_audio_relay();
            self.graphical.as_mut().unwrap().audio_local = false;
        }
        if capabilities.audio_relay && !capabilities.local_media && !self.audio_here() {
            if let Err(error) = self.audio.set_audio_local(true) {
                self.audio_error = Some(error);
            } else {
                self.graphical.as_mut().unwrap().audio_local = true;
            }
        }
        // A new presentation connection needs a fresh audio epoch and credits.
        if capabilities.audio_relay && self.graphical.as_ref().is_some_and(|s| s.audio_local) {
            self.close_audio_relay();
            if let Err(error) = self.audio.set_audio_local(true) {
                self.audio_error = Some(error);
            }
        }
        self.graphical.as_mut().unwrap().video_capable = capabilities.video;
        self.graphical.as_mut().unwrap().video_player = capabilities.video_player;
        self.graphical.as_mut().unwrap().original_media = capabilities.original_media;
        self.graphical.as_mut().unwrap().local_media = capabilities.local_media;
        self.graphical.as_mut().unwrap().audio_relay_capable =
            capabilities.audio_relay && !capabilities.local_media;
        // STAR/PORT owns presentation. A relay cannot opt into a terminal UI.
        let state = self.graphical.as_mut().unwrap();
        if state.animated_images != capabilities.animated_images {
            state.image_source = None;
        }
        state.animated_images = capabilities.animated_images;
        state.list_pages = capabilities.list_page_v1;
        self.graphical.as_mut().unwrap().surface_mode = capabilities.native_surfaces;
        self.graphical.as_mut().unwrap().skin_mode =
            capabilities.native_surfaces && capabilities.native_skins;
        self.graphical.as_mut().unwrap().pixel_layout = capabilities.pixel_layout;
        self.graphics.set_mode(Mode::Off);
    }
    fn detached(&mut self) {
        self.suspend_video();
        // The session outlives its window, so a player left running would
        // keep sounding with nothing on screen to stop it. Detaching stops
        // music as it stops video, and reaps the STAR/AMP child.
        if self.layout.audio_active {
            self.stop_audio();
        }
        self.graphical.as_mut().unwrap().video_capable = false;
        self.save_workspace(true);
        self.graphical.as_mut().unwrap().authorization = None;
        if let Some(op) = self.dnd.import_op {
            self.core.send(Command::Cancel(op));
        }
        if let Some(op) = self.dnd.export_op {
            self.core.send(Command::Cancel(op));
        }
        Controller::input(self, Input::CancelPointer);
        self.graphical.as_mut().unwrap().unattached_since = Some(Instant::now());
    }
    fn tick(&mut self) {
        let _chrome =
            starcore::chrome::frame::padding_scope(self.graphical.as_ref().unwrap().padded_chrome);
        let _rack = panels::stack::rack_scope(
            self.layout.native_rack && self.layout.last.as_ref().is_some_and(layout::rack_browser),
            self.theme.desktop_chrome(),
            self.layout.balance_controls(),
        );
        App::tick(self);
        self.tick_video();
        let state = self.graphical.as_mut().unwrap();
        if state.gallery.get_mut().as_mut().is_some_and(gallery::Gallery::poll) {
            self.repaint = true;
        }
        if let Some(start) = state.mode_start {
            self.repaint = true;
            if start.elapsed() >= Duration::from_millis(128) {
                state.mode_start = None;
            }
        }
        if !self.layout.last.as_ref().is_some_and(|r| r.adaptive)
            && state.viewport.is_some_and(|v| state.rail.poll(v))
        {
            self.repaint = true;
        }
        let phase = self
            .movie_loading_stage()
            .map(|_| (self.animation_started.elapsed().as_millis() / 120) as usize);
        if self.graphical.as_ref().unwrap().loading_phase != phase {
            self.graphical.as_mut().unwrap().loading_phase = phase;
            self.repaint = true;
        }
        if let Some(op) = self.pending_elevated_delete.take() {
            // No controlling TTY exists on a headless SSH host. -S uses stdin
            // while retaining sudo's parent-process timestamp scope, shared by
            // this process's subsequent narrowly scoped -n delete workers.
            let child = std::process::Command::new("sudo")
                .args(["-S", "-v", "-p", ""])
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
            match child {
                Ok(mut child) => {
                    if let Some(input) = child.stdin.take() {
                        self.graphical.as_mut().unwrap().authorization = Some(Authorization {
                            op,
                            child,
                            input,
                            secret: vec![],
                        });
                    }
                }
                Err(error) => {
                    self.note = Some((
                        format!("Administrator authorization failed: {error}"),
                        NoteLevel::Error,
                        Instant::now(),
                    ))
                }
            }
        }
        let result = self
            .graphical
            .as_mut()
            .unwrap()
            .authorization
            .as_mut()
            .and_then(|auth| auth.child.try_wait().ok().flatten());
        if let Some(status) = result {
            let auth = self
                .graphical
                .as_mut()
                .unwrap()
                .authorization
                .take()
                .unwrap();
            if status.success() {
                self.core.send(Command::QueueElevatedDelete(auth.op));
            } else {
                self.note = Some((
                    "Administrator authorization was cancelled or denied".into(),
                    NoteLevel::Error,
                    Instant::now(),
                ));
            }
        }
    }
    fn scene(&mut self, viewport: Viewport) -> Scene {
        let mut scene = self.compose_scene(viewport);
        if self.theme.rack.desk().is_some() {
            for component in &mut scene.components {
                if let Component::Surface { surface, .. } = component {
                    crate::ui::desk::keep_type_size(surface);
                }
            }
        }
        scene
    }
    fn input(&mut self, input: Input) {
        if self.picker.is_some() {
            if !matches!(input, Input::Pointer { .. }) {
                self.cancel_picker_click();
            }
            match input {
                Input::Key { code, modifiers } => {
                    if let Some(code) = key_code(&code) {
                        self.key(KeyEvent::new(code, starcore::crossterm::event::KeyModifiers::from_bits_truncate(modifiers)));
                    }
                }
                Input::Pointer { action, button, x, y, pixel, .. } => {
                    self.picker_pointer(&action, button, [x, y], pixel);
                }
                Input::Paste { text } => { self.picker_paste(&text); }
                _ => {}
            }
            return;
        }
        let _chrome =
            starcore::chrome::frame::padding_scope(self.graphical.as_ref().unwrap().padded_chrome);
        let _rack = panels::stack::rack_scope(
            self.layout.native_rack && self.layout.last.as_ref().is_some_and(layout::rack_browser),
            self.theme.desktop_chrome(),
            self.layout.balance_controls(),
        );
        if self.graphical.as_ref().unwrap().authorization.is_some() {
            use std::io::Write;
            let mut cancel = false;
            if let Input::Paste { text } = &input {
                let auth = self
                    .graphical
                    .as_mut()
                    .unwrap()
                    .authorization
                    .as_mut()
                    .unwrap();
                for c in text.chars().filter(|c| !c.is_control()) {
                    if auth.secret.len() + c.len_utf8() > 4096 {
                        break;
                    }
                    let mut bytes = [0; 4];
                    auth.secret
                        .extend_from_slice(c.encode_utf8(&mut bytes).as_bytes());
                    bytes.fill(0);
                }
            }
            if let Input::Key { code, modifiers } = &input {
                if let Some(code) = key_code(code) {
                    let auth = self
                        .graphical
                        .as_mut()
                        .unwrap()
                        .authorization
                        .as_mut()
                        .unwrap();
                    match code {
                        KeyCode::Esc => cancel = true,
                        KeyCode::Char(c)
                            if *modifiers == 0
                                || *modifiers
                                    == starcore::crossterm::event::KeyModifiers::SHIFT.bits() =>
                        {
                            let mut bytes = [0; 4];
                            if auth.secret.len() < 4096 {
                                auth.secret
                                    .extend_from_slice(c.encode_utf8(&mut bytes).as_bytes());
                            }
                            bytes.fill(0);
                        }
                        KeyCode::Enter => {
                            let _ = auth.input.write_all(&auth.secret);
                            let _ = auth.input.write_all(b"\n");
                            auth.secret.fill(0);
                            auth.secret.clear();
                        }
                        KeyCode::Backspace => {
                            let mut length = auth.secret.len().saturating_sub(1);
                            while length > 0 && auth.secret[length] & 0xc0 == 0x80 {
                                length -= 1;
                            }
                            auth.secret[length..].fill(0);
                            auth.secret.truncate(length);
                        }
                        _ => {}
                    }
                }
            }
            if cancel {
                self.graphical.as_mut().unwrap().authorization = None;
                self.note = Some((
                    "Administrator authorization cancelled".into(),
                    NoteLevel::Warning,
                    Instant::now(),
                ));
            }
            return;
        }
        if let Input::Paste { text } = &input {
            if self.extension_editor_paste(text) {
                return;
            }
        }
        match input {
            Input::Notice { message } => {
                if let Some(body) = message.strip_prefix("STARFOLD_UPDATE\n") {
                    if body.len() <= 128 * 1024 && self.pending_update_notices.len() < 4 {
                        self.pending_update_notices.push_back(
                            body.lines()
                                .map(|s| s.chars().filter(|c| !c.is_control()).collect())
                                .collect(),
                        );
                        self.repaint = true;
                    }
                    return;
                }
                self.note = Some((message.clone(), NoteLevel::Warning, Instant::now()));
                let state = self.graphical.as_mut().unwrap();
                if let Some(video) = &mut state.video {
                    video.warning = Some(message.clone());
                }
                self.repaint = true;
            }
            Input::Play { path } => self.launch_movie(path),
            Input::Key { code, modifiers } => {
                self.reveal_video_controls();
                if self.video_picker_key(&code, modifiers) {
                    return;
                }
                if self.graphical.as_ref().unwrap().video_scrub.is_some() {
                    self.cancel_video_scrub();
                    if code == "escape" {
                        return;
                    }
                }
                if self.video_key(&code, modifiers) {
                    return;
                }
                // Navigation or opening a modal ends the captured file gesture.
                if self.graphical.as_ref().unwrap().drag.is_some()
                    || self.layout.preview_resize.is_some()
                    || self.graphical.as_ref().unwrap().audio_pointer_held
                {
                    Controller::input(self, Input::CancelPointer);
                    if code == "escape" {
                        return;
                    }
                }
                if let Some(code) = key_code(&code) {
                    self.key(KeyEvent::new(
                        code,
                        starcore::crossterm::event::KeyModifiers::from_bits_truncate(modifiers),
                    ));
                }
            }
            Input::Pointer {
                action,
                button,
                x,
                y,
                pixel,
                modifiers,
            } => {
                if self.graphical.as_ref().unwrap().video_fullscreen.is_some() {
                    self.reveal_video_controls();
                    self.video_pointer(&action, button, x, y);
                    return;
                }
                if let Some(places) = self.places.as_mut() {
                    let state = self.graphical.as_ref().unwrap();
                    if let Some(v) = state.viewport.filter(|_| self.layout.outline
                        && state.supports_dropdown())
                    {
                        let [px, py] = pixel.unwrap_or_else(|| [
                            (2 * u32::from(x) + 1) * v.width / (2 * u32::from(v.columns.max(1))),
                            (2 * u32::from(y) + 1) * v.height / (2 * u32::from(v.rows.max(1))),
                        ]);
                        if let Some(answer) = places.dropdown_pointer(&action, button, px, py) {
                            self.place_action(answer);
                        }
                        return;
                    }
                }
                if self.video_picker_pointer(&action, button, x, y) {
                    return;
                }
                if self.overlays.is_open() && matches!(action.as_str(), "down" | "up") {
                    tracing::debug!(%action, button, x, y, ?pixel, "Graphical modal pointer received");
                }
                if self.graphical_preview_resize(&action, button, pixel, x, y) {
                    return;
                }
                if self.native_preview_close_pointer(&action, button, x, y, pixel, modifiers) {
                    return;
                }
                if self.native_audio_pointer(&action, button, x, y, pixel) {
                    return;
                }
                if self.graphical.as_ref().unwrap().drag.is_some()
                    && (self.overlays.is_open()
                        || self.places.is_some()
                        || self.tab_picker.is_some())
                {
                    Controller::input(self, Input::CancelPointer);
                    return;
                }
                let state = self.graphical.as_ref().unwrap();
                if state.placements.is_empty() {
                    self.graphical_pointer(&action, button, x, y, modifiers);
                } else if let Some(v) = state.viewport {
                    let project = |p: &starcore::terminal_graphics::placement::Placement,
                                   captured| {
                        match pixel {
                            Some([px, py]) if px < v.width && py < v.height => {
                                p.pointer_pixels(px, py, captured)
                            }
                            Some(_) => None,
                            None => p.pointer(v, x, y, captured),
                        }
                    };
                    let captured = (self.bars.held().is_some() || state.video_scrub.is_some())
                        && matches!(action.as_str(), "drag" | "up");
                    let placement = if captured {
                        state.pointer_capture.as_ref()
                    } else {
                        state
                            .placements
                            .iter()
                            .rev()
                            .find(|p| project(p, false).is_some())
                    }
                    .cloned();
                    if let Some(p) = placement {
                        if let Some((sx, mut sy)) = project(&p, captured) {
                            // CORE's padded third row straddles Outline's fixed-height
                            // toolbar and the path below it. Resolve that shared row
                            // at the same pixel boundary used to paint the toolbar.
                            if self.layout.outline && sy == p.source.y + 2 && p.overlay.is_none()
                                && self.layout.last.as_ref().is_some_and(|regions| {
                                    let stack = regions.rect_of(ModuleId::Stack);
                                    p.source == stack.into() || (self.commander &&
                                        (p.source == regions.pane(0).into() || p.source == regions.pane(1).into()))
                                })
                            {
                                let py = pixel.map_or_else(
                                    || (2 * u32::from(y) + 1) * v.height / (2 * u32::from(v.rows.max(1))),
                                    |[_, py]| py,
                                );
                                let edge = u32::from(p.target.y) + rack_scene::OUTLINE_MENU_HEIGHT;
                                sy = p.source.y + if py < edge { 1 } else { 3 };
                            }
                            if self.overlays.is_open() && action == "down" {
                                tracing::debug!(sx, sy, source = ?p.source, target = ?p.target, "Graphical modal pointer projected");
                            }
                            if action == "down" {
                                self.graphical.as_mut().unwrap().pointer_capture = Some(p);
                            }
                            if !captured && !self.overlays.is_open() && self.tab_picker.is_none() {
                                let tiles = &self.graphical.as_ref().unwrap().tiles;
                                if let Some((_, row)) = tiles.iter().find(|(area, _)| area.contains((sx, sy).into())) {
                                    sy = *row;
                                }
                            }
                            self.graphical_pointer(&action, button, sx, sy, modifiers);
                        }
                    } else if action == "up" {
                        Controller::input(self, Input::CancelPointer);
                    } else if action == "drag" {
                        self.dnd.hover = None;
                        self.dnd.hover_coords = None;
                        self.repaint = true;
                    }
                    if action == "up" {
                        self.graphical.as_mut().unwrap().pointer_capture = None;
                    }
                }
            }
            Input::Paste { text } => {
                if let Some(input) = &mut self.graphical.as_mut().unwrap().video_subtitle_input {
                    input.extend(
                        text.chars()
                            .filter(|c| !c.is_control())
                            .take(4096usize.saturating_sub(input.len())),
                    );
                    self.repaint = true;
                    return;
                }
                if self.editor.is_some() {
                    self.editor_paste(&text);
                } else if self.overlays.paste(&text) {
                    self.repaint = true;
                } else if let Some(input) = self.filter.as_mut() {
                    input.paste(&text);
                    self.core.send(Command::SetFilter(input.text().into()));
                }
            }
            Input::Osc72 { text } => {
                let kind = wire_dnd::Message::parse(&text).and_then(|m| m.get("t"));
                self.dnd_message(&text);
                if kind == Some("o") && self.dnd.drag_active {
                    let state = self.graphical.as_mut().unwrap();
                    if state.drag.is_none() {
                        if let Some(offer) = self.dnd.offer.as_ref() {
                            state.drag = Some(Drag {
                                regions: self.layout.last.clone(),
                                origin: (0, 0),
                                stack: offer.source_stack,
                                sources: offer.sources.clone(),
                                started: true,
                                desktop: true,
                            });
                        }
                    }
                    if let Some(drag) = state.drag.as_mut() {
                        drag.desktop = true;
                        drag.started = true;
                    }
                }
                if matches!(kind, Some("M" | "E" | "R"))
                    || (kind == Some("e") && !self.dnd.drag_active)
                {
                    self.graphical.as_mut().unwrap().drag = None;
                    self.graphical.as_mut().unwrap().pointer_capture = None;
                }
            }
            Input::CancelPointer => {
                self.repaint |= std::mem::take(&mut self.graphical.as_mut().unwrap().swap_hovered);
                self.cancel_video_scrub();
                self.layout.preview_resize = None;
                self.graphical.as_mut().unwrap().pointer_capture = None;
                self.graphical.as_mut().unwrap().audio_pointer_held = false;
                if self
                    .graphical
                    .as_ref()
                    .unwrap()
                    .drag
                    .as_ref()
                    .is_some_and(|drag| !drag.desktop)
                {
                    self.graphical.as_mut().unwrap().drag = None;
                    self.dnd.drag_active = false;
                    self.dnd.offer = None;
                    self.dnd.hover = None;
                    self.dnd.hover_coords = None;
                }
                // Desktop OSC 72 transfers have their own lifetime; switching
                // windows must not erase their source offer or received data.
                self.mouse(MouseEvent {
                    kind: MouseEventKind::Up(MouseButton::Left),
                    column: 0,
                    row: 0,
                    modifiers: starcore::crossterm::event::KeyModifiers::empty(),
                });
            }
            _ => {}
        }
    }
    fn media(&mut self, message: starcore::terminal_graphics::media::ToHost) {
        use starcore::terminal_graphics::media::ToHost;
        let state = self.graphical.as_mut().unwrap();
        match &message {
            ToHost::AudioCredit {
                session,
                epoch,
                blocks,
            } if state.audio_local
                && *session == self.audio_activation
                && state.audio_epoch == Some(*epoch) =>
            {
                if let Err(error) = self
                    .audio
                    .control("audio_credit", Some((*blocks).min(8) as f64))
                {
                    self.audio_error = Some(error);
                }
                return;
            }
            ToHost::AudioError {
                session,
                epoch,
                message,
            } if *session == self.audio_activation && state.audio_epoch == Some(*epoch) => {
                self.audio_error = Some(message.clone());
                // A local-device failure must not start sound on the host.
                let _ = self.audio.control("pause", None);
                self.close_audio_relay();
                return;
            }
            _ => {}
        }
        if let Some(video) = &mut self.graphical.as_mut().unwrap().video {
            video.receive(message);
        }
    }
    fn media_chunks(&mut self) -> Vec<ServerMessage> {
        use starcore::terminal_graphics::media::ToClient;
        let mut messages = Vec::new();
        let state = self.graphical.as_ref().unwrap();
        for _ in 0..2 {
            let Some((epoch, samples)) = self.audio.take_audio_block() else {
                break;
            };
            if state.audio_local && state.audio_epoch == Some(epoch) {
                messages.push(ServerMessage::Media {
                    message: ToClient::AudioChunk {
                        session: self.audio_activation,
                        epoch,
                        samples,
                    },
                });
            }
        }
        // The session's bounded media lane reserves room for two messages.
        if messages.is_empty() {
            messages.extend(
                self.graphical
                    .as_mut()
                    .unwrap()
                    .video
                    .as_mut()
                    .map(|v| v.chunks())
                    .unwrap_or_default(),
            );
        }
        messages
    }
    fn effects(&mut self) -> Vec<ServerMessage> {
        let state = self.graphical.as_mut().unwrap();
        let mut effects = std::mem::take(&mut state.effects);
        if let Some(video) = &mut state.video {
            effects.extend(video.effects());
        }
        if let Some(rx) = &state.wire {
            effects.extend(rx.try_iter().take(32).map(|out| ServerMessage::Osc72 {
                id: 0,
                meta: out.meta,
                payload: out.payload,
            }));
        }
        effects
    }
    fn closed(&self) -> bool {
        self.quit
            || self.graphical.as_ref().is_some_and(|state| {
                state
                    .unattached_grace
                    .zip(state.unattached_since)
                    .is_some_and(|(grace, since)| since.elapsed() >= grace)
            })
    }
    fn shutdown(&mut self) {
        self.save_workspace(true);
        self.stop_video();
        self.editor = None;
        self.stop_audio();
        self.session_writer = None;
        self.core.send(Command::Shutdown);
    }
}

impl App {
    pub(super) fn graphical_video_snapshot(&self) -> Option<session::VideoSession> {
        let state = self.graphical.as_ref()?;
        let video = state.video.as_ref()?;
        let remember = |selection: &starcore::media::tracks::Selection| {
            use starcore::media::tracks::Selection;
            match selection {
                Selection::Auto => session::TrackSelection::Auto,
                Selection::Off => session::TrackSelection::Off,
                Selection::Stream(index) => session::TrackSelection::Stream(*index),
                Selection::External(path) => session::TrackSelection::External(path.clone()),
            }
        };
        Some(session::VideoSession {
            path: state.video_path.clone()?,
            position: state
                .video_scrub
                .as_ref()
                .map_or(video.position, |scrub| scrub.position),
            paused: video.paused || video.finished,
            volume: video.volume,
            mode: state.video_mode,
            audio: remember(&video.options.audio),
            subtitle: remember(&video.options.subtitle),
        })
    }

    fn suspend_video(&mut self) {
        let saved = self.video_resume_snapshot();
        let rows = self.layout.native_preview_rows;
        self.stop_video();
        self.layout.native_preview_rows = rows;
        self.resume_video = saved;
    }

    pub(super) fn audio_output_word(&self) -> Option<panels::Word> {
        let state = self.graphical.as_ref()?;
        (self.audio_here() && state.audio_relay_capable)
            .then_some(panels::Word::AudioOutput(state.audio_local))
    }
    pub(super) fn close_audio_relay(&mut self) {
        let Some(state) = self.graphical.as_mut() else {
            return;
        };
        if state.audio_epoch.take().is_some() {
            state.effects.push(ServerMessage::Media {
                message: starcore::terminal_graphics::media::ToClient::AudioClose {
                    session: self.audio_activation,
                },
            });
        }
        self.audio.discard_audio_blocks();
    }
    pub(super) fn toggle_audio_output(&mut self) {
        if self.audio_output_word().is_none() {
            return;
        }
        if !self.audio.audio_relay_available() {
            self.note = Some((
                "Update STAR/AMP for local SSH audio playback".into(),
                NoteLevel::Warning,
                Instant::now(),
            ));
            self.repaint = true;
            return;
        }
        let local = !self.graphical.as_ref().unwrap().audio_local;
        self.close_audio_relay();
        if let Err(error) = self.audio.set_audio_local(local) {
            self.audio_error = Some(error);
        } else {
            self.graphical.as_mut().unwrap().audio_local = local;
            self.audio_error = None;
        }
        self.repaint = true;
    }
    pub(super) fn movie_details_preview(&self) -> Option<Preview> {
        let state = self.graphical.as_ref()?;
        if state.video.is_some() || state.video_pending.is_some() {
            return None;
        }
        match self.view.preview.as_deref()? {
            Preview::Video { metadata, poster, .. } => {
                let mut details = (**metadata).clone();
                // The video provider already decoded a frame. Artwork lookup
                // is optional and may be disabled, offline or have no match.
                details.image.get_or_insert_with(|| Arc::clone(&poster.pixels));
                if !state.can_play_video() {
                    details.notice = Some("Playback unavailable in this viewer".into());
                }
                Some(Preview::Document(details))
            }
            _ => None,
        }
    }
    fn pending_movie_error(&self, pending: &Path) -> Option<String> {
        let state = self.core.state();
        let (path, preview) = state.preview.as_ref()?;
        if path != pending {
            return None;
        }
        match preview.as_ref() {
            Preview::Error(error) => Some(error.clone()),
            Preview::Document(document) if document.kind != "Loading preview…" => {
                Some(document.notice.clone().unwrap_or_else(|| {
                    "Movie preview could not start; try opening it again".into()
                }))
            }
            _ => None,
        }
    }
    fn movie_loading_stage(&self) -> Option<&'static str> {
        if !self.layout.preview_open {
            return None;
        }
        let state = self.graphical.as_ref()?;
        if let Some(path) = state.video_pending.as_ref().or(state.direct_play.as_ref()) {
            return self
                .pending_movie_error(path)
                .is_none()
                .then_some("Loading movie…");
        }
        if let Some(video) = &state.video {
            return (video.buffering && !video.finished).then_some(if video.position > 0. {
                "Buffering movie…"
            } else {
                "Starting playback…"
            });
        }
        if matches!(self.view.preview.as_deref(), Some(Preview::Error(_))) {
            return None;
        }
        if (self.view.preview.is_none()
            || matches!(self.view.preview.as_deref(), Some(Preview::Document(document))
                    if document.kind == "Loading preview…"))
            && self.last_preview_for.as_ref().is_some_and(|path| {
                crate::fold::file_type::classify(path, &[])
                    == crate::fold::file_type::FileType::Video
            })
        {
            return Some("Loading movie…");
        }
        None
    }
    fn movie_loading_scene(&self, scene: &mut Scene, regions: &Regions) {
        let Some(stage) = self.movie_loading_stage() else {
            return;
        };
        let state = self.graphical.as_ref().unwrap();
        if state.cell_mode {
            return;
        }
        let area = regions.rect_of(ModuleId::Preview);
        let rect = if state.video.is_none() {
            panels::preview::content_rect(area)
        } else {
            video_image_body(area, state.uses_pixel_layout())
        };
        if rect.is_empty() {
            return;
        }
        let cw = (scene.viewport.width / u32::from(scene.viewport.columns)).max(1) as u16;
        let ch = (scene.viewport.height / u32::from(scene.viewport.rows)).max(1) as u16;
        let target = rack_scene::pixel_bounds(rect, (cw, ch), &scene.placements);
        let mut surface = starcore::native_surface::Surface::new(
            target.width.max(1),
            target.height.max(1),
            hex(self.theme.panel_bg),
        )
        .with_physical_text();
        let mid = surface.height / 2;
        let pad = 8.min(surface.width / 4);
        surface.text_centered(
            starcore::native_surface::PixelRect::new(
                pad,
                mid.saturating_sub(24),
                surface.width.saturating_sub(pad * 2),
                28.min(surface.height),
            ),
            format!("{} {stage}", self.reading_spinner()),
            &hex(self.theme.accent),
            starcore::native_surface::Metrics::from_cell(cw, ch)
                .font
                .clamp(12, 18),
            true,
        );
        if surface.height >= 70 {
            surface.text_centered(
                starcore::native_surface::PixelRect::new(
                    pad,
                    mid + 12,
                    surface.width.saturating_sub(pad * 2),
                    20,
                ),
                if state.video.is_some() {
                    "Preparing video frames…"
                } else {
                    "Reading video from storage…"
                },
                &hex(self.theme.dim),
                12,
                false,
            );
        }
        scene.components.push(Component::Surface {
            rect: rect.into(),
            surface,
        });
    }
    pub(super) fn draw_movie_loading(&self, area: Rect, buf: &mut Buffer) {
        let Some(stage) = self.movie_loading_stage() else {
            return;
        };
        // Visible in the empty picture area until the client has a frame;
        // the timeline status remains visible during later buffering too.
        let body = panels::preview::content_rect(area);
        if body.is_empty() {
            return;
        }
        let style = Style::default()
            .fg(panels::rgb(self.theme.accent))
            .bg(panels::rgb(self.theme.panel_bg));
        for y in body.y..body.bottom() {
            buf.set_string(body.x, y, " ".repeat(usize::from(body.width)), style);
        }
        let text = starcore::text::truncate(
            &format!("{} {stage}", self.reading_spinner()),
            usize::from(body.width),
        );
        let x = body.x + body.width.saturating_sub(starcore::wrap::width_of(&text)) / 2;
        buf.set_string(x, body.y + body.height / 2, text, style);
    }
    pub(super) fn video_words(&self) -> Option<Vec<panels::Word>> {
        let state = self.graphical.as_ref()?;
        if !state.video_capable
            || !matches!(self.view.preview.as_deref(), Some(Preview::Video { .. }))
        {
            return None;
        }
        let paused = state.video.as_ref().is_none_or(|v| v.paused || v.finished);
        let volume = state.video.as_ref().map_or(80, |v| v.volume);
        let mut words = vec![
            panels::Word::VideoPlay(paused),
            panels::Word::VideoMute(volume),
            panels::Word::VideoVolumeDown,
            panels::Word::VideoVolumeUp,
            panels::Word::VideoExpand(state.video_expanded.is_some()),
            panels::Word::Close,
        ];
        if state.original_media && !state.local_media {
            words.push(panels::Word::VideoMode(state.video_mode));
        }
        Some(words)
    }
    pub(super) fn stop_video(&mut self) {
        self.resume_video = None;
        let Some(state) = self.graphical.as_mut() else {
            return;
        };
        if let Some(video) = state.video.take() {
            state.effects.push(video.close());
        }
        if state.video_fullscreen.take().is_some() && state.video_player {
            state
                .effects
                .push(ServerMessage::Fullscreen { enabled: false });
        }
        state.video_picker = None;
        state.video_picker_controls = None;
        state.video_subtitle_input = None;
        state.video_scrub = None;
        state.video_path = None;
        state.video_pending = None;
        state.direct_play = None;
        state.direct_fullscreen = false;
        state.video_timeline = None;
        state.video_controls = None;
        state.video_control_rect = None;
        state.video_control_request = None;
        if let Some(rows) = state.video_expanded.take() {
            self.layout.native_preview_rows = rows;
        }
    }
    pub(super) fn activate_video_entry(&mut self, path: PathBuf) {
        if self
            .resume_video
            .as_ref()
            .is_some_and(|saved| saved.path != path)
        {
            self.resume_video = None;
        }
        if self.audio_path.is_some() {
            self.stop_audio();
        }
        self.layout.preview_open = true;
        self.layout.focus_set(ModuleId::Preview);
        if !matches!(self.view.preview.as_deref(), Some(Preview::Video { path: ready, .. }) if ready == &path)
        {
            self.last_preview_for = None;
        }
        self.graphical.as_mut().unwrap().video_pending = Some(path);
        self.repaint = true;
    }
    fn tick_video(&mut self) {
        if let Some(saved) = &self.resume_video {
            let state = self.graphical.as_mut().unwrap();
            if state.can_play_video()
                && self.layout.preview_open
                && state.video.is_none()
                && state.direct_play.is_none()
                && state.video_pending.is_none()
            {
                state.video_mode = saved.mode.min(2);
                state.direct_play = Some(saved.path.clone());
                state.direct_fullscreen = false;
                if let Some(parent) = saved.path.parent() {
                    if parent != self.core.state().active_frame().dir {
                        self.core.send(Command::Push(parent.into()));
                    }
                }
            }
        }
        if let Some(path) = self.graphical.as_ref().unwrap().direct_play.clone() {
            let found = {
                let state = self.core.state();
                state
                    .rows(state.active_frame())
                    .iter()
                    .position(|entry| entry.path == path)
            };
            if let Some(index) = found {
                if self.view.cursor_path.as_ref() == Some(&path) {
                    self.graphical.as_mut().unwrap().direct_play = None;
                    self.activate_video_entry(path);
                } else {
                    self.core.send(Command::CursorTo(index));
                }
            } else {
                let ready = {
                    let state = self.core.state();
                    !state.loading
                        && state.active_listing().is_some()
                        && path.parent() == Some(state.active_frame().dir.as_path())
                };
                if ready {
                    self.resume_video = None;
                    let state = self.graphical.as_mut().unwrap();
                    state.direct_play = None;
                    state.direct_fullscreen = false;
                    self.note = Some((
                        format!("Movie not found: {}", path.display()),
                        NoteLevel::Error,
                        Instant::now(),
                    ));
                    self.repaint = true;
                }
            }
        }
        let mut actions = Vec::new();
        if let Some(controls) = self
            .graphical
            .as_ref()
            .and_then(|g| g.video_controls.as_ref())
        {
            let (changed, error) = controls.poll();
            self.repaint |= changed;
            if let Some(error) = error {
                self.note = Some((error, NoteLevel::Warning, Instant::now()));
            }
            while let Some(action) = controls.action() {
                actions.push(action);
            }
        }
        if let Some(controls) = self
            .graphical
            .as_ref()
            .unwrap()
            .video_picker_controls
            .as_ref()
        {
            let (changed, _) = controls.poll();
            self.repaint |= changed;
            while let Some(action) = controls.action() {
                actions.push(action);
            }
        }
        for (action, value) in actions {
            self.video_transport_action(&action, value);
        }
        if let Some(pending) = self.graphical.as_ref().unwrap().video_pending.clone() {
            let cursor_matches = self.view.cursor_path.as_ref().is_some_and(|cursor| {
                cursor == &pending
                    || self.core.state().archive_materialized.get(cursor) == Some(&pending)
            });
            if !self.layout.preview_open || !cursor_matches {
                self.graphical.as_mut().unwrap().video_pending = None;
            } else if matches!(self.view.preview.as_deref(), Some(Preview::Video { path, .. }) if path == &pending)
            {
                self.graphical.as_mut().unwrap().video_pending = None;
                self.video_action(panels::Word::VideoPlay(true));
                if let Some(saved) = self.resume_video.take() {
                    if let Some(video) = self.graphical.as_mut().unwrap().video.as_mut() {
                        let restore = |selection: session::TrackSelection| {
                            use starcore::media::tracks::Selection;
                            match selection {
                                session::TrackSelection::Auto => Selection::Auto,
                                session::TrackSelection::Off => Selection::Off,
                                session::TrackSelection::Stream(index) => Selection::Stream(index),
                                session::TrackSelection::External(path) => {
                                    Selection::External(path)
                                }
                            }
                        };
                        let position = if saved.position.is_finite() {
                            saved.position.max(0.)
                        } else {
                            0.
                        };
                        let duration = match self.view.preview.as_deref() {
                            Some(Preview::Video { poster, .. }) => poster.duration,
                            _ => 0.,
                        };
                        video.restore_playback(
                            if duration > 0. {
                                position.min(duration)
                            } else {
                                position
                            },
                            starcore::media::tracks::PlaybackOptions {
                                audio: restore(saved.audio),
                                subtitle: restore(saved.subtitle),
                            },
                            saved.paused,
                            saved.volume,
                        );
                    }
                }
                if self.graphical.as_mut().unwrap().direct_fullscreen {
                    self.graphical.as_mut().unwrap().direct_fullscreen = false;
                    self.toggle_video_fullscreen(true);
                }
            } else if let Some(error) = self.pending_movie_error(&pending) {
                self.graphical.as_mut().unwrap().video_pending = None;
                self.graphical.as_mut().unwrap().direct_play = None;
                self.resume_video = None;
                self.note = Some((error, NoteLevel::Error, Instant::now()));
                self.repaint = true;
            }
        }
        let path = match self.view.preview.as_deref() {
            Some(Preview::Video { path, .. }) => Some(path),
            _ => None,
        };
        let stop = self
            .graphical
            .as_ref()
            .unwrap()
            .video_path
            .as_ref()
            .is_some_and(|p| Some(p) != path)
            || !self.layout.preview_open
            || self.editor.is_some()
            || self.audio_here();
        if stop {
            self.stop_video();
            return;
        }
        let state = self.graphical.as_mut().unwrap();
        if state.video_mode == 0 {
            if let Some(video) = state.video.as_mut().filter(|v| v.original && v.finished) {
                if let Some(error) = video
                    .warning
                    .clone()
                    .filter(|v| v.starts_with("Video preview:") || v.starts_with("Original media:"))
                {
                    video.set_original(false);
                    self.note = Some((
                        format!("Original playback failed; using Preview: {error}"),
                        NoteLevel::Warning,
                        Instant::now(),
                    ));
                    self.repaint = true;
                }
            }
        }
        let visible = state.video_scrub.is_some() || state.video_picker.is_some()
            || state.video_subtitle_input.is_some()
            || state.video.as_ref().is_none_or(|v| v.paused || v.finished)
            || state
                .video_overlay_at
                .is_some_and(|at| at.elapsed() < Duration::from_secs(3));
        if visible != state.video_overlay_visible {
            state.video_overlay_visible = visible;
            self.repaint = true;
        }
    }

    pub(super) fn video_action(&mut self, word: panels::Word) {
        if self.video_words().is_none() {
            return;
        }
        tracing::debug!(?word, "Video preview action");
        self.layout.focus_set(ModuleId::Preview);
        match word {
            panels::Word::VideoMode(_) => self.cycle_video_mode(),
            panels::Word::VideoPlay(_) => {
                if self.graphical.as_ref().unwrap().video.is_none() {
                    let Some(Preview::Video { path, .. }) = self.view.preview.as_deref() else {
                        return;
                    };
                    let path = path.clone();
                    // The poster is already loaded. Audio cleanup normally
                    // invalidates it; reloading introduces a Loading state
                    // that would cancel this newly started video.
                    if self.audio_path.is_some() {
                        let preview_for = self.last_preview_for.clone();
                        self.stop_audio();
                        self.last_preview_for = preview_for;
                    }
                    let state = self.graphical.as_mut().unwrap();
                    state.video_sequence += 1;
                    state.video =
                        Some(starcore::terminal_graphics::media::Host::new_with_original(
                            path.clone(),
                            format!("video-{}-1", state.video_sequence),
                            state.video_sequence,
                            state.local_media,
                            state.original_media && state.video_mode != 2,
                        ));
                    state.video.as_mut().unwrap().set_control(false, 80);
                    if let Some(placement) = state.placements.iter().find(|p| {
                        self.layout
                            .last
                            .as_ref()
                            .is_some_and(|r| p.source == r.rect_of(ModuleId::Preview).into())
                    }) {
                        if let Some(video) = state.video.as_mut() {
                            video.set_bounds(
                                u32::from(placement.target.width.saturating_sub(24)),
                                u32::from(placement.target.height.saturating_sub(80)),
                            );
                        }
                    }
                    state.video_path = Some(path);
                } else {
                    let v = self.graphical.as_mut().unwrap().video.as_mut().unwrap();
                    if v.finished {
                        v.restart(0.0);
                        v.set_control(false, v.volume);
                    } else {
                        v.set_control(!v.paused, v.volume);
                    }
                }
            }
            panels::Word::VideoMute(_)
            | panels::Word::VideoVolumeDown
            | panels::Word::VideoVolumeUp => {
                let state = self.graphical.as_mut().unwrap();
                if let Some(v) = state.video.as_mut() {
                    let volume = match word {
                        panels::Word::VideoMute(_) => {
                            if v.volume == 0 {
                                state.video_unmuted_volume.unwrap_or(80)
                            } else {
                                state.video_unmuted_volume = Some(v.volume);
                                0
                            }
                        }
                        panels::Word::VideoVolumeDown => v.volume.saturating_sub(10),
                        _ => v.volume.saturating_add(10).min(100),
                    };
                    v.set_control(v.paused, volume);
                }
            }
            panels::Word::VideoExpand(_) => {
                let state = self.graphical.as_mut().unwrap();
                if let Some(rows) = state.video_expanded.take() {
                    self.layout.native_preview_rows = rows;
                } else {
                    state.video_expanded = Some(self.layout.native_preview_rows);
                    self.layout.native_preview_rows = Some(u16::MAX);
                }
            }
            _ => {}
        }
        self.repaint = true;
    }
    fn video_stream_label(video: &starcore::terminal_graphics::media::Host) -> String {
        if video.local_playback() {
            return "local".into();
        }
        if video.original {
            let bitrate = if video.source_bitrate > 0 {
                format!(" · {:.1} Mb/s", video.source_bitrate as f64 / 1_000_000.0)
            } else {
                String::new()
            };
            return format!(
                "SSH stream · Original{bitrate} · buffer {:.1} MiB · dropped {}",
                video.buffered_bytes as f64 / 1_048_576.0,
                video.dropped_frames
            );
        }
        format!(
            "SSH stream · Preview · up to {}p · H.264/AAC",
            match video.quality {
                starcore::media::Quality::Low => 360,
                starcore::media::Quality::Balanced => 480,
                starcore::media::Quality::High => 720,
            }
        )
    }
    fn cycle_video_mode(&mut self) {
        let state = self.graphical.as_mut().unwrap();
        if !state.original_media || state.local_media {
            return;
        }
        let next = (state.video_mode + 1) % 3;
        if next != 2
            && state.video.as_ref().is_some_and(|video| {
                !matches!(
                    video.options.subtitle,
                    starcore::media::tracks::Selection::Off
                        | starcore::media::tracks::Selection::Auto
                )
            })
        {
            self.note = Some((
                "Turn subtitles off before selecting Original mode".into(),
                NoteLevel::Warning,
                Instant::now(),
            ));
            self.repaint = true;
            return;
        }
        state.video_mode = next;
        if let Some(video) = &mut state.video {
            video.set_original(state.video_mode != 2);
        }
        self.repaint = true;
    }
    fn video_key(&mut self, code: &str, modifiers: u8) -> bool {
        if self.g_pending || self.d_pending {
            return false;
        }
        if modifiers & !starcore::crossterm::event::KeyModifiers::SHIFT.bits() != 0
            || self.layout.focus() != ModuleId::Preview
            || self.overlays.is_open()
            || self.places.is_some()
            || self.video_words().is_none()
        {
            return false;
        }
        let code = code.strip_prefix("char:").unwrap_or(code);
        if self.extension_key(code) {
            return true;
        }
        match code {
            "p" | "P" | " " | "space" => self.video_action(panels::Word::VideoPlay(true)),
            "a" | "A" if self.graphical.as_ref().unwrap().video_player => {
                self.open_video_picker(true)
            }
            "s" | "S" if self.graphical.as_ref().unwrap().video_player => {
                self.open_video_picker(false)
            }
            "a" | "A" if !self.graphical.as_ref().unwrap().video_player => {
                self.video_action(panels::Word::VideoMute(0))
            }
            "o" | "O" if self.graphical.as_ref().unwrap().original_media => self.cycle_video_mode(),
            "m" | "M" => self.video_action(panels::Word::VideoMute(0)),
            "+" | "=" => self.video_action(panels::Word::VideoVolumeUp),
            "-" => self.video_action(panels::Word::VideoVolumeDown),
            "f" | "F" if self.graphical.as_ref().unwrap().video_player => self
                .toggle_video_fullscreen(
                    code == "f"
                        && modifiers & starcore::crossterm::event::KeyModifiers::SHIFT.bits() == 0,
                ),
            "f" | "F" if !self.graphical.as_ref().unwrap().video_player => {
                self.video_action(panels::Word::VideoExpand(false))
            }
            "e" | "E" => self.video_action(panels::Word::VideoExpand(false)),
            "escape" if self.graphical.as_ref().unwrap().video_fullscreen.is_some() => {
                self.exit_video_fullscreen()
            }
            "q" | "Q" if self.graphical.as_ref().unwrap().video_fullscreen.is_some() => {
                self.stop_video()
            }
            "escape" if self.graphical.as_ref().unwrap().video_expanded.is_some() => {
                self.video_action(panels::Word::VideoExpand(true))
            }
            "left" | "right" => {
                let duration = match self.view.preview.as_deref() {
                    Some(Preview::Video { poster, .. }) => poster.duration,
                    _ => 0.0,
                };
                if let Some(v) = self.graphical.as_mut().unwrap().video.as_mut() {
                    v.restart(
                        (v.position + if code == "left" { -5.0 } else { 5.0 })
                            .clamp(0.0, duration.max(0.0)),
                    );
                }
            }
            _ => return false,
        }
        true
    }
    pub(super) fn extension_media_actions(
        &mut self,
        actions: &[crate::fold::preview::extensions::Action],
    ) {
        use starfold_preview_protocol::MediaAction as A;
        if self.video_words().is_none() {
            return;
        }
        for scoped in actions {
            let action = &scoped.action;
            match action {
                A::PlayPause => self.video_action(panels::Word::VideoPlay(true)),
                A::VolumeUp => self.video_action(panels::Word::VideoVolumeUp),
                A::VolumeDown => self.video_action(panels::Word::VideoVolumeDown),
                A::Mute => self.video_action(panels::Word::VideoMute(0)),
                A::Expand => self.video_action(panels::Word::VideoExpand(false)),
                A::WindowFullscreen => {
                    if self.graphical.as_ref().unwrap().video_player {
                        self.toggle_video_fullscreen(false);
                    } else {
                        self.video_action(panels::Word::VideoExpand(false));
                    }
                }
                A::Fullscreen => {
                    if self.graphical.as_ref().unwrap().video_player {
                        self.toggle_video_fullscreen(true);
                    } else {
                        self.video_action(panels::Word::VideoExpand(false));
                    }
                }
                A::AudioTracks => {
                    if self.graphical.as_ref().unwrap().video_player {
                        self.open_video_picker(true);
                    } else {
                        self.video_action(panels::Word::VideoMute(0));
                    }
                }
                A::Subtitles => {
                    if self.graphical.as_ref().unwrap().video_player {
                        self.open_video_picker(false);
                    }
                }
                A::StreamMode => self.cycle_video_mode(),
                A::ExitFullscreen => self.exit_video_fullscreen(),
                A::Stop => self.stop_video(),
                A::SeekForward | A::SeekBackward => {
                    let duration = match self.view.preview.as_deref() {
                        Some(Preview::Video { poster, .. }) => poster.duration,
                        _ => 0.0,
                    };
                    if let Some(video) = self.graphical.as_mut().unwrap().video.as_mut() {
                        video.restart(
                            (video.position
                                + if *action == A::SeekBackward {
                                    -5.0
                                } else {
                                    5.0
                                })
                            .clamp(0.0, duration),
                        );
                    }
                }
            }
        }
        self.repaint = true;
    }
    fn video_transport_action(&mut self, action: &str, value: Option<f32>) {
        match action {
            "fullscreen" => self.toggle_video_fullscreen(true),
            "audio_tracks" => self.open_video_picker(true),
            "subtitle_tracks" => self.open_video_picker(false),
            "picker_close" => {
                let state = self.graphical.as_mut().unwrap();
                state.video_picker = None;
                state.video_subtitle_input = None;
            }
            action if action.starts_with("track:") => {
                if let Ok(index) = action[6..].parse::<usize>() {
                    self.choose_video_track(index);
                }
            }
            "play" => {
                let video = self.graphical.as_ref().unwrap().video.as_ref();
                if video.is_none_or(|v| v.paused || v.finished) {
                    self.video_action(panels::Word::VideoPlay(true));
                }
            }
            "pause" => {
                if self
                    .graphical
                    .as_ref()
                    .unwrap()
                    .video
                    .as_ref()
                    .is_some_and(|v| !v.paused && !v.finished)
                {
                    self.video_action(panels::Word::VideoPlay(false));
                }
            }
            "stop" => self.stop_video(),
            "previous" | "next" => {
                let duration = match self.view.preview.as_deref() {
                    Some(Preview::Video { poster, .. }) => poster.duration,
                    _ => 0.0,
                };
                if let Some(video) = self.graphical.as_mut().unwrap().video.as_mut() {
                    video.restart(
                        (video.position + if action == "previous" { -5.0 } else { 5.0 })
                            .clamp(0.0, duration.max(0.0)),
                    );
                }
            }
            "volume" => {
                if let Some(value) = value.filter(|v| v.is_finite()) {
                    if let Some(video) = self.graphical.as_mut().unwrap().video.as_mut() {
                        video.set_control(
                            video.paused,
                            (value.clamp(0.0, 1.0) * 100.0).round() as u8,
                        );
                    }
                }
            }
            _ => return,
        }
        self.repaint = true;
    }
    fn cancel_video_scrub(&mut self) {
        let state = self.graphical.as_mut().unwrap();
        if let Some(scrub) = state.video_scrub.take() {
            if let Some(video) = state.video.as_mut() {
                video.set_control(scrub.paused, video.volume);
            }
            state.pointer_capture = None;
            self.repaint = true;
        }
    }
    fn video_pointer(&mut self, action: &str, button: u8, x: u16, y: u16) -> bool {
        if self.layout.outline && self.graphical.as_ref().is_some_and(|s| s.video.is_some())
            && self.layout.last.as_ref().is_some_and(|r| !r.studio
                && r.rect_of(ModuleId::Preview).contains((x,y).into()))
            && matches!(action, "move" | "down" | "drag")
        {
            self.reveal_video_controls();
        }
        if self.video_picker_pointer(action, button, x, y) {
            return true;
        }
        if button != 0 || self.overlays.is_open() || self.video_words().is_none() {
            return false;
        }
        let duration = match self.view.preview.as_deref() {
            Some(Preview::Video { poster, .. }) => poster.duration,
            _ => 0.0,
        };
        let state = self.graphical.as_mut().unwrap();
        if matches!(action, "drag" | "up") {
            let Some(scrub) = state.video_scrub.as_mut() else {
                return false;
            };
            scrub.position = f64::from(
                x.clamp(scrub.track.x, scrub.track.right().saturating_sub(1)) - scrub.track.x,
            ) / f64::from(scrub.track.width.max(1))
                * duration;
            if action == "up" {
                let scrub = state.video_scrub.take().unwrap();
                if let Some(video) = state.video.as_mut() {
                    video.restart(scrub.position);
                    video.set_control(scrub.paused, video.volume);
                }
                state.pointer_capture = None;
            }
            self.repaint = true;
            return true;
        }
        if action != "down" {
            return false;
        }
        let state = self.graphical.as_ref().unwrap();
        if let (Some(rect), Some(request), Some(controls)) = (
            state.video_control_rect,
            state.video_control_request.as_ref(),
            state.video_controls.as_ref(),
        ) {
            if rect.contains((x, y).into()) {
                let px = (u32::from(x - rect.x) * 2 + 1) * u32::from(request.width)
                    / (u32::from(rect.width) * 2);
                let py = (u32::from(y - rect.y) * 2 + 1) * u32::from(request.height)
                    / (u32::from(rect.height) * 2);
                controls.pointer(request.clone(), px as u16, py as u16);
                self.layout.focus_set(ModuleId::Preview);
                return true;
            }
        }
        let Some(track) = self.graphical.as_ref().unwrap().video_timeline else {
            return false;
        };
        if !track.contains((x, y).into()) {
            return false;
        }
        self.layout.focus_set(ModuleId::Preview);
        let duration = match self.view.preview.as_deref() {
            Some(Preview::Video { poster, .. }) => poster.duration,
            _ => 0.0,
        };
        let state = self.graphical.as_mut().unwrap();
        if let Some(video) = state.video.as_mut() {
            state.video_scrub = Some(VideoScrub {
                track,
                position: f64::from(x - track.x) / f64::from(track.width.max(1)) * duration,
                paused: video.paused,
            });
            video.set_control(true, video.volume);
            self.repaint = true;
        }
        true
    }

    fn reveal_video_controls(&mut self) {
        let state = self.graphical.as_mut().unwrap();
        state.video_overlay_at = Some(Instant::now());
        if !state.video_overlay_visible {
            state.video_overlay_visible = true;
            self.repaint = true;
        }
    }
    fn launch_movie(&mut self, path: String) {
        if !self.graphical.as_ref().unwrap().video_player {
            self.note = Some((
                "Update the graphical client for movie playback".into(),
                NoteLevel::Warning,
                Instant::now(),
            ));
            return;
        }
        let path = if let Some(rest) = path.strip_prefix("~/") {
            self.view.home.join(rest)
        } else {
            PathBuf::from(path)
        };
        let path = if path.is_absolute() {
            path
        } else {
            std::env::current_dir()
                .unwrap_or_else(|_| self.view.home.clone())
                .join(path)
        };
        let Some(parent) = path.parent() else { return };
        self.core.send(Command::ClearFilter);
        self.core.send(Command::SetHidden(true));
        self.core.send(Command::Push(parent.into()));
        let state = self.graphical.as_mut().unwrap();
        state.direct_play = Some(path);
        state.direct_fullscreen = true;
        self.repaint = true;
    }
    fn toggle_video_fullscreen(&mut self, desktop: bool) {
        if self.graphical.as_ref().unwrap().video.is_none() {
            self.video_action(panels::Word::VideoPlay(true));
        }
        let state = self.graphical.as_mut().unwrap();
        if state.video_fullscreen == Some(desktop) {
            self.exit_video_fullscreen();
            return;
        }
        if !state.video_player {
            return;
        }
        state.video_fullscreen = Some(desktop);
        state
            .effects
            .push(ServerMessage::Fullscreen { enabled: desktop });
        self.layout.focus_set(ModuleId::Preview);
        self.reveal_video_controls();
        self.repaint = true;
    }
    fn exit_video_fullscreen(&mut self) {
        let state = self.graphical.as_mut().unwrap();
        if state.video_fullscreen.take().is_some() {
            state
                .effects
                .push(ServerMessage::Fullscreen { enabled: false });
        }
        state.video_picker = None;
        state.video_picker_rect = None;
        state.video_subtitle_input = None;
        self.repaint = true;
    }
    fn fullscreen_video_scene(&mut self, viewport: Viewport) -> Scene {
        let area = Rect::new(0, 0, viewport.columns, viewport.rows);
        let mut scene = Scene::from_buffer(&Buffer::empty(area), viewport, 0);
        scene.spans.clear();
        scene.background = "#000000".into();
        scene.accent = hex(self.theme.accent);
        scene.border = hex(self.theme.border);
        let state = self.graphical.as_mut().unwrap();
        if let Some(video) = &mut state.video {
            video.set_bounds(viewport.width, viewport.height);
            scene.components.push(Component::Image {
                rect: area.into(),
                id: format!("video-{}-{}", video.session, video.generation),
                png: None,
                scale: Default::default(),
                zoom: 100,
            });
        }
        if let Some(regions) = self.layout.last.clone() {
            self.video_scene(&mut scene, &regions);
        }
        self.video_picker_scene(&mut scene);
        let state = self.graphical.as_ref().unwrap();
        scene.interaction = state
            .video
            .as_ref()
            .map_or(0, |v| v.generation)
            .wrapping_add(if state.video_picker.is_some() {
                1 << 32
            } else {
                0
            });
        scene
    }
    fn video_choices(&self, audio: bool) -> Vec<(String, starcore::media::tracks::Selection)> {
        use starcore::media::tracks::Selection;
        let mut entries = vec![
            (
                if audio {
                    "Automatic"
                } else {
                    "Forced tracks automatically"
                }
                .into(),
                Selection::Auto,
            ),
            ("Off".into(), Selection::Off),
        ];
        if let Some(video) = self.graphical.as_ref().unwrap().video.as_ref() {
            let tracks = if audio {
                &video.tracks.audio
            } else {
                &video.tracks.subtitles
            };
            entries.extend(
                tracks
                    .iter()
                    .map(|track| (track.label.clone(), track.selection.clone())),
            );
        }
        if !audio {
            entries.push(("Load subtitle file…".into(), Selection::Off));
        }
        entries
    }
    fn open_video_picker(&mut self, audio: bool) {
        if self.graphical.as_ref().unwrap().video.is_none() {
            self.video_action(panels::Word::VideoPlay(true));
        }
        let entries = self.video_choices(audio);
        let state = self.graphical.as_mut().unwrap();
        let selection = state.video.as_ref().map(|v| {
            if audio {
                &v.options.audio
            } else {
                &v.options.subtitle
            }
        });
        state.video_picker_index = selection
            .and_then(|selection| entries.iter().position(|(_, s)| s == selection))
            .unwrap_or(0);
        state.video_picker = Some(audio);
        state.video_subtitle_input = None;
        self.reveal_video_controls();
        self.repaint = true;
    }
    fn choose_video_track(&mut self, index: usize) {
        let Some(audio) = self.graphical.as_ref().unwrap().video_picker else {
            return;
        };
        let entries = self.video_choices(audio);
        if !audio
            && index > 1
            && self
                .graphical
                .as_ref()
                .unwrap()
                .video
                .as_ref()
                .is_some_and(|v| v.original)
        {
            self.note = Some((
                "Subtitles currently require Preview mode; press O to change mode".into(),
                NoteLevel::Warning,
                Instant::now(),
            ));
            self.repaint = true;
            return;
        }
        if !audio && index + 1 == entries.len() {
            self.graphical.as_mut().unwrap().video_subtitle_input = Some(String::new());
            self.repaint = true;
            return;
        }
        let Some((_, selection)) = entries.get(index) else {
            return;
        };
        if !audio
            && self
                .graphical
                .as_ref()
                .unwrap()
                .video
                .as_ref()
                .is_some_and(|v| v.original)
            && !matches!(
                selection,
                starcore::media::tracks::Selection::Off | starcore::media::tracks::Selection::Auto
            )
        {
            self.note = Some((
                "Subtitles currently require Preview mode; press O to change mode".into(),
                NoteLevel::Warning,
                Instant::now(),
            ));
            self.repaint = true;
            return;
        }
        if let Some(video) = self.graphical.as_mut().unwrap().video.as_mut() {
            if let Err(error) = video.select(audio, selection.clone()) {
                video.warning = Some(error.to_string());
            }
        }
        let state = self.graphical.as_mut().unwrap();
        state.video_picker = None;
        state.video_picker_rect = None;
        self.repaint = true;
    }
    fn video_picker_key(&mut self, code: &str, modifiers: u8) -> bool {
        if self.graphical.as_ref().unwrap().video_picker.is_none() {
            return false;
        }
        let code = code.strip_prefix("char:").unwrap_or(code);
        if self
            .graphical
            .as_ref()
            .unwrap()
            .video_subtitle_input
            .is_some()
        {
            match code {
                "escape" => self.graphical.as_mut().unwrap().video_subtitle_input = None,
                "backspace" => {
                    self.graphical
                        .as_mut()
                        .unwrap()
                        .video_subtitle_input
                        .as_mut()
                        .unwrap()
                        .pop();
                }
                "enter" => {
                    let text = self
                        .graphical
                        .as_mut()
                        .unwrap()
                        .video_subtitle_input
                        .take()
                        .unwrap();
                    let path = if let Some(rest) = text.strip_prefix("~/") {
                        self.view.home.join(rest)
                    } else {
                        PathBuf::from(text)
                    };
                    if let Some(video) = self.graphical.as_mut().unwrap().video.as_mut() {
                        if let Err(error) = video.load_subtitle(path) {
                            video.warning = Some(error.to_string());
                        }
                    }
                    self.graphical.as_mut().unwrap().video_picker = None;
                }
                value
                    if modifiers & !starcore::crossterm::event::KeyModifiers::SHIFT.bits() == 0
                        && value.chars().count() == 1 =>
                {
                    let input = self
                        .graphical
                        .as_mut()
                        .unwrap()
                        .video_subtitle_input
                        .as_mut()
                        .unwrap();
                    if input.len() < 4096 {
                        input.push_str(value);
                    }
                }
                _ => {}
            }
        } else {
            let len = self
                .video_choices(self.graphical.as_ref().unwrap().video_picker.unwrap())
                .len();
            let index = self.graphical.as_ref().unwrap().video_picker_index;
            match code {
                "escape" => {
                    self.graphical.as_mut().unwrap().video_picker = None;
                }
                "down" | "j" => {
                    self.graphical.as_mut().unwrap().video_picker_index =
                        (index + 1).min(len.saturating_sub(1))
                }
                "up" | "k" => {
                    self.graphical.as_mut().unwrap().video_picker_index = index.saturating_sub(1)
                }
                "enter" | "space" | " " => self.choose_video_track(index),
                _ => {}
            }
        }
        self.repaint = true;
        true
    }
    fn video_picker_pointer(&mut self, action: &str, button: u8, x: u16, y: u16) -> bool {
        let state = self.graphical.as_ref().unwrap();
        if state.video_picker.is_none() {
            return false;
        }
        if action == "down" && button == 0 {
            if let (Some(rect), Some(request), Some(controls)) = (
                state.video_picker_rect,
                state.video_picker_request.as_ref(),
                state.video_picker_controls.as_ref(),
            ) {
                if rect.contains(starcore::ratatui::layout::Position::new(x, y)) {
                    let cw = request.width / rect.width.max(1);
                    let ch = request.height / rect.height.max(1);
                    controls.pointer(
                        request.clone(),
                        (x - rect.x) * cw + cw / 2,
                        (y - rect.y) * ch + ch / 2,
                    );
                }
            }
        }
        true
    }
    fn video_picker_scene(&mut self, scene: &mut Scene) {
        let Some(audio) = self.graphical.as_ref().unwrap().video_picker else {
            return;
        };
        let entries = self
            .video_choices(audio)
            .into_iter()
            .map(|(label, _)| label)
            .collect::<Vec<_>>();
        let cw = (scene.viewport.width / u32::from(scene.viewport.columns)).max(1) as u16;
        let ch = (scene.viewport.height / u32::from(scene.viewport.rows)).max(1) as u16;
        let font = (ch * 84 / 100).max(10);
        let width = scene.viewport.columns.saturating_sub(4).clamp(1, 80);
        let desired = ((entries.len() + 1) as u16).saturating_mul(font + 12) / ch + 2;
        let height = desired.min(scene.viewport.rows.saturating_sub(2)).max(1);
        let rect = Rect::new(
            (scene.viewport.columns - width) / 2,
            (scene.viewport.rows - height) / 2,
            width,
            height,
        );
        let state = self.graphical.as_mut().unwrap();
        let title = if let Some(input) = &state.video_subtitle_input {
            format!("Subtitle path: {input} · Enter to load")
        } else if audio {
            "Audio tracks".into()
        } else {
            "Subtitles".into()
        };
        let request = crate::video_transport::Request {
            cells: state.cell_mode.then_some([width, height]),
            width: width.saturating_mul(cw),
            height: height.saturating_mul(ch),
            theme: crate::audio_embed::Palette {
                inset_bg: None,
                bg: [
                    self.theme.panel_bg.r,
                    self.theme.panel_bg.g,
                    self.theme.panel_bg.b,
                ],
                fg: [self.theme.fg.r, self.theme.fg.g, self.theme.fg.b],
                muted: [self.theme.dim.r, self.theme.dim.g, self.theme.dim.b],
                accent: [
                    self.theme.accent.r,
                    self.theme.accent.g,
                    self.theme.accent.b,
                ],
                selected: {
                    // The chosen row's label is drawn in `fg`; a desktop's
                    // dark selection is lightened until that reads.
                    let c = self.theme.rack.desk().map_or(self.theme.row_selected_bg, |d| {
                        d.field.mix(d.title, 0.2)
                    });
                    [c.r, c.g, c.b]
                },
                border: [
                    self.theme.border.r,
                    self.theme.border.g,
                    self.theme.border.b,
                ],
                error: [self.theme.error.r, self.theme.error.g, self.theme.error.b],
            },
            playing: false,
            paused: false,
            volume: 0.0,
            pointer: None,
            movie: true,
            picker: true,
            entries: if state.video_subtitle_input.is_some() {
                vec!["Type a path on the movie’s host; Enter loads it; Esc returns".into()]
            } else {
                entries
            },
            selected: state.video_picker_index,
            title,
            font,
        };
        let helper = state
            .video_picker_controls
            .get_or_insert_with(crate::video_transport::Client::new);
        if let Some(surface) = helper.render(request.clone()) {
            if state.cell_mode {
                if let Some(cells) = helper.cells(&request) {
                    transport_cell_spans(scene, rect, &cells);
                }
            }
            // Menu marker creates a dedicated overlay placement in ordinary Preview.
            if state.video_fullscreen.is_none() {
                scene.components.push(Component::Menu { rect: rect.into() });
            }
            scene.components.push(Component::Surface {
                rect: rect.into(),
                surface,
            });
        }
        state.video_picker_request = Some(request);
        state.video_picker_rect = Some(rect);
        scene.pointer_regions.push(rect.into());
    }

    fn video_scene(&mut self, scene: &mut Scene, regions: &Regions) {
        if self.movie_details_preview().is_some() {
            return;
        }
        if self.video_words().is_none() {
            return;
        }
        let Some(Preview::Video { poster, .. }) = self.view.preview.as_deref() else {
            return;
        };
        let full = self.graphical.as_ref().unwrap().video_fullscreen.is_some();
        if (full || (self.layout.outline && !regions.studio))
            && !self.graphical.as_ref().unwrap().video_overlay_visible
        {
            let state = self.graphical.as_mut().unwrap();
            state.video_control_rect = None;
            state.video_timeline = None;
            return;
        }
        let mut rect = if full {
            Rect::new(
                1,
                0,
                scene.viewport.columns.saturating_sub(2),
                scene.viewport.rows,
            )
        } else {
            video_body(
                regions.rect_of(ModuleId::Preview),
                self.graphical.as_ref().unwrap().uses_pixel_layout(),
            )
        };
        if rect.height < 3 {
            return;
        }
        let controls_rect = (rect.height >= 6)
            .then(|| Rect::new(rect.x, rect.bottom() - 2, rect.width.min(256), 2));
        rect.y += rect.height - if controls_rect.is_some() { 3 } else { 1 };
        rect.height = 1;
        if !full && self.layout.outline && !regions.studio {
            let state = self.graphical.as_ref().unwrap();
            if state.uses_pixel_layout() && state.video.is_some() {
                // CORE projects components after a Menu marker into overlays.
                let top = rect.y.saturating_sub(1);
                let bottom = controls_rect.unwrap_or(rect).bottom();
                let strip = Rect::new(rect.x, top, rect.width, bottom - top);
                let area = regions.rect_of(ModuleId::Preview);
                if let Some(mut pane) = scene.placements.iter()
                    .find(|p| p.source == area.into()).cloned()
                {
                    balance_video_padding(&mut pane);
                    let target = rack_scene::pixel_bounds(strip, (1, 1), &[pane]);
                    let mut overlay = starcore::terminal_graphics::placement::Placement::new(
                        strip.into(), target,
                    );
                    overlay.overlay = Some(vec![]);
                    scene.placements.push(overlay);
                    scene.components.push(Component::Menu { rect: strip.into() });
                }
            }
        }
        let spinner = self.reading_spinner();
        let desk = self.theme.rack.desk();
        let state = self.graphical.as_mut().unwrap();
        state.video_timeline = Some(rect);
        let position = state.video_scrub.as_ref().map_or_else(
            || state.video.as_ref().map_or(0.0, |v| v.position),
            |scrub| scrub.position,
        );
        let cw = (scene.viewport.width / u32::from(scene.viewport.columns.max(1))) as u16;
        let ch = (scene.viewport.height / u32::from(scene.viewport.rows.max(1))) as u16;
        let surface = starcore::media::timeline(
            rect.width.saturating_mul(cw).max(1),
            ch.max(1),
            position,
            poster.duration,
            hex(self.theme.panel_bg),
            if self.theme.variant == starcore::theme::Variant::Dark {
                let bg = self.theme.panel_bg;
                hex(starcore::theme::color::Rgb::new(
                    bg.r.saturating_add(16),
                    bg.g.saturating_add(16),
                    bg.b.saturating_add(16),
                ))
            } else {
                hex(self.theme.dim)
            },
            hex(self.theme.accent),
        );
        if state.cell_mode {
            scene.components.push(Component::Meter {
                rect: rect.into(),
                value: if poster.duration > 0. {
                    (position / poster.duration * 1000.).clamp(0., 1000.) as u16
                } else {
                    0
                },
                foreground: hex(self.theme.accent),
                background: hex(self.theme.border),
            });
            scene
                .spans
                .retain(|s| s.y != rect.y || s.x < rect.x || s.x >= rect.right());
        }
        scene.components.push(Component::Surface {
            rect: rect.into(),
            surface,
        });
        if let Some(video) = state.video.as_ref() {
            let mut text = format!(
                "{:02}:{:02} / {:02}:{:02} · {}% volume · {} · source {}×{}",
                position as u64 / 60,
                position as u64 % 60,
                poster.duration as u64 / 60,
                poster.duration as u64 % 60,
                video.volume,
                Self::video_stream_label(video),
                poster.width,
                poster.height,
            );
            if video.buffering && !video.finished {
                text = format!(
                    "{spinner} {} · {text}",
                    if video.position > 0. {
                        "Buffering movie…"
                    } else {
                        "Starting playback…"
                    }
                );
            }
            if let Some(warning) = &video.warning {
                text.push_str(&format!(" · {warning}"));
            }
            let info = Rect::new(rect.x, rect.y.saturating_sub(1), rect.width, 1);
            if state.cell_mode {
                scene
                    .spans
                    .retain(|s| s.y != info.y || s.x < info.x || s.x >= info.right());
                scene.spans.push(Span {
                    x: info.x,
                    y: info.y,
                    text: starcore::text::truncate(&text, usize::from(info.width)),
                    foreground: hex(self.theme.dim),
                    background: hex(self.theme.panel_bg),
                    bold: false,
                    modifiers: 0,
                });
            }
            let mut surface = starcore::native_surface::Surface::new(
                info.width.saturating_mul(cw).max(1),
                ch.max(1),
                hex(self.theme.panel_bg),
            );
            if let Some(d) = desk {
                // The desktop's own face and size, in from the well's edge
                // as far as the transport's first button.
                surface = surface.with_bundled_ui_text();
                let (width, height) = (surface.width, surface.height);
                crate::ui::desk::label(
                    &mut surface,
                    starcore::native_surface::PixelRect::new(
                        4,
                        0,
                        width.saturating_sub(8),
                        height,
                    ),
                    text.as_str(),
                    d.dim,
                    crate::ui::desk::FONT,
                    false,
                );
            } else {
                surface.text(
                    starcore::native_surface::PixelRect::new(0, 0, surface.width, surface.height),
                    starcore::text::truncate(&text, usize::from(info.width)),
                    &hex(self.theme.dim),
                    starcore::native_surface::Metrics::from_cell(cw, ch).font,
                    false,
                );
            }
            scene.components.push(Component::Surface {
                rect: info.into(),
                surface,
            });
        }
        if let Some(controls_rect) = controls_rect {
            let rgb = |c: starcore::theme::color::Rgb| [c.r, c.g, c.b];
            let request = crate::video_transport::Request {
                cells: state
                    .cell_mode
                    .then_some([controls_rect.width, controls_rect.height]),
                width: controls_rect.width.saturating_mul(cw).clamp(1, 8192),
                height: controls_rect.height.saturating_mul(ch).clamp(1, 128),
                theme: crate::audio_embed::Palette {
                    inset_bg: None,
                    bg: rgb(self.theme.panel_bg),
                    fg: rgb(self.theme.panel_fg),
                    muted: rgb(self.theme.dim),
                    accent: rgb(desk.map_or(self.theme.accent, |d| d.title)),
                    // CORE draws its labels in `fg` on `selected`: a desktop's
                    // dark selection would swallow them, so its buttons take
                    // the window face instead.
                    selected: rgb(desk.map_or(self.theme.row_selected_bg, |d| d.face)),
                    border: rgb(desk.map_or(self.theme.border, |d| d.shadow)),
                    error: rgb(self.theme.error),
                },
                playing: state
                    .video
                    .as_ref()
                    .is_some_and(|v| !v.paused && !v.finished),
                paused: state
                    .video
                    .as_ref()
                    .is_some_and(|v| v.paused && !v.finished),
                volume: f32::from(state.video.as_ref().map_or(80, |v| v.volume)) / 100.0,
                pointer: None,
                movie: state.video_player,
                picker: false,
                entries: vec![],
                selected: 0,
                title: String::new(),
                font: desk.map_or((ch * 84 / 100).max(10), |_| crate::ui::desk::FONT),
            };
            let controls = state
                .video_controls
                .get_or_insert_with(crate::video_transport::Client::new);
            if let Some(mut surface) = controls.render(request.clone()) {
                if state.cell_mode {
                    if let Some(cells) = controls.cells(&request) {
                        transport_cell_spans(scene, controls_rect, &cells);
                    }
                }
                if let Some(d) = desk {
                    surface = surface.with_bundled_ui_text();
                    d.dress_transport(&mut surface);
                }
                scene.components.push(Component::Surface {
                    rect: controls_rect.into(),
                    surface,
                });
                scene.pointer_regions.push(controls_rect.into());
                state.video_control_rect = Some(controls_rect);
                state.video_control_request = Some(request);
            } else {
                state.video_control_rect = None;
                state.video_control_request = None;
            }
        } else {
            state.video_controls = None;
            state.video_control_rect = None;
            state.video_control_request = None;
        }
        scene.pointer_regions.push(rect.into());
    }
}

fn transport_cell_spans(
    scene: &mut Scene,
    rect: Rect,
    grid: &crate::video_transport::CellTransport,
) {
    for y in 0..grid.rows.min(rect.height) {
        let mut covered_until = 0;
        for x in 0..grid.columns.min(rect.width) {
            let cell = &grid.cells[usize::from(y) * usize::from(grid.columns) + usize::from(x)];
            if x < covered_until {
                continue;
            }
            covered_until = x.saturating_add(starcore::wrap::width_of(&cell.symbol));
            let hex = |[r, g, b]: [u8; 3]| format!("#{r:02x}{g:02x}{b:02x}");
            scene.spans.push(Span {
                x: rect.x + x,
                y: rect.y + y,
                text: cell.symbol.clone(),
                foreground: hex(cell.fg),
                background: hex(cell.bg),
                bold: false,
                modifiers: cell.modifiers,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_disposable_session_ends_once_its_window_stays_away() {
        let cfg = Config::default();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let mut app = App::new(
            core,
            cfg,
            fake.home().join("config.toml"),
            None,
            Graphics::disabled(),
        );
        app.enable_graphical();
        assert!(!Controller::closed(&app), "an ordinary session persists");
        app.end_when_unattached(Duration::from_millis(30));
        std::thread::sleep(Duration::from_millis(40));
        assert!(Controller::closed(&app), "a window that never came");
        Controller::attached(&mut app);
        std::thread::sleep(Duration::from_millis(40));
        assert!(!Controller::closed(&app), "an attached window keeps it");
        Controller::detached(&mut app);
        assert!(!Controller::closed(&app), "a reconnect has time to return");
        std::thread::sleep(Duration::from_millis(40));
        assert!(Controller::closed(&app));
    }
    #[test]
    fn desktop_theme_shortcuts_preserve_controller_state() {
        let cfg = Config::default();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let mut app = App::new(
            core,
            cfg,
            fake.home().join("config.toml"),
            None,
            Graphics::disabled(),
        );
        fake.pump();
        app.refresh();
        app.enable_graphical();
        app.graphical.as_mut().unwrap().video_capable = true;
        let viewport = Viewport::default();
        Controller::scene(&mut app, viewport);
        let cursor = app.view.cursor_path.clone();
        let theme = app.theme_name.clone();
        Controller::input(
            &mut app,
            Input::Key {
                code: "f:8".into(),
                modifiers: 0,
            },
        );
        assert_ne!(app.theme_name, theme);
        Controller::input(
            &mut app,
            Input::Key {
                code: "f:9".into(),
                modifiers: 0,
            },
        );
        assert!(!app.supports_presentation_switch());
        assert!(!app.graphical.as_ref().unwrap().cell_mode);
        assert_eq!(app.view.cursor_path, cursor);
    }

    #[test]
    fn missing_saved_video_is_reported_and_does_not_retry_forever() {
        let cfg = Config::default();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let mut app = App::new(
            core,
            cfg,
            fake.home().join("config.toml"),
            None,
            Graphics::disabled(),
        );
        fake.pump();
        app.refresh();
        app.enable_graphical();
        app.graphical.as_mut().unwrap().video_capable = true;
        app.layout.preview_open = true;
        app.resume_video = Some(session::VideoSession {
            path: fake.home().join("missing-movie.mkv"),
            position: 37.,
            ..Default::default()
        });
        app.tick_video();
        assert!(app.resume_video.is_none());
        assert!(app.graphical.as_ref().unwrap().direct_play.is_none());
        assert!(app.note.as_ref().unwrap().0.contains("Movie not found"));
    }

    #[test]
    fn archive_video_pending_tracks_member_identity() {
        let cfg = Config::default();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let dir = tempfile::tempdir().unwrap();
        let mut app = App::new(
            core,
            cfg,
            dir.path().join("config.toml"),
            None,
            Graphics::disabled(),
        );
        app.enable_graphical();
        app.layout.preview_open = true;
        let local = dir.path().join("movie.mkv");
        let key = crate::fold::location::Location::Archive {
            source: crate::fold::location::ArchiveSource {
                file: dir.path().join("movies.zip"),
                nested: vec![],
            },
            directory: PathBuf::new(),
            member: Some(crate::fold::location::Member {
                index: 0,
                name: "movie.mkv".into(),
            }),
        }
        .key();
        fake.state_mut()
            .archive_materialized
            .insert(key.clone(), local.clone());
        app.view.cursor_path = Some(key);
        app.graphical.as_mut().unwrap().video_pending = Some(local.clone());
        app.tick_video();
        assert_eq!(
            app.graphical.as_ref().unwrap().video_pending.as_ref(),
            Some(&local)
        );
        app.view.cursor_path = Some(dir.path().join("other.txt"));
        app.tick_video();
        assert!(app.graphical.as_ref().unwrap().video_pending.is_none());
    }

    #[test]
    fn video_resume_survives_detach_and_shutdown_at_saved_position() {
        let cfg = Config::default();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let dir = tempfile::tempdir().unwrap();
        let saved_path = dir.path().join("session.toml");
        let mut app = App::new(
            core,
            cfg,
            dir.path().join("config.toml"),
            None,
            Graphics::disabled(),
        );
        app.session_writer = session::Writer::acquire(saved_path.clone()).unwrap();
        app.enable_graphical();
        let path = fake.home().join("movie.mkv");
        app.view.cursor_path = Some(path.clone());
        app.view.preview = Some(Arc::new(Preview::Video {
            metadata: std::sync::Arc::new(crate::fold::preview::model::Document::new(
                "Movie details",
            )),
            extension: None,
            path: path.clone(),
            poster: starcore::media::Poster {
                pixels: Arc::new(RgbaImage::new(32, 24)),
                duration: 60.,
                width: 32,
                height: 24,
                audio: true,
            },
        }));
        app.layout.preview_open = true;
        app.layout.native_preview_rows = Some(17);
        let state = app.graphical.as_mut().unwrap();
        state.video_capable = true;
        state.video_player = true;
        state.local_media = true;
        app.video_action(panels::Word::VideoPlay(true));
        let options = starcore::media::tracks::PlaybackOptions {
            audio: starcore::media::tracks::Selection::Stream(2),
            subtitle: starcore::media::tracks::Selection::Off,
        };
        app.graphical
            .as_mut()
            .unwrap()
            .video
            .as_mut()
            .unwrap()
            .restore_playback(37.125, options.clone(), true, 65);
        app.tick_video();
        assert!(app.status_view(Instant::now()).progress.is_none());
        app.view.running_bar = Some("Copying files · 50%".into());
        assert_eq!(
            app.status_view(Instant::now()).progress,
            Some("Copying files · 50%")
        );
        app.view.running_bar = None;
        let remembered = app.graphical_video_snapshot().unwrap();
        Controller::detached(&mut app);
        assert_eq!(app.resume_video, Some(remembered.clone()));
        assert_eq!(app.layout.native_preview_rows, Some(17));
        app.tick_video();
        assert!(app.graphical.as_ref().unwrap().video.is_none());
        assert_eq!(app.resume_video, Some(remembered.clone()));
        Controller::attached(&mut app);
        app.graphical.as_mut().unwrap().video_capable = true;
        app.activate_video_entry(path);
        app.tick_video();
        let video = app.graphical.as_ref().unwrap().video.as_ref().unwrap();
        assert_eq!(video.position, 37.125);
        assert!(video.paused);
        assert_eq!(video.volume, 65);
        assert_eq!(video.options, options);
        Controller::shutdown(&mut app);
        let saved = session::load(&saved_path);
        assert_eq!(saved.tabs[saved.active_tab].video, Some(remembered));
        assert_eq!(saved.tabs[saved.active_tab].native_preview_rows, Some(17));
    }

    use super::*;
    #[test]
    fn frontend_update_notice_waits_for_dialog_and_does_not_set_video_warning() {
        let cfg = Config::default();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let mut app = App::new(
            core,
            cfg,
            fake.home().join("config.toml"),
            None,
            Graphics::disabled(),
        );
        app.graphical = Some(State::default());
        app.overlays.open_help();
        Controller::input(&mut app, Input::Notice { message: "STARFOLD_UPDATE\nPresentation machine update\nUpdated to STAR/FOLD 9.0.0\nPlayback improved".into() });
        app.tick();
        assert!(matches!(
            app.overlays.current(),
            Some(super::super::super::overlays::Overlay::Help { .. })
        ));
        assert!(app.note.is_none());
        app.overlays.close();
        app.tick();
        let Some(super::super::super::overlays::Overlay::Update(notice)) = app.overlays.current()
        else {
            panic!("expected update dialog")
        };
        assert!(notice.lines.iter().any(|s| s.contains("9.0.0")));
        assert!(notice.lines.iter().any(|s| s == "Playback improved"));
    }
    #[test]
    fn failed_local_audio_does_not_switch_on_host_output() {
        let cfg = Config::default();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let mut app = App::new(
            core,
            cfg,
            fake.home().join("config.toml"),
            None,
            Graphics::disabled(),
        );
        app.graphical = Some(State {
            audio_local: true,
            audio_epoch: Some(7),
            ..State::default()
        });
        let session = app.audio_activation;
        Controller::media(
            &mut app,
            starcore::terminal_graphics::media::ToHost::AudioError {
                session,
                epoch: 7,
                message: "No local device".into(),
            },
        );
        assert!(app.graphical.as_ref().unwrap().audio_local);
        assert!(app.graphical.as_ref().unwrap().audio_epoch.is_none());
        assert_eq!(app.audio_error.as_deref(), Some("No local device"));
    }
    #[test]
    fn audio_output_toggle_is_only_offered_to_remote_capable_clients() {
        let cfg = Config::default();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let mut app = App::new(
            core,
            cfg,
            fake.home().join("config.toml"),
            None,
            Graphics::disabled(),
        );
        app.graphical = Some(State::default());
        app.audio_path = Some(std::path::PathBuf::from("/music/test.wav"));
        app.audio_tab = Some(app.core.state().tabs.active().id);
        assert!(app.audio_output_word().is_none());
        app.graphical.as_mut().unwrap().audio_relay_capable = true;
        assert_eq!(
            app.audio_output_word(),
            Some(panels::Word::AudioOutput(false))
        );
        app.graphical.as_mut().unwrap().audio_local = true;
        assert_eq!(
            app.audio_output_word(),
            Some(panels::Word::AudioOutput(true))
        );
        app.graphical.as_mut().unwrap().cell_mode = true;
        assert_eq!(
            app.audio_output_word(),
            Some(panels::Word::AudioOutput(true))
        );
    }

    #[test]
    fn fullscreen_track_selection_and_escape_preserve_playback_and_layout() {
        let cfg = Config::default();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let mut app = App::new(
            core,
            cfg,
            fake.home().join("config.toml"),
            None,
            Graphics::disabled(),
        );
        app.enable_graphical();
        let state = app.graphical.as_mut().unwrap();
        state.video_capable = true;
        state.video_player = true;
        state.local_media = true;
        app.view.preview = Some(Arc::new(Preview::Video {
            metadata: std::sync::Arc::new(crate::fold::preview::model::Document::new(
                "Movie details",
            )),
            extension: None,
            path: fake.home().join("movie.mkv"),
            poster: starcore::media::Poster {
                pixels: Arc::new(RgbaImage::new(32, 24)),
                duration: 60.0,
                width: 32,
                height: 24,
                audio: true,
            },
        }));
        app.layout.preview_open = true;
        app.layout.focus_set(ModuleId::Preview);
        let viewport = Viewport::default();
        Controller::scene(&mut app, viewport);
        let rows = app.layout.native_preview_rows;
        assert!(app.video_key("char:f", 0));
        assert_eq!(app.graphical.as_ref().unwrap().video_fullscreen, Some(true));
        let scene = Controller::scene(&mut app, viewport);
        assert!(scene.components.iter().any(|c|matches!(c,Component::Image {rect,..}if rect.width==viewport.columns&&rect.height==viewport.rows)));
        assert!(!scene
            .components
            .iter()
            .any(|c| matches!(c, Component::ListRow { .. } | Component::Tab { .. })));
        assert_eq!(rows, app.layout.native_preview_rows);
        assert!(app.video_key("char:a", 0));
        let generation = app
            .graphical
            .as_ref()
            .unwrap()
            .video
            .as_ref()
            .unwrap()
            .generation;
        assert!(app.video_picker_key("down", 0));
        assert!(app.video_picker_key("enter", 0));
        let video = app.graphical.as_ref().unwrap().video.as_ref().unwrap();
        assert_eq!(video.options.audio, starcore::media::tracks::Selection::Off);
        assert!(video.generation > generation);
        assert!(app.video_key("escape", 0));
        assert!(app.graphical.as_ref().unwrap().video_fullscreen.is_none());
        assert!(app.graphical.as_ref().unwrap().video.is_some());
        assert_eq!(rows, app.layout.native_preview_rows);
        // Legacy terminal input expresses Shift+F as an uppercase character.
        assert!(app.video_key("char:F", 0));
        assert_eq!(
            app.graphical.as_ref().unwrap().video_fullscreen,
            Some(false)
        );
        assert!(app.video_key("escape", 0));
        assert!(app.video_key(
            "char:f",
            starcore::crossterm::event::KeyModifiers::SHIFT.bits()
        ));
        assert_eq!(
            app.graphical.as_ref().unwrap().video_fullscreen,
            Some(false)
        );
    }

    #[test]
    fn original_quality_is_negotiated_and_explicit_preview_remains_available() {
        let cfg = Config::default();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let mut app = App::new(
            core,
            cfg,
            fake.home().join("config.toml"),
            None,
            Graphics::disabled(),
        );
        app.enable_graphical();
        app.graphical.as_mut().unwrap().video_capable = true;
        app.graphical.as_mut().unwrap().original_media = true;
        app.view.preview = Some(Arc::new(Preview::Video {
            metadata: std::sync::Arc::new(crate::fold::preview::model::Document::new(
                "Movie details",
            )),
            extension: None,
            path: fake.home().join("original.mkv"),
            poster: starcore::media::Poster {
                pixels: Arc::new(RgbaImage::new(32, 24)),
                duration: 60.0,
                width: 3840,
                height: 2160,
                audio: true,
            },
        }));
        app.layout.preview_open = true;
        app.video_action(panels::Word::VideoPlay(true));
        assert!(
            app.graphical
                .as_ref()
                .unwrap()
                .video
                .as_ref()
                .unwrap()
                .original
        );
        assert!(app
            .video_words()
            .unwrap()
            .contains(&panels::Word::VideoMode(0)));
        app.word_click(panels::Word::VideoMode(0));
        assert_eq!(app.graphical.as_ref().unwrap().video_mode, 1);
        let generation = app
            .graphical
            .as_ref()
            .unwrap()
            .video
            .as_ref()
            .unwrap()
            .generation;
        app.word_click(panels::Word::VideoMode(1));
        let state = app.graphical.as_ref().unwrap();
        assert_eq!(state.video_mode, 2);
        assert!(!state.video.as_ref().unwrap().original);
        assert!(state.video.as_ref().unwrap().generation > generation);
        app.graphical
            .as_mut()
            .unwrap()
            .video
            .as_mut()
            .unwrap()
            .options
            .subtitle = starcore::media::tracks::Selection::Stream(4);
        app.word_click(panels::Word::VideoMode(2));
        assert_eq!(app.graphical.as_ref().unwrap().video_mode, 2);
        assert!(
            !app.graphical
                .as_ref()
                .unwrap()
                .video
                .as_ref()
                .unwrap()
                .original
        );
        app.graphical
            .as_mut()
            .unwrap()
            .video
            .as_mut()
            .unwrap()
            .options
            .subtitle = starcore::media::tracks::Selection::Off;
        app.word_click(panels::Word::VideoMode(2));
        assert!(
            app.graphical
                .as_ref()
                .unwrap()
                .video
                .as_ref()
                .unwrap()
                .original
        );
        app.stop_video();
        app.graphical.as_mut().unwrap().original_media = false;
        app.video_action(panels::Word::VideoPlay(true));
        assert!(
            !app.graphical
                .as_ref()
                .unwrap()
                .video
                .as_ref()
                .unwrap()
                .original
        );
        assert!(!app
            .video_words()
            .unwrap()
            .iter()
            .any(|w| matches!(w, panels::Word::VideoMode(_))));
    }

    #[test]
    fn video_activation_waits_for_the_selected_poster_without_starting_amp() {
        let cfg = Config::default();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let mut app = App::new(
            core,
            cfg,
            fake.home().join("config.toml"),
            None,
            Graphics::disabled(),
        );
        app.enable_graphical();
        app.graphical.as_mut().unwrap().video_capable = true;
        let path = fake.home().join("movie.mkv");
        app.view.cursor_path = Some(path.clone());
        app.activate_video_entry(path.clone());
        app.tick_video();
        assert!(app.audio_path.is_none());
        assert!(app.graphical.as_ref().unwrap().video.is_none());
        assert_eq!(
            app.graphical.as_ref().unwrap().video_pending.as_ref(),
            Some(&path)
        );
        app.view.preview = Some(Arc::new(Preview::Video {
            metadata: std::sync::Arc::new(crate::fold::preview::model::Document::new(
                "Movie details",
            )),
            extension: None,
            path: path.clone(),
            poster: starcore::media::Poster {
                pixels: Arc::new(RgbaImage::new(32, 24)),
                duration: 60.0,
                width: 32,
                height: 24,
                audio: true,
            },
        }));
        app.tick_video();
        assert!(app.audio_path.is_none());
        let state = app.graphical.as_ref().unwrap();
        assert!(state.video_pending.is_none());
        assert_eq!(state.video_path.as_ref(), Some(&path));
        assert_eq!(state.video.as_ref().unwrap().volume, 80);
        assert!(!state.video.as_ref().unwrap().paused);
        app.stop_video();
        app.activate_video_entry(path);
        app.view.cursor_path = None;
        app.tick_video();
        assert!(app.graphical.as_ref().unwrap().video_pending.is_none());
    }

    #[test]
    fn video_preview_mouse_keys_seek_and_expand_preserve_height() {
        let cfg = Config::default();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let mut app = App::new(
            core,
            cfg,
            fake.home().join("config.toml"),
            None,
            Graphics::disabled(),
        );
        app.enable_graphical();
        let state = app.graphical.as_mut().unwrap();
        state.video_capable = true;
        state.local_media = true;
        state.surface_mode = true;
        state.pixel_layout = true;
        app.layout.preview_open = true;
        app.view.preview = Some(Arc::new(Preview::Video {
            metadata: std::sync::Arc::new(crate::fold::preview::model::Document::new(
                "Movie details",
            )),
            extension: None,
            path: fake.home().join("movie.mp4"),
            poster: starcore::media::Poster {
                pixels: Arc::new(RgbaImage::new(32, 24)),
                duration: 60.0,
                width: 32,
                height: 24,
                audio: true,
            },
        }));
        let viewport = Viewport {
            columns: 100,
            rows: 40,
            width: 1200,
            height: 800,
            ..Viewport::default()
        };
        let first = Controller::scene(&mut app, viewport);
        assert!(
            app.graphical.as_ref().unwrap().video.is_none(),
            "Selecting a video must not start playback"
        );
        let regions = app.layout.last.clone().unwrap();
        let height = regions.rect_of(ModuleId::Preview).height;
        let play = starcore::chrome::header::slots(
            regions.rect_of(ModuleId::Preview),
            &app.panel_words(ModuleId::Preview),
        )
        .into_iter()
        .find(|(w, _)| matches!(w, panels::Word::VideoPlay(true)))
        .unwrap()
        .1;
        app.last_preview_for = Some(fake.home().join("movie.mp4"));
        let placement = first
            .placements
            .iter()
            .find(|p| p.source == regions.rect_of(ModuleId::Preview).into())
            .unwrap();
        let px = u32::from(placement.target.x)
            + u32::from(play.x - placement.source.x + play.width / 2)
                * u32::from(placement.target.width)
                / u32::from(placement.source.width);
        let row = play.y - placement.source.y;
        let py = u32::from(placement.target.y)
            + ((placement.row_edge(row) + placement.row_edge(row + 1)) / 2.0) as u32;
        Controller::input(
            &mut app,
            Input::Pointer {
                action: "down".into(),
                button: 0,
                x: 0,
                y: 0,
                pixel: Some([px, py]),
                modifiers: 0,
            },
        );
        let v = app.graphical.as_ref().unwrap().video.as_ref().unwrap();
        assert_eq!(
            app.last_preview_for,
            Some(fake.home().join("movie.mp4")),
            "Starting video must not invalidate the loaded preview"
        );
        assert_eq!(v.volume, 80);
        assert!(!v.paused);
        assert!(app.video_key("char:p", 0));
        assert!(
            app.graphical
                .as_ref()
                .unwrap()
                .video
                .as_ref()
                .unwrap()
                .paused
        );
        assert!(app.video_key("char:-", 0));
        assert!(app
            .panel_words(ModuleId::Preview)
            .contains(&panels::Word::VideoMute(70)));
        assert!(app.video_key(
            "char:A",
            starcore::crossterm::event::KeyModifiers::SHIFT.bits()
        ));
        assert_eq!(
            app.graphical
                .as_ref()
                .unwrap()
                .video
                .as_ref()
                .unwrap()
                .volume,
            0
        );
        assert!(app.video_key("char:m", 0));
        assert_eq!(
            app.graphical
                .as_ref()
                .unwrap()
                .video
                .as_ref()
                .unwrap()
                .volume,
            70
        );
        assert!(app.video_key("char:a", 0));
        assert_eq!(
            app.graphical
                .as_ref()
                .unwrap()
                .video
                .as_ref()
                .unwrap()
                .volume,
            0
        );
        assert!(app.video_key("char:m", 0));
        assert_eq!(
            app.graphical
                .as_ref()
                .unwrap()
                .video
                .as_ref()
                .unwrap()
                .volume,
            70
        );
        let previous = app
            .graphical
            .as_ref()
            .unwrap()
            .video
            .as_ref()
            .unwrap()
            .generation;
        assert!(app.video_key("right", 0));
        assert_eq!(
            app.graphical
                .as_ref()
                .unwrap()
                .video
                .as_ref()
                .unwrap()
                .position,
            5.0
        );
        assert!(
            app.graphical
                .as_ref()
                .unwrap()
                .video
                .as_ref()
                .unwrap()
                .generation
                > previous
        );
        Controller::scene(&mut app, viewport);
        assert_eq!(
            app.layout
                .last
                .as_ref()
                .unwrap()
                .rect_of(ModuleId::Preview)
                .height,
            height
        );
        assert!(app.video_key("char:e", 0));
        Controller::scene(&mut app, viewport);
        assert!(
            app.layout
                .last
                .as_ref()
                .unwrap()
                .rect_of(ModuleId::Preview)
                .height
                > height
        );
        assert!(app.video_key("escape", 0));
        Controller::scene(&mut app, viewport);
        assert_eq!(
            app.layout
                .last
                .as_ref()
                .unwrap()
                .rect_of(ModuleId::Preview)
                .height,
            height
        );
        assert!(!first.pointer_regions.is_empty());
        let track = app.graphical.as_ref().unwrap().video_timeline.unwrap();
        app.graphical
            .as_mut()
            .unwrap()
            .video
            .as_mut()
            .unwrap()
            .set_control(false, 80);
        let generation = app
            .graphical
            .as_ref()
            .unwrap()
            .video
            .as_ref()
            .unwrap()
            .generation;
        assert!(app.video_pointer("down", 0, track.x, track.y));
        for offset in 1..20 {
            assert!(app.video_pointer("drag", 0, track.x + offset, track.y));
        }
        let video = app.graphical.as_ref().unwrap().video.as_ref().unwrap();
        assert_eq!(
            video.generation, generation,
            "Dragging must not restart the encoder"
        );
        assert!(video.paused);
        assert!(app.video_pointer("up", 0, track.x + track.width / 2, track.y));
        let video = app.graphical.as_ref().unwrap().video.as_ref().unwrap();
        assert_eq!(
            video.generation,
            generation + 1,
            "Release must seek exactly once"
        );
        assert!(!video.paused);
        assert!(video.position > 25.0 && video.position <= 30.0);
        assert!(app.video_pointer("down", 0, track.x, track.y));
        Controller::input(&mut app, Input::CancelPointer);
        let video = app.graphical.as_ref().unwrap().video.as_ref().unwrap();
        assert_eq!(video.generation, generation + 1, "Cancel must not seek");
        assert!(!video.paused);
        app.graphical
            .as_mut()
            .unwrap()
            .video
            .as_mut()
            .unwrap()
            .set_control(true, 80);
        assert!(app.video_pointer("down", 0, track.x, track.y));
        assert!(app.video_pointer("up", 0, track.x + 1, track.y));
        assert!(
            app.graphical
                .as_ref()
                .unwrap()
                .video
                .as_ref()
                .unwrap()
                .paused
        );
        app.graphical.as_mut().unwrap().video_player = true;
        assert!(app.video_key("char:a", 0));
        assert_eq!(app.graphical.as_ref().unwrap().video_picker, Some(true));
        assert!(app.video_picker_key("escape", 0));
        assert!(app.video_key("char:s", 0));
        assert_eq!(app.graphical.as_ref().unwrap().video_picker, Some(false));
        assert!(app.video_picker_key("escape", 0));
        assert!(app.video_key("char:f", 0));
        assert_eq!(app.graphical.as_ref().unwrap().video_fullscreen, Some(true));
        assert!(app.video_key("escape", 0));
        app.layout.preview_open = false;
        app.tick_video();
        assert!(app.graphical.as_ref().unwrap().video.is_none());
    }
    #[test]
    fn native_breadcrumbs_have_spaced_separators_and_real_ancestor_targets() {
        let home = std::path::Path::new("/home/test");
        let slots = breadcrumb_slots(
            Rect::new(3, 5, 80, 1),
            &home.join("Pictures/Pixel Art"),
            home,
        );
        assert_eq!(
            slots
                .iter()
                .map(|(_, name, _)| name.as_str())
                .collect::<Vec<_>>(),
            ["~", "Pictures", "Pixel Art"]
        );
        assert_eq!(slots[0].2, home);
        assert_eq!(slots[1].2, home.join("Pictures"));
        assert_eq!(slots[1].0.x - slots[0].0.right(), 3);
        for width in 1..30 {
            let slots = breadcrumb_slots(
                Rect::new(3, 5, width, 1),
                &home.join("Pictures/Pixel Art"),
                home,
            );
            assert!(slots.iter().all(|(r, _, _)| r.right() <= 3 + width));
            assert_eq!(slots.last().unwrap().2, home.join("Pictures/Pixel Art"));
        }
        let slots = breadcrumb_slots(
            Rect::new(0, 0, 80, 1),
            std::path::Path::new("/run/media"),
            home,
        );
        assert_eq!(slots[0].2, std::path::Path::new("/"));
        assert_eq!(slots[1].0.x, 2, "root slash is not duplicated");
    }

    #[test]
    fn native_breadcrumb_click_navigates_only_its_pane() {
        let cfg = Config::default();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let left = fake.home().join("Pictures/Pixel Art");
        let right = fake.home().join("Documents");
        std::fs::create_dir_all(&left).unwrap();
        std::fs::create_dir_all(&right).unwrap();
        let mut app = App::new(
            core,
            cfg,
            fake.home().join("config.toml"),
            None,
            Graphics::disabled(),
        );
        app.enable_graphical();
        app.graphical.as_mut().unwrap().pixel_layout = true;
        app.core.send(Command::RestoreCommander {
            dirs: [left.clone(), right.clone()],
            active: 1,
            enabled: true,
        });
        fake.pump();
        app.tick();
        Controller::scene(
            &mut app,
            Viewport {
                columns: 160,
                rows: 40,
                ..Viewport::default()
            },
        );
        let parent = fake.home().join("Pictures");
        let target = app
            .graphical
            .as_ref()
            .unwrap()
            .breadcrumb_hits
            .iter()
            .find(|(_, pane, path)| *pane == 0 && *path == parent)
            .unwrap()
            .0;
        app.focus_pane(0);
        let viewport = app.graphical.as_ref().unwrap().viewport.unwrap();
        app.filter = Some(TextInput::single());
        let filtered = Controller::scene(&mut app, viewport);
        assert!(app
            .graphical
            .as_ref()
            .unwrap()
            .breadcrumb_hits
            .iter()
            .all(|(_, pane, _)| *pane != 0));
        assert!(filtered
            .pointer_regions
            .iter()
            .all(|rect| *rect != target.into()));
        app.filter = None;
        app.focus_pane(1);
        Controller::scene(&mut app, viewport);
        app.graphical_pointer("down", 0, target.x, target.y, 0);
        fake.pump();
        app.tick();
        assert_eq!(app.panes[0].dir, fake.home().join("Pictures"));
        assert_eq!(app.panes[1].dir, right);
        assert!(app.graphical.as_ref().unwrap().drag.is_none());
    }

    fn physical_cell(app: &App, x: u16, y: u16) -> (u16, u16) {
        let state = app.graphical.as_ref().unwrap();
        if state.placements.is_empty() {
            return (x, y);
        }
        let v = state.viewport.unwrap();
        let p = state
            .placements
            .iter()
            .rev()
            .find(|p| p.source.contains(x, y))
            .unwrap();
        for cy in 0..v.rows {
            for cx in 0..v.columns {
                if p.pointer(v, cx, cy, false) == Some((x, y)) {
                    return (cx, cy);
                }
            }
        }
        panic!("logical cell {x},{y} is unreachable through cell-pointer input: {p:?}");
    }

    #[test]
    fn scaled_destination_buttons_use_original_mouse_position() {
        for scale in [115u32, 125, 150, 200] {
            for kind in [OpKind::Copy, OpKind::Move] {
                let cfg = Config::default();
                let (core, fake) = crate::ui::fake::handle(cfg.core());
                let source = fake.home().join("source.txt");
                let dest = fake.home().join("dest");
                std::fs::write(&source, b"mouse copy").unwrap();
                std::fs::create_dir(&dest).unwrap();
                let mut app = App::new(
                    core,
                    cfg,
                    fake.home().join("config.toml"),
                    None,
                    Graphics::disabled(),
                );
                app.enable_graphical();
                let state = app.graphical.as_mut().unwrap();
                state.pixel_layout = true;
                state.surface_mode = true;
                let viewport = Viewport {
                    columns: (251 * 100 / scale) as u16,
                    rows: (80 * 100 / scale) as u16,
                    width: 1757,
                    height: 1280,
                    generation: 1,
                };
                app.overlays
                    .open_destination(crate::ui::overlays::context::Request {
                        archive_options: Default::default(),
                        kind,
                        sources: vec![source.clone()],
                        destination: dest.clone(),
                    });
                let scene = Controller::scene(&mut app, viewport);
                let placement = scene
                    .placements
                    .iter()
                    .find(|p| p.overlay.is_some())
                    .unwrap();
                let span = placement
                    .overlay
                    .as_ref()
                    .unwrap()
                    .iter()
                    .find(|span| span.text.contains("enter "))
                    .unwrap();
                let col = span.x + span.text.find("enter ").unwrap() as u16 + 3;
                let row = span.y;
                // A real terminal cell centre over the visible action, not a
                // hand-picked logical coordinate known to satisfy hit testing.
                let (cx, cy, px, py) = (0..80u16)
                    .find_map(|cy| {
                        (0..251u16).find_map(|cx| {
                            let px = u32::from(cx) * 7 + 3;
                            let py = u32::from(cy) * 16 + 8;
                            (placement.pointer_pixels(px, py, false) == Some((col, row)))
                                .then_some((cx, cy, px, py))
                        })
                    })
                    .expect("visible action has a terminal mouse cell");
                Controller::input(
                    &mut app,
                    Input::Pointer {
                        action: "down".into(),
                        button: 0,
                        x: (u32::from(cx) * u32::from(viewport.columns) / 251) as u16,
                        y: (u32::from(cy) * u32::from(viewport.rows) / 80) as u16,
                        pixel: Some([px, py]),
                        modifiers: 0,
                    },
                );
                assert!(
                    !app.overlays.is_open(),
                    "scale {scale}: action did not execute"
                );
                fake.pump();
                app.tick();
                fake.pump();
                app.tick();
                assert_eq!(
                    std::fs::read(dest.join("source.txt")).unwrap(),
                    b"mouse copy"
                );
                assert_eq!(source.exists(), kind == OpKind::Copy);
            }
        }
    }

    #[test]
    fn graphical_fallback_keeps_popup_spans_when_pixel_layout_is_unavailable() {
        for (cells, surfaces, rows) in [(true, true, 40), (false, true, 24), (false, false, 40)] {
            let cfg = Config::default();
            let (core, fake) = crate::ui::fake::handle(cfg.core());
            let mut app = App::new(
                core,
                cfg,
                fake.home().join("config.toml"),
                None,
                Graphics::disabled(),
            );
            app.enable_graphical();
            let state = app.graphical.as_mut().unwrap();
            state.pixel_layout = true;
            state.cell_mode = cells;
            state.surface_mode = surfaces;
            let v = Viewport {
                rows,
                height: u32::from(rows) * 20,
                ..Viewport::default()
            };
            Controller::scene(&mut app, v);
            Controller::input(
                &mut app,
                Input::Key {
                    code: "char:c".into(),
                    modifiers: 0,
                },
            );
            let menu = Controller::scene(&mut app, v);
            assert!(menu.placements.is_empty());
            assert!(
                menu.spans.iter().any(|s| s.text.contains("Rename")),
                "Fallback lost popup content"
            );
        }
    }

    #[test]
    fn pixel_layout_rows_tabs_and_popup_remain_reachable_after_zoom() {
        let cfg = Config::default();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let directory = fake.home().join("listing");
        std::fs::create_dir(&directory).unwrap();
        for i in 0..100 {
            std::fs::write(directory.join(format!("file-{i:03}")), b"test").unwrap();
        }
        let mut app = App::new(
            core,
            cfg,
            fake.home().join("config.toml"),
            None,
            Graphics::disabled(),
        );
        app.enable_graphical();
        app.graphical.as_mut().unwrap().pixel_layout = true;
        app.core.send(Command::RestoreCommander {
            dirs: [directory.clone(), directory],
            active: 0,
            enabled: true,
        });
        fake.pump();
        app.tick();
        for (columns, rows, cw, ch) in [
            (100, 40, 8, 16),
            (120, 48, 10, 20),
            (90, 35, 16, 32),
            (128, 62, 7, 16),
        ] {
            let v = Viewport {
                columns,
                rows,
                width: u32::from(columns) * cw + 3,
                height: u32::from(rows) * ch + 1,
                generation: 1,
            };
            let scene = Controller::scene(&mut app, v);
            assert!(!scene.placements.is_empty());
            for p in &scene.placements {
                p.validate(v).unwrap();
            }
            for c in &scene.components {
                if let Component::ListRow { rect, .. } = c {
                    physical_cell(&app, rect.x + 4, rect.y);
                }
            }
            let row = scene
                .components
                .iter()
                .find_map(|c| match c {
                    Component::ListRow { rect, .. } => Some(*rect),
                    _ => None,
                })
                .unwrap();
            let (x, y) = physical_cell(&app, row.x + 4, row.y);
            Controller::input(
                &mut app,
                Input::Pointer {
                    pixel: None,
                    action: "down".into(),
                    button: 1,
                    x,
                    y,
                    modifiers: 0,
                },
            );
            let popup = Controller::scene(&mut app, v);
            assert!(popup.placements.iter().any(|p| p.overlay.is_some()));
            for row in scene.components.iter().filter(|c| {
                matches!(
                    c,
                    Component::ListRow {
                        selected: false,
                        ..
                    } | Component::Scrollbar { .. }
                )
            }) {
                assert!(
                    popup.components.contains(row),
                    "Popup changed a background row or scrollbar: {row:?}"
                );
            }
            let overlay = popup
                .placements
                .iter()
                .find(|p| p.overlay.is_some())
                .unwrap();
            // Every pixel in an action row must resolve to that action even
            // after Kitty quantizes it to the terminal cell centre. Checking
            // only whether some cell can reach the action missed this bug.
            assert_eq!(u32::from(overlay.target.y) % ch, 0);
            for row in 1..overlay.source.height - 1 {
                for offset in 0..ch {
                    let py = u32::from(overlay.target.y) + u32::from(row) * ch + offset;
                    let cell_center = (py / ch) * ch + ch / 2;
                    let px = u32::from(overlay.target.x) + 3 * cw + cw / 2;
                    assert_eq!(
                        overlay.pointer_pixels(px, cell_center, false).unwrap().1,
                        overlay.source.y + row,
                        "visible popup action and cell mouse target disagree"
                    );
                }
            }
            for y in overlay.source.y + 1..overlay.source.y + overlay.source.height - 1 {
                physical_cell(&app, overlay.source.x + 3, y);
            }
            Controller::input(
                &mut app,
                Input::Key {
                    code: "escape".into(),
                    modifiers: 0,
                },
            );
        }
    }

    #[test]
    fn native_file_row_pointer_regions_include_metadata_in_both_panes() {
        let cfg = Config::default();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let mut app = App::new(
            core,
            cfg,
            fake.home().join("config.toml"),
            None,
            Graphics::disabled(),
        );
        app.enable_graphical();
        app.graphical.as_mut().unwrap().pixel_layout = true;
        for commander in [false, true] {
            app.core.send(Command::RestoreCommander {
                dirs: [fake.home().to_path_buf(), fake.home().to_path_buf()],
                active: 0,
                enabled: commander,
            });
            fake.pump();
            app.tick();
            let scene = Controller::scene(
                &mut app,
                Viewport {
                    columns: 160,
                    rows: 40,
                    width: 1600,
                    height: 800,
                    generation: 1,
                },
            );
            let mut count = 0;
            for component in &scene.components {
                if let Component::ListRow { rect, .. } = component {
                    count += 1;
                    assert!(scene.pointer_regions.iter().any(|r| r.x == rect.x
                        && r.y == rect.y
                        && r.height == 1
                        && r.width > rect.width));
                }
            }
            assert!(count > 0);
        }
    }

    #[test]
    fn a_desk_list_header_click_sorts_by_its_column_and_again_reverses() {
        for theme in ["os2-warp", "playtronics"] {
            check_sort_headers(theme);
        }
    }

    fn check_sort_headers(theme: &str) {
        use crate::fold::sort::SortKey;
        fn click_header(app: &mut App, pane: usize, key: SortKey) {
            let viewport = Viewport {
                columns: 160,
                rows: 60,
                width: 1600,
                height: 1200,
                generation: 1,
            };
            Controller::scene(app, viewport);
            let rect = app
                .graphical
                .as_ref()
                .unwrap()
                .rack_hits
                .iter()
                .find(|(_, hit)| matches!(hit, RackHit::Pane(p, Action::SortBy(k)) if *p == pane && *k == key))
                .unwrap_or_else(|| panic!("no header for {key:?} in pane {pane}"))
                .0;
            let (x, y) = physical_cell(app, rect.x + rect.width / 2, rect.y);
            for action in ["down", "up"] {
                Controller::input(
                    app,
                    Input::Pointer {
                        pixel: None,
                        action: action.into(),
                        button: 0,
                        x,
                        y,
                        modifiers: 0,
                    },
                );
            }
        }
        let cfg = Config::default();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let mut app = App::new(
            core,
            cfg,
            fake.home().join("config.toml"),
            None,
            Graphics::disabled(),
        );
        app.theme = crate::ui::theme::tests_support::theme(theme);
        app.enable_graphical();
        app.graphical.as_mut().unwrap().pixel_layout = true;
        fake.pump();
        app.tick();
        assert_eq!(app.view.sort.key, SortKey::Name);

        click_header(&mut app, 0, SortKey::Size);
        fake.pump();
        app.tick();
        assert_eq!((app.view.sort.key, app.view.sort.reverse), (SortKey::Size, false));
        click_header(&mut app, 0, SortKey::Size);
        fake.pump();
        app.tick();
        assert_eq!((app.view.sort.key, app.view.sort.reverse), (SortKey::Size, true));
        click_header(&mut app, 0, SortKey::Name);
        fake.pump();
        app.tick();
        assert_eq!((app.view.sort.key, app.view.sort.reverse), (SortKey::Name, false));

        // In commander each pane's headers sort that pane, and focus it.
        let left = fake.fixture.path("projects/starwire");
        let right = fake.fixture.path("empty");
        app.core.send(Command::RestoreCommander {
            dirs: [left, right],
            active: 0,
            enabled: true,
        });
        fake.pump();
        app.tick();
        click_header(&mut app, 1, SortKey::Time);
        fake.pump();
        app.tick();
        assert_eq!(app.active_pane, 1);
        assert_eq!(app.panes[1].sort.key, SortKey::Time);
        assert_eq!(app.panes[0].sort.key, SortKey::Name);
        click_header(&mut app, 1, SortKey::Time);
        fake.pump();
        app.tick();
        assert!(app.panes[1].sort.reverse);
        assert!(!app.panes[0].sort.reverse);
        for key in [SortKey::Type, SortKey::Size, SortKey::Time, SortKey::Name] {
            for reverse in [false, true] {
                click_header(&mut app, 0, key);
                fake.pump();
                app.tick();
                assert_eq!((app.panes[0].sort.key, app.panes[0].sort.reverse), (key, reverse));
                assert_eq!((app.panes[1].sort.key, app.panes[1].sort.reverse), (SortKey::Time, true));
            }
        }
    }

    #[test]
    fn playtronics_places_anchors_below_the_toolbar_and_targets_the_active_pane() {
        let mut cfg = Config::default();
        cfg.ui.theme = "playtronics".into();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let mut app = App::new(core, cfg, fake.home().join("config.toml"), None, Graphics::disabled());
        app.enable_graphical();
        app.graphical.as_mut().unwrap().pixel_layout = true;
        let left = fake.fixture.path("projects/starwire");
        app.core.send(Command::RestoreCommander {
            dirs: [left.clone(), fake.fixture.path("empty")],
            active: 1,
            enabled: true,
        });
        fake.pump();
        app.tick();
        let viewport = Viewport { columns: 160, rows: 60, width: 1120, height: 960, generation: 1 };
        let click = |app: &mut App, px: u32, py: u32| {
            for action in ["down", "up"] {
                Controller::input(app, Input::Pointer {
                    pixel: Some([px, py]), action: action.into(), button: 0,
                    x: (px / 7) as u16, y: (py / 16) as u16, modifiers: 0,
                });
            }
        };
        let base = Controller::scene(&mut app, viewport);
        let stack = app.layout.last.as_ref().unwrap().rect_of(ModuleId::Stack);
        let toolbar = base.placements.iter().find(|p| p.source.y == stack.y).unwrap().target;
        click(&mut app, 48, u32::from(toolbar.y) + 24);
        let scene = Controller::scene(&mut app, viewport);
        let menu = scene.placements.iter().find(|p| p.overlay.is_some()).unwrap();
        menu.validate(viewport).unwrap();
        assert_eq!(menu.target.x, toolbar.x + 8);
        assert_eq!(menu.target.y, toolbar.y + rack_scene::OUTLINE_MENU_HEIGHT as u16);
        assert!(scene.components.iter().any(|c| matches!(c, Component::Menu { .. })));
        assert!(!scene.components.iter().any(|c| matches!(c, Component::Dialog { .. })));
        click(&mut app, 460, 230);
        assert!(app.places.is_none());
        assert_eq!(app.active_pane, 1, "outside press must not reach the left pane");
        app.act(Action::Places);
        for c in "home".chars() {
            app.key(KeyEvent::new(KeyCode::Char(c), starcore::crossterm::event::KeyModifiers::NONE));
        }
        Controller::scene(&mut app, viewport);
        click(&mut app, 65, u32::from(menu.target.y) + 80);
        assert!(app.places.is_none());
        fake.pump();
        app.tick();
        assert_eq!(app.panes[0].dir, left);
        assert_eq!(app.panes[1].dir, fake.home());
    }

    #[test]
    fn outline_footer_stops_the_displayed_copy_without_focusing_operations() {
        let mut cfg = Config::default();
        cfg.ui.theme = "playtronics".into();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let mut app = App::new(core, cfg, fake.home().join("config.toml"), None, Graphics::disabled());
        app.enable_graphical();
        app.graphical.as_mut().unwrap().pixel_layout = true;
        fake.pump();
        let dest = fake.fixture.path("empty");
        for source in ["projects/starwire/README.md", "projects/starwire/src/main.rs"] {
            app.core.send(Command::QueueOperation {
                kind: OpKind::Copy,
                sources: vec![fake.fixture.path(source)],
                dest: Some(dest.clone()),
            });
        }
        app.tick();
        let id = app.running_op_id().unwrap();
        let viewport = Viewport {
            columns: 100, rows: 36, width: 700, height: 576, generation: 1,
        };
        Controller::scene(&mut app, viewport);
        let cancel_rect = |app: &App| app.graphical.as_ref().unwrap().rack_hits.iter()
            .find(|(_, hit)| matches!(hit, RackHit::StopActive(target) if *target == id))
            .map(|(rect, _)| *rect);
        let rect = cancel_rect(&app).expect("cancel button while planning");
        fake.pump_one_op();
        app.tick();
        assert_eq!(fake.state().queue.running().unwrap().id, id);
        Controller::scene(&mut app, viewport);
        assert_eq!(cancel_rect(&app), Some(rect));
        let (x, y) = physical_cell(&app, rect.x + rect.width / 2, rect.y);
        for action in ["down", "up"] {
            Controller::input(&mut app, Input::Pointer {
                pixel: None, action: action.into(), button: 0, x, y, modifiers: 0,
            });
        }
        assert!(fake.state().queue.is_paused());
        assert!(fake.state().queue.iter().find(|op| op.id == id).unwrap().progress.is_cancelled());
        assert_eq!(app.layout.focus(), ModuleId::Stack);
        fake.pump();
        app.tick();
        assert!(!dest.join("README.md").exists());
        Controller::scene(&mut app, viewport);
        assert!(cancel_rect(&app).is_none());

        app.core.send(Command::Run);
        let next = app.running_op_id().unwrap();
        assert_ne!(next, id);
        app.rack_click(RackHit::StopActive(id));
        assert!(!fake.state().queue.is_paused());
        fake.pump();
        assert!(dest.join("main.rs").exists());
    }

    #[test]
    fn native_rack_controls_copy_to_the_clicked_pane_and_reveal_the_queue_cursor() {
        fn click(app: &mut App, predicate: impl Fn(RackHit) -> bool) {
            let rect = app
                .graphical
                .as_ref()
                .unwrap()
                .rack_hits
                .iter()
                .find(|(_, hit)| predicate(*hit))
                .unwrap()
                .0;
            let (x, y) = physical_cell(app, rect.x + rect.width / 2, rect.y);
            for action in ["down", "up"] {
                Controller::input(
                    app,
                    Input::Pointer {
                        pixel: None,
                        action: action.into(),
                        button: 0,
                        x,
                        y,
                        modifiers: 0,
                    },
                );
            }
        }
        let cfg = Config::default();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let mut app = App::new(
            core,
            cfg,
            fake.home().join("config.toml"),
            None,
            Graphics::disabled(),
        );
        app.enable_graphical();
        app.graphical.as_mut().unwrap().pixel_layout = true;
        let source = fake.fixture.path("projects/starwire");
        let dest = fake.fixture.path("empty");
        app.core.send(Command::RestoreCommander {
            dirs: [source.clone(), dest.clone()],
            active: 0,
            enabled: true,
        });
        fake.pump();
        app.tick();
        let cursor = app
            .view
            .rows.position("README.md")
            .unwrap();
        app.core.send(Command::CursorTo(cursor));
        fake.pump();
        app.tick();
        let viewport = Viewport {
            columns: 160,
            rows: 60,
            width: 1600,
            height: 1200,
            generation: 1,
        };
        Controller::scene(&mut app, viewport);
        click(&mut app, |hit| {
            matches!(hit, RackHit::Pane(0, Action::Yank))
        });
        fake.pump();
        app.tick();
        Controller::scene(&mut app, viewport);
        click(&mut app, |hit| {
            matches!(hit, RackHit::Pane(1, Action::Paste))
        });
        fake.pump();
        app.tick();
        assert_eq!(
            std::fs::read(dest.join("README.md")).unwrap(),
            std::fs::read(source.join("README.md")).unwrap()
        );
        assert_eq!(app.active_pane, 1);
        Controller::scene(&mut app, viewport);
        // Removed per-pane header controls must not remain invisible targets.
        let _padding = starcore::chrome::frame::padding_scope(true);
        let pane = pane_rect(
            app.layout.last.as_ref().unwrap().rect_of(ModuleId::Stack),
            0,
        );
        let sort = starcore::chrome::header::slots(pane, &app.panel_words(ModuleId::Stack))
            .into_iter()
            .find(|(word, _)| matches!(word, panels::Word::Sort))
            .unwrap()
            .1;
        let (x, y) = physical_cell(&app, sort.x, sort.y);
        Controller::input(
            &mut app,
            Input::Pointer {
                pixel: None,
                action: "down".into(),
                button: 0,
                x,
                y,
                modifiers: 0,
            },
        );
        assert!(!app.overlays.is_open());
        for index in 0..9 {
            let target = fake.home().join(format!("copy-{index}"));
            std::fs::create_dir(&target).unwrap();
            app.core.send(Command::QueueOperation {
                kind: OpKind::Copy,
                sources: vec![source.join("README.md")],
                dest: Some(target),
            });
        }
        fake.pump();
        app.tick();
        app.layout.focus_set(ModuleId::Operations);
        app.ops_cursor = app.view.ops.len() - 1;
        app.clamp_scrolls();
        Controller::scene(&mut app, viewport);
        let last = app.view.ops.len() - 1;
        click(
            &mut app,
            |hit| matches!(hit, RackHit::Operation(i) if i == last),
        );
        assert_eq!(app.ops_cursor, last);
        assert!(app.ops_scroll > 0);
        let regions = app.layout.last.clone().unwrap();
        assert_eq!(app.page_size() as usize, app.operations_visible(&regions));
        let above = app.ops_scroll;
        let queue = app.rack_queue_rect(&regions).unwrap();
        app.scroll_at(&regions, queue.x + 2, queue.y, -3);
        app.clamp_scrolls();
        assert!(app.ops_scroll < above);
        Controller::scene(&mut app, viewport);
        assert!(app
            .graphical
            .as_ref()
            .unwrap()
            .rack_hits
            .iter()
            .any(|(_, hit)| matches!(hit, RackHit::Operation(i) if *i == app.ops_cursor)));
        click(&mut app, |hit| {
            matches!(hit, RackHit::Word(panels::Word::Filter))
        });
        for ch in "README".chars() {
            Controller::input(
                &mut app,
                Input::Key {
                    code: format!("char:{ch}"),
                    modifiers: 0,
                },
            );
        }
        fake.pump();
        app.tick();
        let filtered = Controller::scene(&mut app, viewport);
        assert_eq!(app.view.rows.len(), 1);
        assert_eq!(app.view.rows.cached[0].name, "README.md");
        assert!(filtered.components.iter().any(|component| matches!(component,
            Component::Surface { surface, .. } if surface.nodes.iter().any(|node| matches!(node,
                starcore::native_surface::Primitive::Text { text, .. } if text == "FILTER / README│")))));
        Controller::input(
            &mut app,
            Input::Key {
                code: "escape".into(),
                modifiers: 0,
            },
        );
        fake.pump();
        app.tick();
        assert!(app.filter.is_none());
        assert!(app.view.rows.len() > 1);
    }

    #[test]
    fn workspace_navigation_styles_resize_and_switch_through_projected_targets() {
        fn target_cell(app: &App, rect: Rect) -> (u16, u16) {
            let state = app.graphical.as_ref().unwrap();
            let v = state.viewport.unwrap();
            (0..v.rows)
                .flat_map(|y| (0..v.columns).map(move |x| (x, y)))
                .find(|(x, y)| {
                    state
                        .placements
                        .iter()
                        .rev()
                        .find_map(|p| p.pointer(v, *x, *y, false))
                        .is_some_and(|(sx, sy)| rect.contains((sx, sy).into()))
                })
                .expect("workspace control reachable through cell-centre input")
        }
        use crate::config::WorkspaceNavigation;
        use crate::ui::tabs::{Action as TabAction, Hit};
        use starcore::terminal_graphics::renderer::{RenderMessage, Renderer};
        let mut renderer = Renderer::spawn().unwrap();
        for style in [
            WorkspaceNavigation::NumberedSessions,
            WorkspaceNavigation::Sidebar,
        ] {
            let mut cfg = Config::default();
            cfg.ui.theme = "kanagawa".into();
            cfg.ui.workspace_navigation = style;
            let (core, fake) = crate::ui::fake::handle(cfg.core());
            let mut app = App::new(
                core,
                cfg,
                fake.home().join("config.toml"),
                None,
                Graphics::disabled(),
            );
            std::fs::write(
                &app.cfg_path,
                "# Keep this comment\n[ui]\ntheme = \"kanagawa\"\n",
            )
            .unwrap();
            app.enable_graphical();
            app.graphical.as_mut().unwrap().pixel_layout = true;
            app.graphical.as_mut().unwrap().skin_mode = true;
            let first = app.core.state().tabs.active().id;
            for name in ["Pictures", "Archive work"] {
                app.tab_action(TabAction::New);
                let id = app.core.state().tabs.active().id;
                app.core.send(Command::RenameTab(id, name.into()));
            }
            fake.pump();
            app.tick();
            for (columns, rows, width, height) in [
                (160, 60, 1600, 1200),
                (160, 60, 960, 900),
                (100, 40, 1000, 800),
                (160, 60, 1600, 1200),
            ] {
                let v = Viewport {
                    columns,
                    rows,
                    width,
                    height,
                    generation: 1,
                };
                let scene = Controller::scene(&mut app, v);
                let regions = app.layout.last.clone().unwrap();
                assert_eq!(
                    regions.workspace_sidebar,
                    style == WorkspaceNavigation::Sidebar && columns >= 126
                );
                for p in &scene.placements {
                    p.validate(v).unwrap();
                }
                for component in &scene.components {
                    if let Component::Surface { surface, .. } = component {
                        surface.validate().unwrap();
                    }
                }
                let nav = regions.tabs.unwrap();
                let target = scene
                    .placements
                    .iter()
                    .find(|p| p.source == nav.into())
                    .unwrap();
                if regions.workspace_sidebar {
                    assert!(scene.components.iter().any(|c| matches!(c,
                        Component::Surface { rect,surface } if *rect == nav.into() && surface.background == scene.background)));
                    assert_eq!(target.target.width, 164);
                    let stack = regions.rect_of(ModuleId::Stack);
                    assert!(stack.x >= nav.right());
                    assert!(stack.width >= 100);
                } else {
                    assert_eq!(target.target.height, 28);
                }
                let footer = regions.status;
                let footer_surface = scene
                    .components
                    .iter()
                    .find_map(|c| match c {
                        Component::Surface { rect, surface } if *rect == footer.into() => {
                            Some(surface)
                        }
                        _ => None,
                    })
                    .unwrap();
                assert_eq!(footer_surface.height, 40);
                assert_eq!(footer_surface.background, hex(app.theme.rack.title));
                assert!(footer_surface.nodes.iter().all(|node| match node {
                    starcore::native_surface::Primitive::Text { size, mono, .. } =>
                        *size == 11 && *mono,
                    _ => true,
                }));
                let footer_hits: Vec<_> = app
                    .graphical
                    .as_ref()
                    .unwrap()
                    .rack_hits
                    .iter()
                    .filter(|(r, _)| r.y == footer.y)
                    .collect();
                assert_eq!(footer_hits.len(), 3);
                let help = footer_hits
                    .iter()
                    .find(|(_, hit)| matches!(hit, rack_scene::RackHit::Action(Action::Help)))
                    .unwrap()
                    .0;
                let (x, y) = target_cell(&app, help);
                Controller::input(
                    &mut app,
                    Input::Pointer {
                        pixel: None,
                        action: "down".into(),
                        button: 0,
                        x,
                        y,
                        modifiers: 0,
                    },
                );
                assert!(app.overlays.is_open());
                Controller::input(
                    &mut app,
                    Input::Key {
                        code: "escape".into(),
                        modifiers: 0,
                    },
                );
                assert!(!app.overlays.is_open());
                Controller::scene(&mut app, v);
                // Exercise terminal cell-centre projection, the least precise input path.
                let (hit, _) = app
                    .tab_hits
                    .iter()
                    .find(|(_, h)| matches!(h,Hit::Tab(id) if *id==first))
                    .unwrap();
                let (x, y) = physical_cell(&app, hit.x + 2, hit.y);
                Controller::input(
                    &mut app,
                    Input::Pointer {
                        pixel: None,
                        action: "down".into(),
                        button: 0,
                        x,
                        y,
                        modifiers: 0,
                    },
                );
                assert_eq!(app.core.state().tabs.active().id, first);
                fake.pump();
                app.tick();
                let scene = Controller::scene(&mut app, v);
                renderer.scene(&scene).unwrap();
                loop {
                    match renderer
                        .output
                        .recv_timeout(Duration::from_secs(20))
                        .unwrap()
                    {
                        RenderMessage::Frame {
                            pixels: Some(image),
                            ..
                        } => {
                            if let Some(dir) = std::env::var_os("STARFOLD_WORKSPACE_CAPTURES") {
                                std::fs::create_dir_all(&dir).unwrap();
                                image
                                    .save(
                                        PathBuf::from(dir)
                                            .join(format!("{style:?}-{width}x{height}.png")),
                                    )
                                    .unwrap();
                            }
                            break;
                        }
                        RenderMessage::Error { message } => panic!("{message}"),
                        _ => {}
                    }
                }
                let (rect, _) = app
                    .tab_hits
                    .iter()
                    .find(|(_, h)| matches!(h, Hit::Manage))
                    .unwrap();
                let (x, y) = physical_cell(&app, rect.x + rect.width / 2, rect.y);
                Controller::input(
                    &mut app,
                    Input::Pointer {
                        pixel: None,
                        action: "down".into(),
                        button: 0,
                        x,
                        y,
                        modifiers: 0,
                    },
                );
                assert!(app.tab_picker.is_some(), "style={style:?} viewport={v:?} physical={x},{y} nav={nav:?} hits={:?} projected={:?} overlays={} places={} resize={} drag={}", app.tab_hits, app.graphical.as_ref().unwrap().placements.iter().rev().find_map(|p|p.pointer(v,x,y,false)),app.overlays.is_open(),app.places.is_some(),app.layout.preview_resize.is_some(),app.graphical.as_ref().unwrap().drag.is_some());
                app.tab_picker = None;
                // Each click changes layout on the next frame and saves the
                // preference without changing the selected workspace or order.
                for expected in [
                    if style == WorkspaceNavigation::Sidebar {
                        WorkspaceNavigation::NumberedSessions
                    } else {
                        WorkspaceNavigation::Sidebar
                    },
                    style,
                ] {
                    let (rect, _) = app
                        .tab_hits
                        .iter()
                        .find(|(_, h)| matches!(h, Hit::NavigationMode))
                        .unwrap();
                    let (x, y) = target_cell(&app, *rect);
                    Controller::input(
                        &mut app,
                        Input::Pointer {
                            pixel: None,
                            action: "down".into(),
                            button: 0,
                            x,
                            y,
                            modifiers: 0,
                        },
                    );
                    assert_eq!(app.cfg.ui.workspace_navigation, expected);
                    assert_eq!(
                        Config::load(&app.cfg_path).unwrap().ui.workspace_navigation,
                        expected
                    );
                    assert!(std::fs::read_to_string(&app.cfg_path)
                        .unwrap()
                        .contains("# Keep this comment"));
                    assert_eq!(app.core.state().tabs.active().id, first);
                    assert_eq!(app.core.state().tabs.tabs.len(), 3);
                    let updated = Controller::scene(&mut app, v);
                    assert_eq!(
                        app.layout.last.as_ref().unwrap().workspace_sidebar,
                        expected == WorkspaceNavigation::Sidebar && columns >= 126
                    );
                    for p in &updated.placements {
                        p.validate(v).unwrap();
                    }
                    for component in &updated.components {
                        if let Component::Surface { surface, .. } = component {
                            surface.validate().unwrap();
                        }
                    }
                }
            }
            app.graphical.as_mut().unwrap().cell_mode = true;
            Controller::scene(
                &mut app,
                Viewport {
                    columns: 60,
                    rows: 21,
                    width: 600,
                    height: 420,
                    generation: 2,
                },
            );
            assert!(!app.layout.last.as_ref().unwrap().workspace_sidebar);
            assert!(app.tab_hits.iter().any(|(_, h)| matches!(h, Hit::Close(_))));
        }
    }

    #[test]
    fn rack_native_frames_preserve_pointer_projection_after_resize() {
        use starcore::terminal_graphics::renderer::{RenderMessage, Renderer};
        let mut renderer = Renderer::spawn().unwrap();
        for theme in [
            "terminal",
            "catppuccin-mocha",
            "catppuccin-latte",
            "kanagawa",
            "gruvbox-light",
            "gruvbox-light-soft",
            "dos-shell",
            "norton-commander",
            "windows-311",
        ] {
            let mut cfg = Config::default();
            cfg.ui.theme = theme.into();
            cfg.preview.image_scale = crate::config::Scale::Smooth;
            let (core, fake) = crate::ui::fake::handle(cfg.core());
            let mut app = App::new(
                core,
                cfg,
                fake.home().join("config.toml"),
                None,
                Graphics::disabled(),
            );
            app.enable_graphical();
            app.graphical.as_mut().unwrap().pixel_layout = true;
            app.graphical.as_mut().unwrap().skin_mode = true;
            let pictures = fake
                .fixture
                .path("Downloads/lemmings-playdate-game.zip/Lemmings.pdx");
            std::fs::create_dir_all(&pictures).unwrap();
            std::fs::copy(
                fake.fixture.path("pictures/harbour.png"),
                pictures.join("harbour.png"),
            )
            .unwrap();
            for name in ["Exports", "RAW"] {
                std::fs::create_dir(pictures.join(name)).unwrap();
            }
            std::fs::copy(pictures.join("harbour.png"), pictures.join("blue-hour.png")).unwrap();
            std::fs::copy(
                fake.fixture.path("projects/starwire/README.md"),
                pictures.join("field-notes.md"),
            )
            .unwrap();
            app.core.send(Command::RestoreCommander {
                dirs: [pictures.clone(), fake.home().to_path_buf()],
                active: 0,
                enabled: true,
            });
            fake.pump();
            app.tick();
            let readme = pictures.join("harbour.png");
            let cursor = app
                .view
                .rows.position("harbour.png")
                .unwrap();
            app.core.send(Command::CursorTo(cursor));
            app.core.send(Command::ToggleMarkPath(readme.clone()));
            app.core.send(Command::Preview(readme.clone()));
            app.core.send(Command::QueueOperation {
                kind: OpKind::Copy,
                sources: vec![readme],
                dest: Some(fake.home().to_path_buf()),
            });
            fake.pump();
            app.tick();
            let readme = pictures.join("harbour.png");
            // Copy completion reveals the destination. Restore source focus
            // before marking its file and let the fake worker load its preview.
            app.focus_pane(0);
            fake.pump();
            app.tick();
            app.core.send(Command::Preview(readme.clone()));
            fake.pump();
            app.tick();
            if !app.core.state().selection.is_marked(&readme) {
                app.core.send(Command::ToggleMarkPath(readme));
                fake.pump();
                app.tick();
            }
            for (columns, rows, width, height, preview_rows) in [
                (140, 57, 1400, 1147, None),
                (160, 60, 1600, 1200, None),
                (160, 60, 960, 900, None),
                (80, 36, 800, 720, None),
                (60, 21, 600, 420, None),
                (160, 60, 1600, 1200, Some(44)),
            ] {
                let viewport = Viewport {
                    columns,
                    rows,
                    width,
                    height,
                    generation: 1,
                };
                app.layout.native_preview_rows = preview_rows;
                app.focus_pane(0);
                let mut scene = Controller::scene(&mut app, viewport);
                if app.layout.preview_open {
                    let deadline = Instant::now() + Duration::from_secs(5);
                    while app.graphical.as_ref().unwrap().image.is_none() {
                        assert!(Instant::now() < deadline,
                            "image preview unavailable: theme={theme}, viewport={columns}x{rows}, kind={:?}, cursor={:?}",
                            app.view.preview.as_deref().map(std::mem::discriminant), app.view.cursor_path);
                        std::thread::sleep(Duration::from_millis(10));
                        fake.pump();
                        app.tick();
                        scene = Controller::scene(&mut app, viewport);
                    }
                }
                let regions = app.layout.last.clone().unwrap();
                if app.graphical.as_ref().unwrap().uses_pixel_layout() {
                    assert!(
                        scene
                            .components
                            .iter()
                            .all(|c| !matches!(c, Component::Panel { .. } | Component::Tab { .. })),
                        "native chrome must not paint legacy pane or tab outlines"
                    );
                    let focused = {
                        let _chrome = starcore::chrome::frame::padding_scope(
                            app.graphical.as_ref().unwrap().padded_chrome,
                        );
                        let _rack = panels::stack::rack_scope(
                            app.graphical.as_ref().unwrap().uses_pixel_layout()
                                && layout::rack_browser(&regions),
                            app.theme.desktop_chrome(),
                            app.layout.outline && !app.layout.studio,
                        );
                        if app.commander {
                            pane_rect(regions.rect_of(ModuleId::Stack), app.active_pane)
                        } else {
                            regions.rect_of(ModuleId::Stack)
                        }
                    };
                    let target = rack_scene::pixel_bounds(
                        focused,
                        (
                            (width / u32::from(columns)) as u16,
                            (height / u32::from(rows)) as u16,
                        ),
                        &scene.placements,
                    );
                    let mut expected = starcore::native_surface::Surface::new(
                        target.width,
                        target.height,
                        "transparent".into(),
                    )
                    .with_physical_text();
                    app.theme.rack.focus(
                        &mut expected,
                        starcore::native_surface::PixelRect::new(0, 0, target.width, target.height),
                    );
                    if theme == "kanagawa" {
                        assert!(
                            expected.nodes.iter().any(|node| matches!(node,
                                starcore::native_surface::Primitive::Sprite { tint: Some(color), .. }
                                if color == "#7e9cd8"
                            )),
                            "Kanagawa focus must match AMP's exact accent, without dimming"
                        );
                    }
                    assert!(
                        scene.components.iter().any(|c| matches!(c,
                            Component::Surface { rect, surface }
                            if *rect == focused.into() && surface.nodes == expected.nodes
                        )),
                        "focus must use AMP's thin outline at the pane's physical size"
                    );
                }
                if preview_rows.is_some() {
                    assert!(regions.rect_of(ModuleId::Stack).height < 18);
                    assert!(scene.components.iter().any(|component| matches!(component,
                        Component::Surface { surface, .. }
                        if surface.nodes.iter().any(|node| matches!(node,
                            starcore::native_surface::Primitive::Text { text, .. } if text == "FILES · LEFT"
                        ))
                    )), "short Commander panes must retain the native CORE header");
                    assert!(
                        scene.components.iter().any(|component| matches!(component,
                            Component::Surface { surface, .. }
                            if surface.nodes.iter().any(|node| matches!(node,
                                starcore::native_surface::Primitive::Text { text, .. }
                                if text.contains("harbour.png") && text.contains('■')
                            ))
                        )),
                        "shrinking the file pane must keep its marked cursor visible"
                    );
                }
                let preview = regions.rect_of(ModuleId::Preview);
                let operations = regions.rect_of(ModuleId::Operations);
                assert!(operations.is_empty() || operations.y >= preview.bottom());
                if app.graphical.as_ref().unwrap().uses_pixel_layout() {
                    let stack = regions.rect_of(ModuleId::Stack);
                    let mut files: Vec<_> = scene
                        .placements
                        .iter()
                        .filter(|p| {
                            p.source.y == stack.y
                                && p.source.height == stack.height
                                && p.source.x >= stack.x
                                && p.source.x + p.source.width <= stack.right()
                        })
                        .map(|p| p.target)
                        .collect();
                    files.sort_by_key(|r| r.x);
                    assert_eq!(files.len(), 2);
                    let gap = starcore::native_surface::Metrics::from_cell(
                        (width / u32::from(columns)) as u16,
                        (height / u32::from(rows)) as u16,
                    )
                    .gap;
                    assert_eq!(files[1].x - (files[0].x + files[0].width), gap);
                    let preview_target = scene
                        .placements
                        .iter()
                        .find(|p| p.source == preview.into())
                        .unwrap()
                        .target;
                    assert_eq!(preview_target.y - (files[0].y + files[0].height), gap);
                    if !operations.is_empty() {
                        let ops = scene
                            .placements
                            .iter()
                            .find(|p| p.source == operations.into())
                            .unwrap()
                            .target;
                        assert_eq!(ops.y - (preview_target.y + preview_target.height), gap);
                    }
                    assert_eq!(
                        scene.background,
                        hex(starcore::theme::Resolve::core(&app.theme).bg)
                    );
                }
                for placement in &scene.placements {
                    placement.validate(viewport).unwrap();
                }
                for component in &scene.components {
                    if let Component::Surface { surface, .. } = component {
                        surface.validate().unwrap();
                    }
                }
                for (module, rect) in [
                    (ModuleId::Preview, preview),
                    (ModuleId::Operations, operations),
                ] {
                    if let Some(placement) =
                        scene.placements.iter().find(|p| p.source == rect.into())
                    {
                        let x = u32::from(placement.target.x + placement.target.width / 2);
                        let y = u32::from(placement.target.y + placement.target.height / 2);
                        let (col, row) = placement.pointer_pixels(x, y, false).unwrap();
                        assert_eq!(regions.hit(col, row), Some(module));
                    }
                }
                renderer.scene(&scene).unwrap();
                loop {
                    match renderer
                        .output
                        .recv_timeout(Duration::from_secs(20))
                        .unwrap()
                    {
                        RenderMessage::Frame {
                            pixels: Some(image),
                            ..
                        } => {
                            assert_eq!(image.dimensions(), (width, height));
                            if let Some(dir) = std::env::var_os("STARFOLD_RACK_CAPTURES") {
                                std::fs::create_dir_all(&dir).unwrap();
                                image
                                    .save(PathBuf::from(dir).join(format!(
                                        "native-{theme}-{columns}x{rows}{}.png",
                                        if preview_rows.is_some() {
                                            "-short"
                                        } else if width / u32::from(columns) < 8 {
                                            "-dense"
                                        } else {
                                            ""
                                        }
                                    )))
                                    .unwrap();
                            }
                            break;
                        }
                        RenderMessage::Error { message } => panic!("{message}"),
                        _ => {}
                    }
                }
            }
            let resized = Viewport {
                columns: 100,
                rows: 30,
                width: 1000,
                height: 600,
                generation: 2,
            };
            Controller::scene(&mut app, resized);
            let regions = app.layout.last.as_ref().unwrap();
            assert_ne!(
                regions.rect_of(ModuleId::Preview).y,
                regions.rect_of(ModuleId::Operations).y
            );
            assert!(app.theme.graphical_rows);
        }
    }

    #[test]
    fn studio_switch_projects_both_folders_and_restores_balance() {
        use super::rack_scene::RackHit;
        let mut cfg = Config::default();
        cfg.ui.theme = "playtronics".into();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let mut app = App::new(core, cfg, fake.home().join("config.toml"), None, Graphics::disabled());
        app.enable_graphical();
        app.graphical.as_mut().unwrap().pixel_layout = true;
        app.graphical.as_mut().unwrap().skin_mode = true;
        fake.pump();
        app.tick();
        let v = Viewport { columns: 147, rows: 68, width: 1471, height: 1360, generation: 1 };
        for commander in [true, false] {
            app.rack_click(RackHit::View(commander));
            fake.pump();
            app.tick();
            for studio in [true, false] {
                Controller::scene(&mut app, v);
                let rect = app.graphical.as_ref().unwrap().rack_hits.iter()
                    .find(|(_, hit)| matches!(hit, RackHit::Action(Action::ToggleLayout))).unwrap().0;
                app.graphical_pointer("down", 0, rect.x + rect.width / 2, rect.y, 0);
                let scene = Controller::scene(&mut app, v);
                let r = app.layout.last.as_ref().unwrap();
                assert_eq!(r.studio, studio);
                if studio {
                    let preview = r.rect_of(ModuleId::Preview);
                    let stack = r.rect_of(ModuleId::Stack);
                    assert!(preview.y >= stack.bottom());
                    assert_eq!((preview.x, preview.width), (stack.x, stack.width));
                    assert_eq!(scene.resize_handles.len(), 1);
                    let _chrome = starcore::chrome::frame::padding_scope(true);
                    let below = scene.placements.iter().find(|p| p.source == preview.into()).unwrap();
                    assert_eq!(u32::from(below.target.width), v.width);
                    for i in 0..if commander { 2 } else { 1 } {
                        let source = if commander { r.pane(i) } else { stack };
                        let p = scene.placements.iter().find(|p| p.source == source.into()).unwrap();
                        assert_eq!(r.pane_at(source.x + 2, source.y + 4), i);
                        assert!(p.target.y + p.target.height <= below.target.y);
                    }
                    for component in &scene.components {
                        if let Component::Surface { surface, .. } = component {
                            surface.validate().unwrap();
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn workbench_tiles_project_to_the_correct_row_and_follow_pane_swaps() {
        let mut cfg = Config::default();
        cfg.ui.theme = "playtronics".into();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let mut app = App::new(core, cfg, fake.home().join("config.toml"), None, Graphics::disabled());
        app.enable_graphical();
        app.graphical.as_mut().unwrap().pixel_layout = true;
        app.graphical.as_mut().unwrap().skin_mode = true;
        app.core.send(Command::RestoreCommander {
            dirs: [fake.fixture.path("projects/starwire"), fake.home().to_path_buf()],
            active: 0,
            enabled: true,
        });
        fake.pump();
        app.tick();
        let viewport = Viewport { columns: 160, rows: 60, width: 1600, height: 1200, generation: 1 };
        Controller::scene(&mut app, viewport);
        app.rack_click(RackHit::Grid(1, true));
        let scene = Controller::scene(&mut app, viewport);
        for component in &scene.components {
            if let Component::Surface { surface, .. } = component {
                surface.validate().unwrap();
            }
        }
        let g = app.graphical.as_ref().unwrap();
        assert_eq!(g.grid, [false, true, false]);
        let (tile, _) = g.tiles[1];
        let (x, y) = physical_cell(&app, tile.x + tile.width / 2, tile.y + tile.height / 2);
        for action in ["down", "up"] {
            Controller::input(&mut app, Input::Pointer {
                pixel: None, action: action.into(), button: 0, x, y, modifiers: 0,
            });
        }
        fake.pump();
        app.tick();
        assert_eq!(app.panes[0].cursor, 1);
        app.rack_click(RackHit::SwapPanes);
        assert_eq!(app.graphical.as_ref().unwrap().grid, [false, false, true]);
    }

    #[test]
    fn balance_shared_controls_keep_the_source_pane_and_confirm_transfers() {
        let mut cfg = Config::default();
        cfg.ui.theme = "playtronics".into();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let mut app = App::new(core, cfg, fake.home().join("config.toml"), None, Graphics::disabled());
        app.enable_graphical();
        app.graphical.as_mut().unwrap().pixel_layout = true;
        app.graphical.as_mut().unwrap().skin_mode = true;
        app.core.send(Command::RestoreCommander {
            dirs: [fake.fixture.path("projects/starwire"), fake.home().to_path_buf()],
            active: 0,
            enabled: true,
        });
        fake.pump();
        app.tick();
        let viewport = Viewport { columns: 160, rows: 60, width: 1600, height: 1200, generation: 1 };
        for width in [520, 1600] {
            Controller::scene(&mut app, Viewport { width, ..viewport });
            let hits = &app.graphical.as_ref().unwrap().rack_hits;
            let filters: Vec<_> = hits.iter().filter(|(_, hit)| matches!(hit, RackHit::Action(Action::Filter))).collect();
            assert_eq!(filters.len(), 1);
            let rect = filters[0].0;
            let stack = app.layout.last.as_ref().unwrap().rect_of(ModuleId::Stack);
            let target = app.graphical.as_ref().unwrap().placements.iter()
                .find(|p| p.source.y == stack.y && p.source.x > stack.x).unwrap().target;
            let px = u32::from(rect.x + rect.width / 2) * width / 160;
            Controller::input(&mut app, Input::Pointer {
                pixel: Some([px, u32::from(target.y) + 30]),
                action: "down".into(), button: 0, x: 0, y: 0, modifiers: 0,
            });
            assert!(app.filter.is_some());
            assert_eq!(app.active_pane, 0);
            app.key(KeyEvent::from(KeyCode::Esc));
        }
        app.focus_pane(1);
        fake.pump();
        app.tick();
        let left = app.panes[0].dir.clone();
        let right = app.panes[1].dir.clone();
        Controller::scene(&mut app, viewport);
        let workbench = &app.graphical.as_ref().unwrap().rack_hits;
        for action in [Action::NewFolder, Action::TogglePreview] {
            assert!(workbench.iter().any(|(_, hit)| matches!(hit, RackHit::Action(a) if *a == action)));
        }
        for pane in [0, 1] {
            assert!(workbench.iter().any(|(_, hit)| matches!(hit, RackHit::Pane(p, Action::Filter) if *p == pane)));
        }
        for active in [0, 1] {
            Controller::scene(&mut app, viewport);
            let halves: Vec<_> = app.graphical.as_ref().unwrap().rack_hits.iter()
                .filter(|(_, hit)| matches!(hit, RackHit::SwapPanes)).map(|(r, _)| *r).collect();
            assert_eq!(halves.len(), 2);
            let rect = halves[active];
            let x = rect.x + rect.width / 2;
            app.graphical_pointer("move", 0, x, rect.y, 0);
            assert!(app.graphical.as_ref().unwrap().swap_hovered);
            assert_eq!(app.active_pane, 1 - active);
            app.graphical_pointer("down", 0, x, rect.y, 0);
            app.graphical_pointer("move", 0, x, rect.y + 4, 0);
            assert!(!app.graphical.as_ref().unwrap().swap_hovered);
            assert_eq!(app.active_pane, active);
            assert_eq!(app.panes[active].dir, right);
            assert_eq!(app.panes[1 - active].dir, left);
            assert!(app.core.state().queue.is_empty());
        }
        for kind in [OpKind::Copy, OpKind::Move] {
            Controller::scene(&mut app, viewport);
            let rect = app.graphical.as_ref().unwrap().rack_hits.iter()
                .find(|(_, hit)| matches!(hit, RackHit::Transfer(k) if *k == kind)).unwrap().0;
            app.graphical_pointer("down", 0, rect.x + rect.width / 2, rect.y, 0);
            assert_eq!(app.active_pane, 1);
            assert!(app.overlays.is_open());
            assert!(app.core.state().queue.is_empty());
            app.overlays.close();
        }
    }

    #[test]
    fn balance_commander_resize_keeps_both_file_grids_stationary() {
        let mut cfg = Config::default();
        cfg.ui.theme = "playtronics".into();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let mut app = App::new(core, cfg, fake.home().join("config.toml"), None, Graphics::disabled());
        app.enable_graphical();
        app.graphical.as_mut().unwrap().pixel_layout = true;
        app.act(Action::ToggleView);
        fake.pump();
        app.tick();
        assert!(app.commander);
        for (rows, height) in [(60, 960), (48, 960), (108, 1728), (36, 576)] {
            let viewport = Viewport { columns: 180, rows, width: 1440, height, generation: rows.into() };
            let mut edges = None;
            let mut bounds = (u16::MAX, 0);
            for requested in std::iter::once(None).chain((2..rows).map(Some)) {
                app.layout.native_preview_rows = requested;
                let scene = Controller::scene(&mut app, viewport);
                let regions = app.layout.last.as_ref().unwrap();
                let preview = regions.rect_of(ModuleId::Preview);
                let split = scene.placements.iter().find(|p| p.source == preview.into()).unwrap();
                bounds = (bounds.0.min(split.target.y), bounds.1.max(split.target.y));
                let _chrome = starcore::chrome::frame::padding_scope(true);
                for pane in 0..2 {
                    let rect = regions.pane(pane);
                    let p = scene.placements.iter().find(|p| p.source == rect.into()).unwrap();
                    let top = [1, 2, 3, 4, 5, 6, 7, 8].map(|r| p.row_edge(r));
                    assert_eq!(*edges.get_or_insert(top), top, "{rows} {requested:?} pane {pane}");
                    assert_eq!(top[7] - top[6], 32.0);
                    assert_eq!(p.target.y + p.target.height + crate::ui::desk::GUTTER, split.target.y);
                }
            }
            assert!(bounds.1 > bounds.0);
        }
    }

    #[test]
    fn balance_rows_keep_their_pitch_and_selection_when_preview_takes_focus() {
        let mut cfg = Config::default();
        cfg.ui.theme = "playtronics".into();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let mut app = App::new(core, cfg, fake.home().join("config.toml"), None, Graphics::disabled());
        app.enable_graphical();
        let state = app.graphical.as_mut().unwrap();
        state.pixel_layout = true;
        state.skin_mode = true;
        fake.pump();
        app.tick();
        for rows in [60, 48, 60] {
            let viewport = Viewport { columns: 180, rows, width: 1440, height: 960, generation: rows.into() };
            Controller::scene(&mut app, viewport);
            app.layout.focus_set(ModuleId::Preview);
            let scene = Controller::scene(&mut app, viewport);
            let regions = app.layout.last.as_ref().unwrap();
            let stack = regions.rect_of(ModuleId::Stack);
            let preview = regions.rect_of(ModuleId::Preview);
            let browser = scene.placements.iter().find(|p| p.source.y == stack.y).unwrap();
            let pitch = browser.row_edge(6) - browser.row_edge(5);
            assert!((28.0..=36.0).contains(&pitch), "{rows} terminal rows gave {pitch}px file rows");
            assert!(scene.placements.iter().any(|p| p.source == preview.into() && p.target.width == 1440));
            assert!(scene.components.iter().any(|component| matches!(component,
                Component::Surface { rect, surface } if rect.y == stack.y &&
                    surface.nodes.iter().any(|node| matches!(node,
                        starcore::native_surface::Primitive::Text { text, .. } if text.starts_with("1 selected")
                    ))
            )));
        }
    }

    #[test]
    fn outline_view_switch_selects_each_mode_without_toggling_the_current_one() {
        use super::rack_scene::RackHit;
        let mut cfg = Config::default();
        cfg.ui.theme = "playtronics".into();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let mut app = App::new(core, cfg, fake.home().join("config.toml"), None, Graphics::disabled());
        app.enable_graphical();
        app.graphical.as_mut().unwrap().pixel_layout = true;
        app.graphical.as_mut().unwrap().skin_mode = true;
        fake.pump();
        app.tick();
        for (width, columns) in [(1571u16, 157), (1400, 140), (780, 78), (520, 65)] {
            let viewport = Viewport {
                columns, rows: 40, width: width.into(), height: 800, generation: width.into(),
            };
            for desired in [false, true, true, false] {
                let scene = Controller::scene(&mut app, viewport);
                let regions = app.layout.last.as_ref().unwrap();
                let tabs = regions.tabs.unwrap();
                let stack = regions.rect_of(ModuleId::Stack);
                for height in [500, 799, 1000, 1368, 1601] {
                    let v = Viewport { height, rows: (height / 20) as u16, ..viewport };
                    let placements = pixel_placements(regions, app.commander, v, true, true, 0);
                    let tab = placements.iter().find(|p| p.source == tabs.into()).unwrap().target;
                    let files = placements.iter().find(|p| p.source.y == stack.y).unwrap().target;
                    assert_eq!(tab.y + tab.height + 1, files.y);
                    assert_eq!(tab.height, 48);
                    if app.commander {
                        let right = placements.iter()
                            .find(|p| p.source == pane_rect(stack, 1).into()).unwrap().target;
                        assert_eq!(files.x + files.width, right.x);
                        assert_eq!(files.width + right.width, width);
                        assert!(files.width.abs_diff(right.width) <= 1);
                    }
                }
                let hits = &app.graphical.as_ref().unwrap().rack_hits;
                let buttons: Vec<_> = hits.iter().filter_map(|(rect, hit)| match hit {
                    RackHit::View(mode) => Some((*rect, *mode)),
                    _ => None,
                }).collect();
                assert_eq!(buttons.len(), 2, "width {width}");
                assert_eq!(buttons[0].0.right(), buttons[1].0.x);
                for component in &scene.components {
                    if let Component::Surface { surface, .. } = component {
                        surface.validate().unwrap();
                    }
                }
                let (r, _) = buttons.iter().find(|(_, mode)| *mode == desired).unwrap();
                app.graphical_pointer("down", 0, r.x + r.width / 2, r.y, 0);
                fake.pump();
                app.tick();
                assert_eq!(app.commander, desired, "width {width}");
            }
        }
    }

    #[test]
    fn outline_keeps_the_image_and_preview_full_width() {
        use starcore::terminal_graphics::renderer::{RenderMessage, Renderer};
        let mut cfg = Config::default();
        cfg.ui.theme = "playtronics".into();
        cfg.ui.workspace_navigation = crate::config::WorkspaceNavigation::Sidebar;
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let mut app = App::new(core, cfg, fake.home().join("config.toml"), None, Graphics::disabled());
        app.enable_graphical();
        app.graphical.as_mut().unwrap().pixel_layout = true;
        app.graphical.as_mut().unwrap().skin_mode = true;
        let file = fake.fixture.path("pictures/harbour.png");
        app.core.send(Command::RestoreCommander {
            dirs: [fake.fixture.path("pictures"), fake.home().to_path_buf()],
            active: 0,
            enabled: true,
        });
        fake.pump();
        app.tick();
        app.core.send(Command::Preview(file));
        fake.pump();
        app.tick();
        let viewport = Viewport { columns: 140, rows: 50, width: 1400, height: 1000, generation: 1 };
        let mut scene = Controller::scene(&mut app, viewport);
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.graphical.as_ref().unwrap().image.is_none() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
            app.tick();
            scene = Controller::scene(&mut app, viewport);
        }
        assert!(app.layout.outline);
        let regions = app.layout.last.as_ref().unwrap();
        let preview = regions.rect_of(ModuleId::Preview);
        assert_eq!(preview.width, regions.area.width);
        assert!(!regions.workspace_sidebar);
        let target = scene.placements.iter().find(|p| p.source == preview.into()).unwrap().target;
        assert_eq!(u32::from(target.width), viewport.width);
        assert!(scene.components.iter().any(|c| matches!(c,
            Component::Image { rect, .. } if rect.width >= preview.width - 4
        )));
        for component in &scene.components {
            if let Component::Surface { surface, .. } = component {
                surface.validate().unwrap();
            }
        }
        if let Some(dir) = std::env::var_os("STARFOLD_RACK_CAPTURES") {
            let mut renderer = Renderer::spawn().unwrap();
            renderer.scene(&scene).unwrap();
            loop {
                match renderer.output.recv_timeout(Duration::from_secs(20)).unwrap() {
                    RenderMessage::Frame { pixels: Some(image), .. } => {
                        std::fs::create_dir_all(&dir).unwrap();
                        image.save(PathBuf::from(dir).join("playtronics.png")).unwrap();
                        break;
                    }
                    RenderMessage::Error { message } => panic!("{message}"),
                    _ => {}
                }
            }
        }
        let key = |code| KeyEvent::new(code, starcore::crossterm::event::KeyModifiers::NONE);
        app.key(key(KeyCode::Char('i')));
        Controller::scene(&mut app, viewport);
        let enlarged = app.layout.last.as_ref().unwrap().rect_of(ModuleId::Preview);
        assert!(enlarged.height > preview.height);
        app.key(key(KeyCode::Esc));
        Controller::scene(&mut app, viewport);
        assert_eq!(app.layout.last.as_ref().unwrap().rect_of(ModuleId::Preview), preview);
    }

    #[test]
    fn native_chrome_surfaces_fit_and_operations_only_allocate_when_needed() {
        let cfg = Config::default();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let mut app = App::new(
            core,
            cfg,
            fake.home().join("config.toml"),
            None,
            Graphics::disabled(),
        );
        app.enable_graphical();
        app.graphical.as_mut().unwrap().pixel_layout = true;
        for (columns, rows, width, height) in [
            (80, 36, 640, 576),
            (160, 54, 1600, 1080),
            (220, 70, 2640, 1680),
        ] {
            let viewport = Viewport {
                columns,
                rows,
                width,
                height,
                generation: 1,
            };
            let scene = Controller::scene(&mut app, viewport);
            let surfaces = scene
                .components
                .iter()
                .filter_map(|c| match c {
                    Component::Surface { surface, .. } => Some(surface),
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert!(!surfaces.is_empty());
            for surface in surfaces {
                surface.validate().unwrap();
            }
            let ops_height = app
                .layout
                .last
                .as_ref()
                .unwrap()
                .rect_of(ModuleId::Operations)
                .height;
            assert_eq!(ops_height, 0);
            app.layout.focus_set(ModuleId::Operations);
            let scene = Controller::scene(&mut app, viewport);
            assert_eq!(
                app.layout
                    .last
                    .as_ref()
                    .unwrap()
                    .rect_of(ModuleId::Operations)
                    .height,
                ops_height
            );
            for component in scene.components {
                if let Component::Surface { surface, .. } = component {
                    surface.validate().unwrap();
                }
            }
            app.layout.focus_set(ModuleId::Stack);
            app.view.ops_active = true;
            app.view.ops = vec![panels::operations::OpRow {
                title: "DELETE fixture".into(),
                status: "Permission denied".into(),
                bar: None,
                tone: panels::operations::Tone::Failed,
            }];
            for _ in 0..2 {
                let failed = Controller::scene(&mut app, viewport);
                let regions = app.layout.last.as_ref().unwrap();
                let operations = regions.rect_of(ModuleId::Operations);
                assert!(operations.height >= 6);
                assert_eq!(operations.width, regions.rect_of(ModuleId::Preview).width);
                assert!(operations.y >= regions.rect_of(ModuleId::Preview).bottom());
                for placement in &failed.placements {
                    placement.validate(viewport).unwrap();
                }
                assert!(failed.spans.iter().any(|span| span.text.contains("Permission denied")) || failed.components.iter().any(|component| matches!(component,
                    Component::Surface { surface, .. } if surface.nodes.iter().any(|primitive| matches!(primitive,
                        starcore::native_surface::Primitive::Text { text, .. } if text.contains("Permission denied"))))));
            }
            app.view.ops_active = false;
            app.view.ops.clear();
        }
    }

    #[test]
    fn preview_divider_drag_keeps_focus_geometry_and_never_starts_file_drag() {
        let cfg = Config::default();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let mut app = App::new(
            core,
            cfg,
            fake.home().join("config.toml"),
            None,
            Graphics::disabled(),
        );
        app.enable_graphical();
        app.graphical.as_mut().unwrap().pixel_layout = true;
        let v = Viewport {
            width: 1000,
            height: 800,
            columns: 100,
            rows: 50,
            ..Viewport::default()
        };
        let original = Controller::scene(&mut app, v);
        let before = app.layout.last.clone().unwrap();
        app.layout.focus_set(ModuleId::Preview);
        let focused = Controller::scene(&mut app, v);
        assert_eq!(original.placements, focused.placements);
        app.layout.focus_set(ModuleId::Stack);
        Controller::scene(&mut app, v);
        let handle = original.resize_handles[0];
        let y = u32::from(handle.y) + 8;
        let send = |app: &mut App, action: &str, y| {
            Controller::input(
                app,
                Input::Pointer {
                    action: action.into(),
                    button: 0,
                    x: 50,
                    y: 0,
                    pixel: Some([500, y]),
                    modifiers: 0,
                },
            )
        };
        send(&mut app, "down", y);
        assert!(app.layout.preview_resize.is_some());
        assert!(app.graphical.as_ref().unwrap().drag.is_none());
        send(&mut app, "drag", y - 64);
        Controller::scene(&mut app, v);
        let enlarged = app.layout.last.clone().unwrap();
        assert_eq!(
            enlarged.rect_of(ModuleId::Preview).height,
            before.rect_of(ModuleId::Preview).height + 4
        );
        assert_eq!(
            enlarged.rect_of(ModuleId::Preview).bottom(),
            before.rect_of(ModuleId::Preview).bottom()
        );
        send(&mut app, "drag", y - 64);
        Controller::scene(&mut app, v);
        assert_eq!(
            enlarged,
            app.layout.last.clone().unwrap(),
            "redraw must not move the drag origin"
        );
        send(&mut app, "up", y - 64);
        assert!(app.layout.preview_resize.is_none());
        app.layout.focus_set(ModuleId::Preview);
        Controller::scene(&mut app, v);
        assert_eq!(enlarged, app.layout.last.clone().unwrap());
        app.layout.focus_set(ModuleId::Stack);
        let scene = Controller::scene(&mut app, v);
        let y = u32::from(scene.resize_handles[0].y) + 8;
        send(&mut app, "down", y);
        send(&mut app, "drag", 799);
        Controller::scene(&mut app, v);
        assert!(
            app.layout
                .last
                .as_ref()
                .unwrap()
                .rect_of(ModuleId::Preview)
                .height
                >= 8
        );
        Controller::input(&mut app, Input::CancelPointer);
        assert!(app.layout.preview_resize.is_none());
        assert!(app.bars.held().is_none());
        assert!(!app.dnd.drag_active);
        assert!(app.core.state().queue.is_empty());
    }

    #[test]
    fn legacy_relay_pointer_keeps_logical_coordinates_without_pixel_layout() {
        let cfg = Config::default();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let mut app = App::new(
            core,
            cfg,
            fake.home().join("config.toml"),
            None,
            Graphics::disabled(),
        );
        app.enable_graphical();
        let viewport = Viewport::default();
        Controller::scene(&mut app, viewport);
        let preview = app.layout.last.as_ref().unwrap().rect_of(ModuleId::Preview);
        for (action, y) in [
            ("down", preview.y),
            ("drag", preview.y - 3),
            ("up", preview.y - 3),
        ] {
            Controller::input(
                &mut app,
                Input::Pointer {
                    action: action.into(),
                    button: 0,
                    x: preview.x + 10,
                    y,
                    pixel: None,
                    modifiers: 0,
                },
            );
            Controller::scene(&mut app, viewport);
        }
        assert_eq!(
            app.layout
                .last
                .as_ref()
                .unwrap()
                .rect_of(ModuleId::Preview)
                .height,
            preview.height + 3
        );
        assert!(app.layout.preview_resize.is_none());
        assert!(app.graphical.as_ref().unwrap().drag.is_none());
    }

    #[test]
    fn wide_native_preview_row_can_be_dragged_smaller_and_larger() {
        let cfg = Config::default();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let mut app = App::new(
            core,
            cfg,
            fake.home().join("config.toml"),
            None,
            Graphics::disabled(),
        );
        app.enable_graphical();
        app.graphical.as_mut().unwrap().pixel_layout = true;
        let viewport = Viewport {
            columns: 160,
            rows: 60,
            width: 1600,
            height: 960,
            ..Viewport::default()
        };
        let initial = Controller::scene(&mut app, viewport);
        let before = app.layout.last.clone().unwrap();
        let preview = before.rect_of(ModuleId::Preview);
        assert!(before.rect_of(ModuleId::Operations).is_empty());
        let handle = initial.resize_handles[0];
        let origin = u32::from(handle.y) + 8;
        for (action, y) in [("down", origin), ("drag", origin + 64), ("up", origin + 64)] {
            Controller::input(
                &mut app,
                Input::Pointer {
                    action: action.into(),
                    button: 0,
                    x: 40,
                    y: 0,
                    pixel: Some([400, y]),
                    modifiers: 0,
                },
            );
            Controller::scene(&mut app, viewport);
        }
        let smaller = app.layout.last.as_ref().unwrap().rect_of(ModuleId::Preview);
        assert_eq!(smaller.height, preview.height - 4);
        assert_eq!(app.layout.focus(), ModuleId::Stack);
        assert!(app.layout.preview_resize.is_none());
        let scene = Controller::scene(&mut app, viewport);
        let handle = scene.resize_handles[0];
        let origin = u32::from(handle.y) + 8;
        for (action, y) in [("down", origin), ("drag", origin - 64), ("up", origin - 64)] {
            Controller::input(
                &mut app,
                Input::Pointer {
                    action: action.into(),
                    button: 0,
                    x: 40,
                    y: 0,
                    pixel: Some([400, y]),
                    modifiers: 0,
                },
            );
            Controller::scene(&mut app, viewport);
        }
        assert_eq!(
            app.layout
                .last
                .as_ref()
                .unwrap()
                .rect_of(ModuleId::Preview)
                .height,
            preview.height
        );
        assert!(app.graphical.as_ref().unwrap().drag.is_none());
    }

    #[test]
    fn native_tree_rows_are_compact_and_branches_connect_at_row_edges() {
        use starcore::native_surface::Primitive;
        let theme = crate::ui::theme::tests_support::theme("terminal");
        let rows = vec![
            "│   ├── one".into(),
            "│   └── two".into(),
            "└── three".into(),
        ];
        let (surface, scroll, visible) = native_tree_surface(&rows, 0, (300, 34), (8, 18), &theme);
        surface.validate().unwrap();
        assert_eq!((scroll, visible), (0, 2));
        let stems: Vec<_> = surface
            .nodes
            .iter()
            .filter_map(|n| match n {
                Primitive::Fill { rect, .. } if rect.x == 4 => Some(*rect),
                _ => None,
            })
            .collect();
        assert_eq!(stems[0].y + stems[0].height, stems[1].y);
        assert_eq!(stems[0].height, 16);
        let (surface, scroll, _) =
            native_tree_surface(&rows, usize::MAX, (300, 34), (8, 18), &theme);
        assert_eq!(scroll, 1);
        assert!(surface
            .nodes
            .iter()
            .any(|n| matches!(n, Primitive::Text { text, .. } if text == "three")));
    }

    #[test]
    fn movie_without_artwork_keeps_decoded_frame_on_preview_only_viewers() {
        let mut cfg = Config::default();
        cfg.ui.theme = "playtronics".into();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let mut app = App::new(core, cfg, fake.home().join("config.toml"), None, Graphics::disabled());
        fake.pump();
        app.refresh();
        app.enable_graphical();
        let state = app.graphical.as_mut().unwrap();
        state.pixel_layout = true;
        state.list_pages = true;
        state.video_capable = false;
        let pixels = Arc::new(RgbaImage::from_pixel(160, 90, starcore::image::Rgba([7, 230, 9, 255])));
        let mut metadata = crate::fold::preview::model::Document::new("Movie details");
        metadata.field("Title", "Local recording");
        metadata.notice = Some("Enter to play in Preview".into());
        let metadata = Arc::new(metadata);
        app.view.preview = Some(Arc::new(Preview::Video {
            metadata: Arc::clone(&metadata),
            path: fake.home().join("recording.mp4"),
            extension: None,
            poster: starcore::media::Poster {
                pixels: Arc::clone(&pixels), duration: 3., width: 320, height: 180, audio: false,
            },
        }));
        let Some(Preview::Document(card)) = app.movie_details_preview() else { panic!() };
        assert!(Arc::ptr_eq(card.image.as_ref().unwrap(), &pixels));
        assert_eq!(card.notice.as_deref(), Some("Playback unavailable in this viewer"));
        assert!(metadata.image.is_none());
        assert!(app.video_words().is_none());
        let viewport = Viewport { columns: 142, rows: 106, width: 1425, height: 2124, generation: 1 };
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let scene = Controller::scene(&mut app, viewport);
            if scene.components.iter().any(|c| matches!(c, Component::Image { png: Some(_), .. })) {
                break;
            }
            assert!(Instant::now() < deadline, "missing poster asset");
            std::thread::sleep(Duration::from_millis(5));
        }
        app.graphical.as_mut().unwrap().video_capable = true;
        let Some(Preview::Document(card)) = app.movie_details_preview() else { panic!() };
        assert_eq!(card.notice.as_deref(), Some("Enter to play in Preview"));
    }

    #[test]
    fn movie_details_are_replaced_by_playback_without_changing_preview_height() {
        let mut cfg = Config::default();
        cfg.ui.theme = "playtronics".into();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let mut app = App::new(
            core,
            cfg,
            fake.home().join("config.toml"),
            None,
            Graphics::disabled(),
        );
        fake.pump();
        app.refresh();
        app.enable_graphical();
        let state = app.graphical.as_mut().unwrap();
        state.cell_mode = true;
        state.video_capable = true;
        let path = fake.home().join("movie.mkv");
        let mut metadata = crate::fold::preview::model::Document::new("Movie details");
        metadata.field("Title", "Private Resort (1985)");
        metadata.field("Year", "1985");
        metadata.field("Cast", "Rob Morrow, Johnny Depp");
        metadata.image = Some(Arc::new(RgbaImage::from_pixel(
            40,
            60,
            starcore::image::Rgba([10, 20, 30, 255]),
        )));
        metadata.field("IMDb", "https://www.imdb.com/title/tt0089839/");
        metadata.notice = Some("Enter to play in Preview".into());
        app.view.cursor_path = Some(path.clone());
        app.view.preview = Some(Arc::new(Preview::Video {
            metadata: Arc::new(metadata),
            path: path.clone(),
            extension: None,
            poster: starcore::media::Poster {
                pixels: Arc::new(RgbaImage::new(32, 24)),
                duration: 60.,
                width: 1920,
                height: 1080,
                audio: true,
            },
        }));
        app.layout.preview_open = true;
        for cell_mode in [true, false] {
            app.graphical.as_mut().unwrap().cell_mode = cell_mode;
            let scene = Controller::scene(&mut app, Viewport::default());
            let text = scene
                .spans
                .iter()
                .map(|s| s.text.as_str())
                .collect::<String>();
            for detail in [
                "Private Resort",
                "1985",
                "Johnny Depp",
                "imdb.com/title/tt0089839",
            ] {
                assert!(
                    text.contains(detail),
                    "Poster suppressed {detail} in cell_mode={cell_mode}: {text}"
                );
            }
            for component in &scene.components {
                if let Component::Image { rect, .. } = component {
                    assert!(rect.width <= 64, "Poster covers the movie details");
                }
            }
        }
        assert_eq!(app.movie_loading_stage(), None);
        let height = app.layout.native_preview_rows;
        app.activate_video_entry(path);
        app.tick_video();
        assert!(app.movie_details_preview().is_none());
        assert!(app.graphical.as_ref().unwrap().video.is_some());
        let scene = Controller::scene(&mut app, Viewport::default());
        assert!(scene
            .components
            .iter()
            .any(|c| matches!(c, Component::Image { .. })));
        assert_eq!(app.layout.native_preview_rows, height);
        let state = app.graphical.as_mut().unwrap();
        state.pixel_layout = true;
        state.skin_mode = true;
        state.surface_mode = true;
        let v = Viewport { columns: 147, rows: 68, width: 1471, height: 1360, generation: 2 };
        for studio in [false, true] {
            app.layout.studio = studio;
            let scene = Controller::scene(&mut app, v);
            assert_eq!(app.layout.last.as_ref().unwrap().studio, studio);
            let mut details = false;
            let mut movie = false;
            for component in &scene.components {
                match component {
                    Component::Surface { surface, .. } => {
                        surface.validate().unwrap();
                        details |= surface.nodes.iter().any(|n| matches!(n,
                            starcore::native_surface::Primitive::Text { text, .. } if text == "Media details"));
                    }
                    Component::Image { zoom, .. } => {
                        movie = true;
                        assert!(*zoom >= 100 && (studio || *zoom > 100));
                    }
                    _ => {}
                }
            }
            assert!(movie);
            assert_eq!(details, studio);
            if !studio {
                let picture = |scene: &Scene| scene.components.iter().find_map(|c| match c {
                    Component::Image { rect, zoom, .. } => Some((*rect, *zoom)),
                    _ => None,
                }).unwrap();
                app.graphical.as_mut().unwrap().video_overlay_visible = false;
                let hidden = Controller::scene(&mut app, v);
                app.reveal_video_controls();
                let shown = Controller::scene(&mut app, v);
                assert_eq!(picture(&hidden), picture(&shown));
                let timeline = app.graphical.as_ref().unwrap().video_timeline.unwrap();
                let overlay = shown.placements.iter().find(|p| p.overlay.is_some()
                    && p.source.y + 1 == timeline.y).unwrap();
                assert!(overlay.project(&shown).components.iter().any(|c|
                    matches!(c, Component::Surface { .. })));
                assert!(hidden.placements.iter().all(|p| p.overlay.is_none()));
            }
        }
    }

    #[test]
    fn movie_loading_stops_on_extension_failure_and_can_be_retried() {
        let cfg = Config::default();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let mut app = App::new(
            core,
            cfg,
            fake.home().join("config.toml"),
            None,
            Graphics::disabled(),
        );
        app.enable_graphical();
        app.graphical.as_mut().unwrap().video_capable = true;
        let path = fake.home().join("movie.mkv");
        let mut loading = crate::fold::preview::model::Document::new("Loading preview…");
        loading.notice = Some("Loading…".into());
        fake.state_mut().preview = Some((path.clone(), Arc::new(Preview::Document(loading))));
        app.view.cursor_path = Some(path.clone());
        app.activate_video_entry(path.clone());
        assert_eq!(app.movie_loading_stage(), Some("Loading movie…"));
        app.tick_video();
        assert!(app.graphical.as_ref().unwrap().video_pending.is_some());
        assert!(app.note.is_none());
        let mut document = crate::fold::preview::model::Document::new("Video");
        document.notice = Some("Preview extension unavailable: Preview timed out".into());
        let preview = Arc::new(Preview::Document(document));
        fake.state_mut().preview = Some((path.clone(), preview.clone()));
        app.view.cursor_path = Some(path.clone());
        app.view.preview = Some(preview);
        app.activate_video_entry(path.clone());
        assert_eq!(app.movie_loading_stage(), None);
        app.tick_video();
        assert!(app.graphical.as_ref().unwrap().video_pending.is_none());
        assert!(app.note.as_ref().unwrap().0.contains("Preview timed out"));
        assert!(app.graphical.as_ref().unwrap().video.is_none());
        fake.state_mut().preview = None;
        app.view.preview = None;
        app.activate_video_entry(path);
        assert_eq!(app.movie_loading_stage(), Some("Loading movie…"));
        assert!(app.graphical.as_ref().unwrap().video_pending.is_some());
    }

    #[test]
    fn movie_loading_indicator_covers_open_decode_buffering_and_errors() {
        let cfg = Config::default();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let mut app = App::new(
            core,
            cfg,
            fake.home().join("config.toml"),
            None,
            Graphics::disabled(),
        );
        fake.pump();
        app.refresh();
        app.enable_graphical();
        app.layout.preview_open = true;
        app.graphical.as_mut().unwrap().cell_mode = true;
        let path = fake.home().join("movie.mkv");
        app.last_preview_for = Some(path.clone());
        app.view.preview = None;
        assert_eq!(app.movie_loading_stage(), Some("Loading movie…"));
        let area = Rect::new(0, 0, 80, 16);
        let mut buffer = Buffer::empty(area);
        app.animation_started = Instant::now();
        app.draw_movie_loading(area, &mut buffer);
        assert!(buffer
            .content
            .iter()
            .map(|c| c.symbol())
            .collect::<String>()
            .contains("Loading movie…"));
        app.animation_started = Instant::now() - Duration::from_millis(240);
        let mut animated = Buffer::empty(area);
        app.draw_movie_loading(area, &mut animated);
        assert_ne!(
            buffer, animated,
            "The loader must animate while storage has not replied"
        );
        // A sleeping drive leaves the worker's loading document in place.
        // Paint and animate before that worker has returned any file data.
        app.view.preview = Some(Arc::new(Preview::Document(
            crate::fold::preview::model::Document::new("Loading preview…"),
        )));
        assert_eq!(app.movie_loading_stage(), Some("Loading movie…"));
        for cells in [false, true] {
            app.graphical.as_mut().unwrap().cell_mode = cells;
            app.graphical.as_mut().unwrap().pixel_layout = !cells;
            let scene = Controller::scene(&mut app, Viewport::default());
            if cells {
                assert!(scene
                    .spans
                    .iter()
                    .any(|span| span.text.contains("Loading movie…")));
            } else {
                assert!(scene.components.iter().any(|component| matches!(component,
                    Component::Surface { surface, .. } if surface.nodes.iter().any(|node| matches!(node,
                        starcore::native_surface::Primitive::Text { text, .. }
                        if text.contains("Loading movie…")
                    ))
                )));
                for component in &scene.components {
                    if let Component::Surface { surface, .. } = component {
                        surface.validate().unwrap();
                    }
                }
            }
            assert!(!scene
                .components
                .iter()
                .any(|component| matches!(component, Component::Image { .. })));
        }
        app.graphical.as_mut().unwrap().video_pending = Some(path.clone());
        app.view.preview = Some(Arc::new(Preview::Error("Old file's error".into())));
        assert_eq!(
            app.movie_loading_stage(),
            Some("Loading movie…"),
            "A stale error must not hide a new open"
        );
        app.graphical.as_mut().unwrap().video_pending = None;
        app.view.preview = Some(Arc::new(Preview::Video {
            metadata: std::sync::Arc::new(crate::fold::preview::model::Document::new(
                "Movie details",
            )),
            extension: None,
            path: path.clone(),
            poster: starcore::media::Poster {
                pixels: Arc::new(RgbaImage::new(32, 24)),
                duration: 60.,
                width: 1920,
                height: 1080,
                audio: true,
            },
        }));
        assert_eq!(app.movie_loading_stage(), None);
        app.graphical.as_mut().unwrap().video = Some(
            starcore::terminal_graphics::media::Host::new(path, "video-test".into(), 17, true),
        );
        assert_eq!(app.movie_loading_stage(), Some("Starting playback…"));
        {
            let state = app.graphical.as_mut().unwrap();
            state.video.as_mut().unwrap().buffering = false;
            state.video_pending = Some(fake.home().join("next-movie.mkv"));
        }
        assert_eq!(app.movie_loading_stage(), Some("Loading movie…"));
        let opening_next = Controller::scene(&mut app, Viewport::default());
        assert!(
            !opening_next
                .components
                .iter()
                .any(|component| matches!(component, Component::Image { .. })),
            "An old live movie must not cover the new file's loading indicator"
        );
        app.graphical.as_mut().unwrap().video_pending = None;
        {
            let video = app.graphical.as_mut().unwrap().video.as_mut().unwrap();
            video.buffering = true;
            video.position = 12.;
        }
        assert_eq!(app.movie_loading_stage(), Some("Buffering movie…"));
        {
            let video = app.graphical.as_mut().unwrap().video.as_mut().unwrap();
            video.buffering = false;
        }
        assert_eq!(app.movie_loading_stage(), None);
        {
            let video = app.graphical.as_mut().unwrap().video.as_mut().unwrap();
            video.buffering = true;
            video.finished = true;
        }
        assert_eq!(app.movie_loading_stage(), None);
        app.graphical.as_mut().unwrap().video = None;
        app.view.preview = Some(Arc::new(Preview::Error("Cannot open movie".into())));
        assert_eq!(app.movie_loading_stage(), None);
    }

    #[test]
    fn cell_movie_scene_does_not_bake_a_second_poster_into_its_spans() {
        let cfg = Config::default();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let mut app = App::new(
            core,
            cfg,
            fake.home().join("config.toml"),
            None,
            Graphics::disabled(),
        );
        fake.pump();
        app.refresh();
        app.enable_graphical();
        app.graphical.as_mut().unwrap().cell_mode = true;
        app.view.preview = Some(Arc::new(Preview::Video {
            metadata: std::sync::Arc::new(crate::fold::preview::model::Document::new(
                "Movie details",
            )),
            extension: None,
            path: fake.home().join("movie.mkv"),
            poster: starcore::media::Poster {
                pixels: Arc::new(RgbaImage::from_pixel(
                    32,
                    24,
                    starcore::image::Rgba([255, 0, 255, 255]),
                )),
                duration: 60.,
                width: 1920,
                height: 1080,
                audio: true,
            },
        }));
        app.layout.preview_open = true;
        let viewport = Viewport {
            columns: 100,
            rows: 40,
            width: 1000,
            height: 800,
            ..Viewport::default()
        };
        let scene = Controller::scene(&mut app, viewport);
        let rect = app.layout.last.as_ref().unwrap().rect_of(ModuleId::Preview);
        assert!(rect.height > 4);
        assert!(
            !scene
                .spans
                .iter()
                .any(|span| rect.contains((span.x, span.y).into())
                    && span.text.chars().any(|c| matches!(c, '▀' | '▄'))),
            "Cell preview painted a half-block poster behind the frontend image"
        );
        assert!(!scene.spans.iter().any(|span| rect.contains((span.x, span.y).into())
            && span.text.contains("video ·")),
            "The legacy movie caption must not leak past the graphical transport");
    }

    #[test]
    fn movie_letterbox_has_equal_gaps_above_and_below() {
        use starcore::native_surface::PixelRect;
        use starcore::terminal_graphics::placement::{PanelPadding, Placement};
        let _padding = starcore::chrome::frame::padding_scope(true);
        for rows in [12, 24, 40] {
            let area = Rect::new(0, 0, 160, rows);
            let mut p = Placement::new(area.into(), PixelRect::new(0, 0, 1600, rows * 20));
            p.padding = Some(PanelPadding { inset: 12, gap: 8 });
            balance_video_padding(&mut p);
            let picture = video_image_body(area, true);
            let body = video_body(area, true);
            let top_inset = p.row_edge(1);
            let bottom_inset = f32::from(p.target.height) - p.row_edge(body.bottom());
            assert!(
                (top_inset - bottom_inset).abs() < 0.001,
                "title/control border insets differ: {top_inset}/{bottom_inset}"
            );
            let details_row = body.bottom() - 4;
            let above = p.row_edge(picture.y) - p.row_edge(2);
            let below = p.row_edge(details_row) - p.row_edge(picture.bottom());
            assert!(
                (above - below).abs() <= 1.,
                "unequal movie padding: {above}/{below}"
            );
        }
    }

    #[test]
    fn native_video_body_uses_panel_content_without_a_blank_metadata_row() {
        let _padding = starcore::chrome::frame::padding_scope(true);
        let area = Rect::new(0, 0, 160, 40);
        let native = video_body(area, true);
        let legacy = video_body(area, false);
        assert_eq!(native.y, panels::preview::body(area).y);
        assert_eq!(native.height, panels::preview::body(area).height + 1);
        assert_eq!(legacy, panels::preview::content_rect(area));
        assert_eq!(native.y + 1, legacy.y);
        assert_eq!(native.bottom(), legacy.bottom() + 1);
    }

    #[test]
    fn preview_close_uses_amp_header_inset_and_only_the_painted_target_closes() {
        for (columns, rows, width, height) in [
            (160, 50, 1600, 1000),
            (120, 40, 2400, 1400),
            (80, 36, 801, 451),
        ] {
            let cfg = Config::default();
            let (core, fake) = crate::ui::fake::handle(cfg.core());
            let mut app = App::new(
                core,
                cfg,
                fake.home().join("config.toml"),
                None,
                Graphics::disabled(),
            );
            app.enable_graphical();
            app.graphical.as_mut().unwrap().pixel_layout = true;
            app.graphical.as_mut().unwrap().skin_mode = true;
            app.layout.preview_open = true;
            let v = Viewport {
                columns,
                rows,
                width,
                height,
                generation: 1,
            };
            let scene = Controller::scene(&mut app, v);
            let preview = app.layout.last.as_ref().unwrap().rect_of(ModuleId::Preview);
            let placement = scene
                .placements
                .iter()
                .find(|p| p.source == preview.into())
                .unwrap();
            let close = app
                .graphical
                .as_ref()
                .unwrap()
                .preview_close
                .expect("painted close target");
            assert_eq!(
                close.x + close.width,
                placement.target.x + placement.target.width - 10
            );
            assert_eq!(close.y, placement.target.y + 7);
            assert_eq!((close.width, close.height), (30, 24));
            let old = starcore::chrome::header::slots(preview, &app.panel_words(ModuleId::Preview))
                .into_iter()
                .find(|(w, _)| *w == panels::Word::Close)
                .unwrap()
                .1;
            let old_x = placement.target.x
                + ((u32::from(old.x + old.width / 2 - preview.x)
                    * u32::from(placement.target.width))
                    / u32::from(preview.width)) as u16;
            let old_y = placement.target.y + placement.row_edge(old.y - preview.y).round() as u16;
            for (px, py, open) in [
                (old_x, old_y + 2, true),
                (close.x + close.width / 2, close.y + close.height / 2, false),
            ] {
                Controller::input(
                    &mut app,
                    Input::Pointer {
                        action: "down".into(),
                        button: 0,
                        x: 0,
                        y: 0,
                        pixel: Some([px.into(), py.into()]),
                        modifiers: 0,
                    },
                );
                assert_eq!(app.layout.preview_open, open);
            }
        }
    }

    #[test]
    fn native_header_clips_shaped_long_titles_before_the_controls() {
        use starcore::native_surface::Primitive;
        let _padding = starcore::chrome::frame::padding_scope(true);
        let theme = crate::ui::theme::tests_support::theme("terminal");
        let title = format!("Preview · {}.mkv", "Very long movie title 界 ".repeat(20));
        for width in [60, 100, 160] {
            let words = panels::words(ModuleId::Preview);
            let Component::Surface { surface, .. } = native_header(
                Rect::new(0, 0, width, 30),
                &title,
                &words,
                &theme,
                (8, 18),
                false,
                0,
            ) else {
                unreachable!()
            };
            surface.validate().unwrap();
            let Primitive::Text {
                rect, text, mono, ..
            } = &surface.nodes[0]
            else {
                unreachable!()
            };
            assert!(*mono);
            assert_eq!(text, &title);
            assert!(rect.width > 0);
            assert!(surface
                .nodes
                .iter()
                .skip(1)
                .all(|node| node.rect().x >= rect.x + rect.width));
        }
    }

    #[test]
    fn graphical_headers_shape_amp_labels_inside_their_full_hit_targets() {
        use starcore::chrome::header::{self, Word as _};
        use starcore::native_surface::Primitive;
        let _padding = starcore::chrome::frame::padding_scope(true);
        let rect = Rect::new(0, 0, 100, 20);
        let words: Vec<_> = panels::words(ModuleId::Stack)
            .into_iter()
            .filter(|w| *w != panels::Word::Back)
            .collect();
        for name in ["terminal", "catppuccin-latte"] {
            let theme = crate::ui::theme::tests_support::theme(name);
            let Component::Surface { surface, .. } =
                native_header(rect, "Files", &words, &theme, (8, 18), true, 0)
            else {
                unreachable!()
            };
            surface.validate().unwrap();
            for (word, slot) in header::slots(rect, &words) {
                let label = surface
                    .nodes
                    .iter()
                    .find(
                        |node| matches!(node, Primitive::Text { text, .. } if text.as_str() == word.word().as_ref()),
                    )
                    .expect("full header label");
                let Primitive::Text {
                    rect: label,
                    size,
                    mono,
                    ..
                } = label
                else {
                    unreachable!()
                };
                assert_eq!((label.x, label.width), ((slot.x - 1) * 8, slot.width * 8));
                assert_eq!(*size, NAV_TEXT);
                assert!(*mono);
                if let Some((key, offset)) = word.mnemonic() {
                    let highlight = surface.nodes.iter().find(|node| matches!(node,
                        Primitive::Text { text, bold: true, size: NAV_TEXT, .. }
                        if text.trim() == key.to_string()
                            && text.chars().position(|c| c == key) == Some(usize::from(offset))
                    )).expect("native header mnemonic highlight");
                    assert_eq!(highlight.rect(), *label);
                }
                for x in slot.x..slot.right() {
                    assert_eq!(header::hit(rect, &words, x, slot.y), Some(word));
                }
            }
            let Component::Surface {
                surface: inactive, ..
            } = native_header(rect, "Files", &words, &theme, (8, 18), false, 0)
            else {
                unreachable!()
            };
            assert_eq!(inactive.hits, surface.hits);
            assert!(!inactive.nodes.iter().any(|node| matches!(
                node,
                Primitive::Text {
                    text,
                    bold: true,
                    size: NAV_TEXT,
                    ..
                } if text != "Files"
            )));
        }
    }

    #[test]
    fn desk_strip_words_are_toolbar_buttons_hit_by_their_pixels() {
        let cfg = Config::default();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let mut app = App::new(
            core,
            cfg,
            fake.home().join("config.toml"),
            None,
            Graphics::disabled(),
        );
        app.theme = crate::ui::theme::tests_support::theme("os2-warp");
        app.enable_graphical();
        app.graphical.as_mut().unwrap().pixel_layout = true;
        app.graphical.as_mut().unwrap().skin_mode = true;
        app.layout.preview_open = true;
        app.view.preview = Some(Arc::new(Preview::Document(
            crate::fold::preview::model::Document::new("Comic book"),
        )));
        let viewport = Viewport {
            columns: 160,
            rows: 60,
            width: 1600,
            height: 1200,
            generation: 1,
        };
        Controller::scene(&mut app, viewport);
        let state = app.graphical.as_ref().unwrap();
        let mut buttons = state.strip_words.clone();
        buttons.sort_by_key(|(r, _)| r.x);
        let words: Vec<_> = buttons.iter().map(|(_, w)| *w).collect();
        assert_eq!(
            words,
            panels::comic_words()
                .into_iter()
                .filter(|w| *w != panels::Word::Close)
                .collect::<Vec<_>>()
        );
        for pair in buttons.windows(2) {
            let (a, b) = (pair[0].0, pair[1].0);
            assert_eq!(b.x, a.x + a.width + 6, "the toolbar's gap");
            assert_eq!((a.y, a.height), (b.y, b.height));
        }
        assert_eq!(buttons[0].0.height, 22, "the toolbar's height");
        let close = state.preview_close.expect("close");
        let last = buttons.last().unwrap().0;
        assert_eq!(close.x, last.x + last.width + 6);

        // A press lands on the button its pixels draw, and the gap between
        // two buttons is no button at all.
        let zoom = buttons[5].0;
        let centre = [
            u32::from(zoom.x + zoom.width / 2),
            u32::from(zoom.y + zoom.height / 2),
        ];
        assert!(app.native_preview_close_pointer("down", 0, 0, 0, Some(centre), 0));
        let state = app.graphical.as_ref().unwrap();
        let gap = [u32::from(zoom.x + zoom.width + 3), centre[1]];
        assert!(!state.strip_words.iter().any(|(r, _)| {
            gap[0] >= u32::from(r.x) && gap[0] < u32::from(r.x + r.width)
        }));
    }

    #[test]
    fn image_preview_zoom_buttons_keys_and_reset_are_bounded() {
        let cfg = Config::default();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let mut app = App::new(
            core,
            cfg,
            fake.home().join("config.toml"),
            None,
            Graphics::disabled(),
        );
        app.enable_graphical();
        app.view.preview = Some(Arc::new(Preview::Image {
            data: Arc::new(RgbaImage::new(2, 1)),
            width: 2,
            height: 1,
            format: "png",
        }));
        app.layout.focus_set(ModuleId::Preview);
        app.word_click(panels::Word::ZoomIn);
        assert_eq!(app.graphical.as_ref().unwrap().image_zoom, Some(125));
        app.key(KeyEvent::new(
            KeyCode::Char('-'),
            starcore::crossterm::event::KeyModifiers::NONE,
        ));
        assert_eq!(app.graphical.as_ref().unwrap().image_zoom, Some(100));
        for _ in 0..30 {
            app.word_click(panels::Word::ZoomIn);
        }
        assert_eq!(app.graphical.as_ref().unwrap().image_zoom, Some(800));
        for _ in 0..30 {
            app.word_click(panels::Word::ZoomOut);
        }
        assert_eq!(app.graphical.as_ref().unwrap().image_zoom, Some(25));
        app.key(KeyEvent::new(
            KeyCode::Char('0'),
            starcore::crossterm::event::KeyModifiers::NONE,
        ));
        assert_eq!(app.graphical.as_ref().unwrap().image_zoom, None);
        app.cfg.preview.image_scale = crate::config::Scale::Pixels;
        app.word_click(panels::Word::ZoomIn);
        assert_eq!(app.graphical.as_ref().unwrap().image_zoom, Some(200));
        assert!(app
            .panel_words(ModuleId::Preview)
            .contains(&panels::Word::ZoomReset(200)));
        app.word_click(panels::Word::ZoomReset(200));
        assert_eq!(app.graphical.as_ref().unwrap().image_zoom, None);
    }

    #[test]
    fn graphical_preview_scale_control_updates_image_policy_and_saved_setting() {
        use starcore::terminal_graphics::protocol::ImageScale;
        let cfg = Config::default();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let mut app = App::new(
            core,
            cfg,
            fake.home().join("config.toml"),
            None,
            Graphics::disabled(),
        );
        app.enable_graphical();
        let mut scene = Controller::scene(&mut app, Viewport::default());
        let regions = app.layout.last.clone().unwrap();
        let source = Arc::new(RgbaImage::new(2, 1));
        app.view.preview = Some(Arc::new(Preview::Image {
            data: source.clone(),
            width: 2,
            height: 1,
            format: "png",
        }));
        app.layout.preview_open = true;
        let state = app.graphical.as_mut().unwrap();
        state.image_source = Some(source);
        state.image = Some(("test".into(), "payload".into()));
        for expected in [ImageScale::Pixels, ImageScale::Smooth, ImageScale::One] {
            let word = app.panel_words(ModuleId::Preview)[0];
            assert!(matches!(word, panels::Word::PictureScale(_)));
            app.word_click(word);
            scene.components.clear();
            app.graphical_image(&mut scene, &regions);
            assert!(scene
                .components
                .iter()
                .any(|c| matches!(c, Component::Image { scale, .. } if *scale == expected)));
            assert!(std::fs::read_to_string(&app.cfg_path)
                .unwrap()
                .contains(app.cfg.preview.image_scale.name()));
        }
    }

    #[test]
    fn pdf_reader_fills_its_body_without_using_pixel_art_scaling() {
        use starcore::terminal_graphics::protocol::ImageScale;
        let cfg = Config::default();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let mut app = App::new(
            core,
            cfg,
            fake.home().join("config.toml"),
            None,
            Graphics::disabled(),
        );
        app.enable_graphical();
        app.layout.preview_open = true;
        let mut scene = Controller::scene(&mut app, Viewport::default());
        let regions = app.layout.last.clone().unwrap();
        let source = Arc::new(RgbaImage::new(200, 50));
        let mut document = crate::fold::preview::model::Document::new("PDF");
        document.image = Some(source.clone());
        document.extension = Some(Box::new(crate::fold::preview::extensions::Info {
            provider: "pdf".into(),
            revision: "test".into(),
            session: 10,
            sequence: 1,
            keys: vec![],
            interactive: false,
            modified: false,
            actions: vec![],
        }));
        let mut scrolled = document.clone();
        app.view.preview = Some(Arc::new(Preview::Document(document)));
        app.cfg.preview.image_scale = crate::config::Scale::One;
        let state = app.graphical.as_mut().unwrap();
        state.image_source = Some(source);
        state.image = Some(("pdf-page".into(), "payload".into()));
        state.image_document = Some(("pdf".into(), 10));
        scene.components.clear();
        app.graphical_image(&mut scene, &regions);
        let body = panels::preview::body(regions.rect_of(ModuleId::Preview));
        assert!(scene.components.iter().any(|component| matches!(component,
            Component::Image { rect, scale: ImageScale::Smooth, .. }
            if rect.x == body.x && rect.y == body.y && rect.width == body.width
                && rect.height == body.height.saturating_sub(1))));
        assert_eq!(app.cfg.preview.image_scale, crate::config::Scale::One);
        scrolled.image = Some(Arc::new(RgbaImage::new(1800, 50)));
        app.view.preview = Some(Arc::new(Preview::Document(scrolled.clone())));
        scene.components.clear();
        app.graphical_image(&mut scene, &regions);
        assert!(
            scene.components.iter().any(|component| matches!(component,
            Component::Image { id, .. } if id == "pdf-page")),
            "scrolling must retain the ready page"
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        while app
            .graphical
            .as_ref()
            .unwrap()
            .image
            .as_ref()
            .is_some_and(|(id, _)| id == "pdf-page")
        {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
            scene.components.clear();
            app.graphical_image(&mut scene, &regions);
        }
        let state = app.graphical.as_ref().unwrap();
        let png = &state.image.as_ref().unwrap().1;
        use base64::Engine as _;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(png)
            .unwrap();
        assert_eq!(
            starcore::image::load_from_memory(&bytes).unwrap().width(),
            1800
        );
        // Text mode keeps the PDF session but has no replacement raster.
        let mut text = scrolled.clone();
        text.image = None;
        app.view.preview = Some(Arc::new(Preview::Document(text)));
        scene.components.clear();
        app.graphical_image(&mut scene, &regions);
        assert!(app.graphical.as_ref().unwrap().image.is_none());
        assert!(!scene
            .components
            .iter()
            .any(|component| matches!(component, Component::Image { .. })));

        // Restore the previous raster before testing the session boundary.
        app.graphical.as_mut().unwrap().image = Some(("pdf-page".into(), "payload".into()));
        scrolled.extension.as_mut().unwrap().session = 11;
        scrolled.image = Some(Arc::new(RgbaImage::new(1800, 50)));
        app.view.preview = Some(Arc::new(Preview::Document(scrolled)));
        scene.components.clear();
        app.graphical_image(&mut scene, &regions);
        assert!(
            !scene
                .components
                .iter()
                .any(|component| matches!(component, Component::Image { .. })),
            "a different document must never retain the old page"
        );

        // A metadata-only preview must remove the raster as well as its
        // pending identity, so an older worker reply cannot restore it.
        app.graphical.as_mut().unwrap().image = Some(("old-page".into(), "payload".into()));
        app.view.preview = Some(Arc::new(Preview::Document(
            crate::fold::preview::model::Document::new("File metadata"),
        )));
        scene.components.clear();
        app.graphical_image(&mut scene, &regions);
        assert!(!scene
            .components
            .iter()
            .any(|component| matches!(component, Component::Image { .. })));
        let state = app.graphical.as_ref().unwrap();
        assert!(state.image.is_none());
        assert!(state.image_source.is_none());
        assert!(state.image_id.is_none());
    }

    #[test]
    fn completed_graphical_thumbnail_wakes_an_idle_scene() {
        let cfg = Config::default();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let mut app = App::new(
            core,
            cfg,
            fake.home().join("config.toml"),
            None,
            Graphics::disabled(),
        );
        app.enable_graphical();
        Controller::scene(&mut app, Viewport::default());
        let idle = Controller::frame_interval(&app);
        assert!(idle > Duration::ZERO);
        let worker = starcore::terminal_graphics::assets::Thumbnailer::default();
        worker.request("ready".into(), Arc::new(RgbaImage::new(8, 8)));
        let deadline = Instant::now() + Duration::from_secs(5);
        while worker.output.is_empty() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        app.graphical.as_mut().unwrap().thumbnail = Some(worker);
        assert_eq!(Controller::frame_interval(&app), Duration::ZERO);
        app.layout.preview_open = false;
        assert_eq!(Controller::frame_interval(&app), idle);
        app.layout.preview_open = true;
        let state = app.graphical.as_mut().unwrap();
        state.thumbnail.as_ref().unwrap().output.try_recv().unwrap();
        assert_eq!(Controller::frame_interval(&app), idle);
    }

    #[test]
    fn graphical_drag_preserves_marks_scroll_ownership_and_copy_identity() {
        for pixels in [false, true] {
            for fast in [false, true] {
                for desktop in [false, true] {
                    graphical_drag_fixture(pixels, fast, desktop);
                }
            }
        }
    }
    fn graphical_drag_fixture(pixel_layout: bool, fast: bool, desktop: bool) {
        let cfg = Config::default();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let source = fake.home().join("source");
        let destination = fake.home().join("destination");
        std::fs::create_dir(&source).unwrap();
        std::fs::create_dir(&destination).unwrap();
        for i in 0..60 {
            std::fs::write(
                source.join(format!("source-{i:02}")),
                format!("payload {i}"),
            )
            .unwrap();
            std::fs::write(destination.join(format!("filler-{i:02}")), b"filler").unwrap();
        }
        let mut app = App::new(
            core,
            cfg,
            fake.home().join("config.toml"),
            None,
            Graphics::disabled(),
        );
        app.enable_graphical();
        app.graphical.as_mut().unwrap().pixel_layout = pixel_layout;
        app.core.send(Command::RestoreCommander {
            dirs: [source.clone(), destination.clone()],
            active: 0,
            enabled: true,
        });
        fake.pump();
        app.tick();
        let viewport = Viewport {
            columns: if pixel_layout && desktop { 160 } else { 100 },
            rows: if pixel_layout && desktop { 60 } else { 40 },
            width: if pixel_layout && desktop { 1600 } else { 1200 },
            height: if pixel_layout && desktop { 1200 } else { 800 },
            ..Viewport::default()
        };
        let scene = Controller::scene(&mut app, viewport);
        let row = scene
            .components
            .iter()
            .find_map(|c| match c {
                Component::ListRow { rect, label, .. } if label == "source-00" => Some(*rect),
                _ => None,
            })
            .unwrap();
        let pointer = |app: &mut App, action: &str, x, y| {
            let (x, y) = physical_cell(app, x, y);
            Controller::input(
                app,
                Input::Pointer {
                    pixel: None,
                    action: action.into(),
                    button: 0,
                    x,
                    y,
                    modifiers: 0,
                },
            )
        };
        pointer(&mut app, "down", row.x + 4, row.y);
        pointer(&mut app, "up", row.x + 4, row.y);
        // Mark advances to the next row in the established file-manager UI.
        for code in ["char: ", "char: "] {
            Controller::input(
                &mut app,
                Input::Key {
                    code: code.into(),
                    modifiers: 0,
                },
            );
            fake.pump();
            app.tick();
        }
        let scene = Controller::scene(&mut app, viewport);
        let source_track = app.bars.track_of(Bar::Commander(0)).unwrap();
        let target_track = app.bars.track_of(Bar::Commander(1)).unwrap();
        for track in [source_track, target_track] {
            assert!(scene.components.iter().any(|component| matches!(component,
                Component::Scrollbar { rect, thumb } if *rect == track.into()
                    && thumb.y >= rect.y && thumb.y + thumb.height <= rect.y + rect.height)));
        }
        let source_key = app.panes[0].key;
        let target_key = app.panes[1].key;
        let source_scroll = app.scroll.get(&source_key).copied().unwrap_or(0);
        let target_scroll = app.scroll.get(&target_key).copied().unwrap_or(0);

        // Grabbing the bar must never capture file sources, even across panes.
        pointer(&mut app, "down", source_track.x, source_track.y);
        assert_eq!(app.bars.held(), Some(Bar::Commander(0)));
        assert!(app.graphical.as_ref().unwrap().drag.is_none());
        if pixel_layout {
            Controller::scene(
                &mut app,
                Viewport {
                    width: viewport.width + 1,
                    generation: 2,
                    ..viewport
                },
            );
            assert!(app.bars.held().is_none());
            assert!(app.graphical.as_ref().unwrap().pointer_capture.is_none());
            Controller::scene(&mut app, viewport);
            pointer(&mut app, "down", source_track.x, source_track.y);
            assert_eq!(app.bars.held(), Some(Bar::Commander(0)));
        }
        pointer(
            &mut app,
            "drag",
            target_track.x - 4,
            target_track.bottom() - 1,
        );
        assert!(!app.dnd.drag_active);
        pointer(
            &mut app,
            "up",
            target_track.x - 4,
            target_track.bottom() - 1,
        );
        Controller::input(
            &mut app,
            Input::Key {
                code: "home".into(),
                modifiers: 0,
            },
        );
        fake.pump();
        app.tick();
        Controller::scene(&mut app, viewport);

        pointer(&mut app, "down", row.x + 4, row.y);
        pointer(
            &mut app,
            "drag",
            target_track.x - 4,
            target_track.bottom() - 1,
        );
        assert_eq!(app.dnd.offer.as_ref().unwrap().sources.len(), 2);
        let (hint_row, hint) = {
            let _chrome = starcore::chrome::frame::padding_scope(
                app.graphical.as_ref().unwrap().padded_chrome,
            );
            app.drop_target_row(app.layout.last.as_ref().unwrap())
                .unwrap()
        };
        assert!(hint.contains("2 items") && hint.contains("destination/"));
        let hover_scene = Controller::scene(&mut app, viewport);
        if pixel_layout {
            assert!(hover_scene.components.iter().any(|component| matches!(component,
                Component::Surface { rect, surface } if *rect == hint_row.into()
                    && surface.nodes.iter().any(|node| matches!(node,
                        starcore::native_surface::Primitive::Text { text, .. } if text == &hint
                    ))
            )), "native destination must show the same pending-file row as cells");
            let image =
                starcore::terminal_graphics::renderer::render_reference(&hover_scene).unwrap();
            let target = rack_scene::pixel_bounds(
                hint_row,
                (
                    (viewport.width / u32::from(viewport.columns)) as u16,
                    (viewport.height / u32::from(viewport.rows)) as u16,
                ),
                &hover_scene.placements,
            );
            let bg = app.theme.row_cursor_bg;
            assert_eq!(
                image
                    .get_pixel(
                        u32::from(target.x + 1),
                        u32::from(target.y + target.height / 2)
                    )
                    .0,
                [bg.r, bg.g, bg.b, 255],
                "native listing must not paint over the destination row"
            );
            if let Some(dir) = std::env::var_os("STARFOLD_DND_CAPTURES") {
                std::fs::create_dir_all(&dir).unwrap();
                image
                    .save(
                        PathBuf::from(dir)
                            .join(format!("native-drop-fast-{fast}-desktop-{desktop}.png")),
                    )
                    .unwrap();
            }
        }
        let source_cursor = app.view.cursor_path.clone();
        app.dnd_autoscroll();
        assert_eq!(
            app.active_pane, 0,
            "destination hover must not steal pane focus"
        );
        assert_eq!(app.view.cursor_path, source_cursor);
        assert_eq!(app.scroll[&target_key], target_scroll + 1);
        pointer(
            &mut app,
            "scroll_down",
            target_track.x - 4,
            target_track.y + 3,
        );
        assert_eq!(
            app.scroll[&target_key],
            target_scroll + 4,
            "wheel scrolls the receiving pane during drag"
        );
        assert_eq!(app.active_pane, 0);
        pointer(
            &mut app,
            "scroll_down",
            row.x + 4,
            source_track.bottom() - 1,
        );
        assert_eq!(app.scroll[&source_key], source_scroll);
        pointer(&mut app, "drag", row.x + 4, source_track.bottom() - 1);
        app.dnd_autoscroll();
        assert_eq!(app.scroll[&source_key], source_scroll);
        assert!(
            app.dnd.hover.is_none(),
            "copying into the source directory must be rejected"
        );
        if pixel_layout {
            let rejected = Controller::scene(&mut app, viewport);
            assert!(!rejected.components.iter().any(|component| matches!(component,
                Component::Surface { surface, .. } if surface.nodes.iter().any(|node|
                    matches!(node, starcore::native_surface::Primitive::Text { text, .. } if text == &hint))
            )), "leaving a valid target must remove its pending-file row");
        }
        pointer(&mut app, "up", row.x + 4, row.y);
        fake.pump();
        app.tick();
        assert!(app.view.ops.is_empty(), "self-drop must not queue a copy");

        Controller::scene(&mut app, viewport);
        pointer(&mut app, "down", row.x + 4, row.y);
        pointer(&mut app, "drag", row.x + 5, row.y);
        assert!(app.dnd.drag_active, "one cell of movement starts the drag");
        let held = app.layout.last.clone();
        let preview_open = app.layout.preview_open;
        app.layout.preview_open = !preview_open;
        app.view.ops_active = true;
        Controller::scene(&mut app, viewport);
        assert_eq!(
            app.layout.last, held,
            "background changes must not move the drag target"
        );
        app.layout.preview_open = preview_open;
        app.view.ops_active = false;
        Controller::input(
            &mut app,
            Input::Key {
                code: "escape".into(),
                modifiers: 0,
            },
        );
        assert!(!app.dnd.drag_active);
        assert!(app.graphical.as_ref().unwrap().drag.is_none());
        pointer(&mut app, "down", row.x + 4, row.y);
        if desktop {
            app.dnd.enabled = true;
            Controller::input(
                &mut app,
                Input::Osc72 {
                    text: format!("t=o:x={}:y={}", row.x + 4, row.y),
                },
            );
        }
        if desktop {
            Controller::input(&mut app, Input::CancelPointer);
            assert!(
                app.dnd.offer.is_some(),
                "focus loss must preserve desktop source"
            );
            assert!(app.graphical.as_ref().unwrap().drag.is_some());
        }
        if !fast {
            pointer(&mut app, "drag", target_track.x - 4, target_track.y + 3);
            if desktop {
                Controller::input(
                    &mut app,
                    Input::Osc72 {
                        text: format!(
                            "t=m:x={}:y={}:o=1:i=1;text/uri-list",
                            target_track.x - 4,
                            target_track.y + 3
                        ),
                    },
                );
            }
            assert_eq!(app.dnd.hover.as_ref(), Some(&destination));
            if desktop {
                Controller::effects(&mut app);
                Controller::input(
                    &mut app,
                    Input::Osc72 {
                        text: format!(
                            "t=m:x={}:y={}:o=1:i=1;text/uri-list",
                            target_track.x - 4,
                            target_track.y + 3
                        ),
                    },
                );
                assert!(
                    Controller::effects(&mut app).is_empty(),
                    "unchanged hover must not cause an acceptance feedback loop"
                );
            }
            Controller::scene(&mut app, viewport);
        }
        // Fast terminals may coalesce motion: a displaced release must also drop.
        pointer(&mut app, "up", target_track.x - 4, target_track.y + 3);
        if desktop {
            assert!(app.core.state().queue.is_empty());
            assert!(
                !app.overlays.is_open(),
                "ordinary mouse release must not finish Kitty's gesture"
            );
            Controller::input(
                &mut app,
                Input::Osc72 {
                    text: format!(
                        "t=M:x={}:y={}:o=1:i=1;text/uri-list",
                        target_track.x - 4,
                        target_track.y + 3
                    ),
                },
            );
        }
        assert!(
            app.overlays.is_open(),
            "graphical drop must offer the ASCII copy/move choice"
        );
        assert!(
            app.core.state().queue.is_empty(),
            "no copy before choosing an operation"
        );
        Controller::input(
            &mut app,
            Input::Key {
                code: "char:c".into(),
                modifiers: 0,
            },
        );
        fake.pump();
        app.tick();
        fake.pump();
        app.tick();
        for i in 0..2 {
            let name = format!("source-{i:02}");
            assert!(
                destination.join(&name).exists(),
                "missing {name}: {:?}",
                app.view.ops
            );
            assert_eq!(
                std::fs::read(destination.join(&name)).unwrap(),
                std::fs::read(source.join(name)).unwrap()
            );
        }
        assert!(!destination.join("source-02").exists());
        assert_eq!(
            app.active_pane, 1,
            "completed copy must focus the receiving pane"
        );
        assert_eq!(app.view.cursor_path, Some(destination.join("source-00")));
        assert_eq!(app.layout.focus(), ModuleId::Stack);
        Controller::scene(&mut app, viewport);
        let pane = app.pane_view(1);
        let _chrome =
            starcore::chrome::frame::padding_scope(app.graphical.as_ref().unwrap().padded_chrome);
        let capacity = panels::stack::visible_rows(
            pane_rect(
                app.layout.last.as_ref().unwrap().rect_of(ModuleId::Stack),
                1,
            ),
            0,
            0,
        );
        assert!(
            pane.cursor >= pane.scroll && pane.cursor < pane.scroll + capacity,
            "completed copy must scroll into view"
        );
        assert!(!app.dnd.drag_active);
        assert!(app.graphical.as_ref().unwrap().drag.is_none());
    }

    #[test]
    fn menus_preserve_graphical_rows_and_ignore_background_progress() {
        let cfg = Config::default();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        let mut app = App::new(
            core,
            cfg,
            fake.home().join("config.toml"),
            None,
            Graphics::disabled(),
        );
        app.enable_graphical();
        let before = Controller::scene(&mut app, Viewport::default());
        Controller::input(
            &mut app,
            Input::Key {
                code: "char:c".into(),
                modifiers: 0,
            },
        );
        app.view.ops = vec![panels::operations::OpRow {
            title: "COPY test".into(),
            status: "copying 10%".into(),
            bar: None,
            tone: panels::operations::Tone::Running,
        }];
        let menu = Controller::scene(&mut app, Viewport::default());
        assert!(matches!(
            menu.components.last(),
            Some(Component::Menu { .. })
        ));
        let rows = |scene: &Scene| {
            scene
                .components
                .iter()
                .filter(|c| matches!(c, Component::ListRow { .. }))
                .count()
        };
        assert!(rows(&before) > 0);
        assert_eq!(rows(&before), rows(&menu));
        app.view.ops[0].status = "copying 75%".into();
        let progress = Controller::scene(&mut app, Viewport::default());
        assert_eq!(menu.interaction, progress.interaction);
    }
    // Install an already enumerated directory, bypassing the default 50k read cap.
    fn synthetic_listing(count: usize) -> (Config, Handle, crate::ui::fake::Fake) {
        let cfg = Config::default();
        let (core, fake) = crate::ui::fake::handle(cfg.core());
        {
            let mut state = fake.state_mut();
            let dir = state.active_frame().dir.clone();
            let template = state
                .active_listing()
                .unwrap()
                .entries
                .iter()
                .find(|e| e.kind == EntryKind::File)
                .unwrap()
                .clone();
            let mut listing = (**state.active_listing().unwrap()).clone();
            listing.entries = (0..count)
                .map(|i| {
                    let mut entry = template.clone();
                    entry.display = format!("file-{i:06}.txt");
                    entry.path = dir.join(&entry.display);
                    entry
                })
                .collect();
            state.listings.insert(dir, Arc::new(listing));
            state.active_frame_mut().rows = (0..count).collect();
            state.active_frame_mut().cursor = 0;
            state.version += 1;
        }
        (cfg, core, fake)
    }

    #[test]
    #[ignore = "controller timing probe, run explicitly with --release --nocapture"]
    fn directory_scene_timings() {
        for count in [100, 100_000] {
            for commander in [false, true] {
                let (cfg, core, fake) = synthetic_listing(count);
                if commander {
                    core.send(Command::ToggleView);
                }
                let viewport = Viewport {
                    columns: 120,
                    rows: 40,
                    width: 1200,
                    height: 800,
                    generation: 1,
                };
                let start = Instant::now();
                let mut app = App::new(
                    core,
                    cfg,
                    fake.home().join("config.toml"),
                    None,
                    Graphics::disabled(),
                );
                app.enable_graphical();
                app.graphical.as_mut().unwrap().pixel_layout = true;
                std::hint::black_box(Controller::scene(&mut app, viewport));
                let first = start.elapsed();
                let mut samples = [Vec::new(), Vec::new(), Vec::new()];
                for _ in 0..15 {
                    for (slot, event) in [
                        Input::Key {
                            code: "down".into(),
                            modifiers: 0,
                        },
                        Input::Key {
                            code: "char: ".into(),
                            modifiers: 0,
                        },
                        Input::Pointer {
                            action: "scroll_down".into(),
                            button: 0,
                            x: 20,
                            y: 12,
                            pixel: None,
                            modifiers: 0,
                        },
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let start = Instant::now();
                        Controller::input(&mut app, event);
                        app.refresh();
                        std::hint::black_box(Controller::scene(&mut app, viewport));
                        samples[slot].push(start.elapsed());
                    }
                }
                assert_eq!(fake.state().selection.len(), 15);
                assert!(app.scroll[&app.view.frame_id] > 0);
                let medians = samples.map(|mut times| {
                    times.sort_unstable();
                    times[times.len() / 2]
                });
                println!(
                    "{count} commander={commander} first={first:?} cursor/mark/wheel={medians:?}"
                );
            }
        }
    }

    #[test]
    fn commander_restores_wide_page_after_compact_reveal_unless_navigated() {
        let (mut cfg, core, fake) = synthetic_listing(100);
        cfg.ui.theme = "playtronics".into();
        let mut app = App::new(core, cfg, fake.home().join("config.toml"), None, Graphics::disabled());
        app.enable_graphical();
        let state = app.graphical.as_mut().unwrap();
        state.pixel_layout = true;
        state.list_pages = true;
        let wide = Viewport { columns: 150, rows: 43, width: 1500, height: 860, generation: 1 };
        let compact = Viewport { columns: 78, rows: 32, width: 780, height: 640, generation: 2 };
        let page = |app: &mut App, v| {
            let page = Controller::scene(app, v).list_page.unwrap();
            assert!(page.valid(v));
            (page.top, page.cursor)
        };
        app.act(Action::ToggleView);
        app.core.send(Command::CursorTo(1));
        app.refresh();
        assert_eq!(page(&mut app, wide), (0, 1));
        Controller::input(&mut app, Input::Pointer {
            action: "scroll_down".into(), button: 0, x: 20, y: 12,
            pixel: Some([200, 240]), modifiers: 0,
        });
        app.refresh();
        for _ in 0..3 {
            Controller::input(&mut app, Input::Key { code: "down".into(), modifiers: 0 });
            app.refresh();
        }
        assert_eq!(page(&mut app, wide), (0, 7));
        let small = page(&mut app, compact);
        assert!(small.0 > 0 && small.1 == 7);
        assert_eq!(page(&mut app, compact), small);
        assert_eq!(page(&mut app, wide), (0, 7));

        // Visit both tracks and Single before returning. Only the right
        // track receives deliberate navigation while compact.
        app.focus_pane(1);
        app.core.send(Command::CursorTo(7));
        app.refresh();
        assert_eq!(page(&mut app, wide), (0, 7));
        assert_eq!(page(&mut app, compact), small);
        app.core.send(Command::CursorBy(-1));
        app.refresh();
        let moved = page(&mut app, compact);
        assert_eq!(moved, (small.0, 6));
        app.focus_pane(0);
        assert_eq!(page(&mut app, compact), small);
        app.act(Action::ToggleView);
        page(&mut app, compact);
        app.act(Action::ToggleView);
        assert_eq!(page(&mut app, wide), (0, 7));
        app.focus_pane(1);
        assert_eq!(page(&mut app, wide), moved);
    }

    #[test]
    fn preview_controls_keep_the_bottom_edge_in_both_native_views() {
        let (mut cfg, core, fake) = synthetic_listing(100);
        cfg.ui.theme = "playtronics".into();
        let mut app = App::new(core, cfg, fake.home().join("config.toml"), None, Graphics::disabled());
        app.enable_graphical();
        let state = app.graphical.as_mut().unwrap();
        state.pixel_layout = true;
        state.list_pages = true;
        let wide = Viewport { columns: 150, rows: 43, width: 1500, height: 860, generation: 1 };
        let dock = Viewport { columns: 44, width: 440, generation: 2, ..wide };
        let height = |app: &mut App, v| {
            let scene = Controller::scene(app, v);
            let r = app.layout.last.as_ref().unwrap();
            let stack = r.rect_of(ModuleId::Stack);
            let preview = r.rect_of(ModuleId::Preview);
            assert!(preview.y >= stack.bottom());
            let lower = scene.placements.iter().find(|p| p.source == preview.into()).unwrap().target;
            assert_eq!((lower.x, u32::from(lower.width)), (0, v.width));
            let files: Vec<_> = scene.placements.iter().filter(|p| p.source.y == stack.y).collect();
            assert_eq!(files.len(), if app.commander && v.width > 780 { 2 } else { 1 });
            for file in files {
                assert!(file.target.y + file.target.height <= lower.y);
            }
            assert_eq!(scene.resize_handles.len(), usize::from(app.layout.preview_open));
            lower.height
        };
        for commander in [false, true] {
            app.rack_click(RackHit::View(commander));
            let normal = height(&mut app, wide);
            app.word_click(panels::Word::ExpandPreview(false));
            let expanded = height(&mut app, wide);
            assert!(expanded > normal);
            height(&mut app, dock);
            assert_eq!(height(&mut app, wide), expanded);
            app.word_click(panels::Word::ExpandPreview(true));
            assert_eq!(height(&mut app, wide), normal);
            app.word_click(panels::Word::Close);
            height(&mut app, dock);
            assert!(height(&mut app, wide) < normal);
            assert!(!app.layout.preview_open);
            app.act(Action::TogglePreview);
            assert_eq!(height(&mut app, wide), normal);
        }
    }

    #[test]
    fn adaptive_playtronics_tracks_keep_geometry_selection_and_divider_requests() {
        let (mut cfg, core, fake) = synthetic_listing(512);
        cfg.ui.theme = "playtronics".into();
        cfg.ui.reduced_motion = true;
        let mut app = App::new(core, cfg, fake.home().join("config.toml"), None, Graphics::disabled());
        app.enable_graphical();
        let state = app.graphical.as_mut().unwrap();
        state.pixel_layout = true;
        state.list_pages = true;
        let wide = Viewport { columns: 150, rows: 43, width: 1500, height: 860, generation: 1 };
        let compact = Viewport { columns: 44, width: 440, generation: 2, ..wide };
        let geometry = |app: &mut App, v| {
            let scene = Controller::scene(app, v);
            let _chrome = starcore::chrome::frame::padding_scope(true);
            let r = app.layout.last.as_ref().unwrap();
            for p in &scene.placements {
                p.validate(v).unwrap();
            }
            let target = |rect: Rect| scene.placements.iter()
                .find(|p| p.source == rect.into()).unwrap().target;
            assert_eq!(target(r.status).height, 40);
            let files = target(if app.commander { r.pane(app.active_pane) }
                else { r.rect_of(ModuleId::Stack) });
            let preview = target(r.rect_of(ModuleId::Preview));
            let page = scene.list_page.as_ref().unwrap();
            assert!(page.valid(v) && page.atlas.is_some());
            assert_eq!(page.bounds.x, files.x);
            (files, preview, scene.resize_handles[0])
        };
        app.core.send(Command::CursorTo(300));
        app.core.send(Command::ToggleMark);
        app.refresh();
        let (files, preview, seam) = geometry(&mut app, wide);
        assert_eq!(files.y + files.height + 1, preview.y);
        assert_eq!(files.width, preview.width);
        let pointer = |app: &mut App, action: &str, y| {
            Controller::input(app, Input::Pointer {
                action: action.into(), button: 0, x: 0, y: 0,
                pixel: Some([240, y]), modifiers: 0,
            });
        };
        let y = u32::from(seam.y) + 8;
        pointer(&mut app, "down", y);
        pointer(&mut app, "drag", y - 80);
        let resized = geometry(&mut app, wide).1;
        pointer(&mut app, "up", y - 80);
        assert!(resized.height > preview.height);
        let top = app.scroll[&app.view.frame_id];
        app.act(Action::ToggleView);
        let (left, shared, _) = geometry(&mut app, wide);
        assert_eq!(shared.width, 1500);
        assert!(shared.y >= left.y + left.height);
        app.focus_pane(1);
        app.core.send(Command::CursorTo(120));
        app.core.send(Command::ToggleMark);
        app.refresh();
        let right = geometry(&mut app, wide).0;
        assert_eq!(right.width, left.width);
        assert_eq!(right.x, left.x + left.width);
        app.layout.native_preview_rows = Some(9);
        let wide_height = geometry(&mut app, wide).1.height;
        let (track, below, _) = geometry(&mut app, compact);
        assert_eq!((track.width, below.width), (440, 440));
        assert_eq!(app.layout.last.as_ref().unwrap().pane_at(10, 8), 1);
        for i in [0, 1] {
            let hit = app.graphical.as_ref().unwrap().rack_hits.iter()
                .find(|(_, hit)| matches!(hit, RackHit::FocusTrack(n) if *n == i)).unwrap().1;
            app.rack_click(hit);
            geometry(&mut app, compact);
            assert_eq!(app.active_pane, i);
        }
        app.layout.native_preview_rows = Some(6);
        let compact_height = geometry(&mut app, compact).1.height;
        app.act(Action::ToggleView);
        assert_eq!(app.view.cursor, 301); // ToggleMark advances to the next file.
        assert_eq!(app.view.rows.marked, 1);
        assert_eq!(geometry(&mut app, wide).1, resized);
        assert_eq!(app.scroll[&app.view.frame_id], top);
        let (single, lower, _) = geometry(&mut app, compact);
        assert!(lower.y >= single.y + single.height);
        let restored = Controller::scene(&mut app, wide);
        assert!(restored.list_page.is_some());
        assert!(app.layout.last.as_ref().unwrap().adaptive);
        assert_eq!(geometry(&mut app, wide).1, resized);
        app.layout.focus_set(ModuleId::Preview);
        app.act(Action::ToggleView);
        assert_eq!(app.layout.focus(), ModuleId::Stack);
        assert_eq!(geometry(&mut app, wide).1.height, wide_height);
        assert_eq!(geometry(&mut app, compact).1.height, compact_height);
        assert_eq!(app.active_pane, 1);
        assert_eq!(app.panes[1].cursor, 121);
        assert_eq!(app.panes[1].rows.marked, 1);
        assert_eq!(app.panes[0].rows.marked, 0);
        assert!(app.graphical.as_ref().unwrap().mode_start.is_none());
        app.act(Action::ToggleView);
        assert_eq!(app.layout.focus(), ModuleId::Preview);
    }

    #[test]
    fn playtronics_list_pages_are_opt_in_bounded_and_follow_the_active_pane() {
        let (mut cfg, core, fake) = synthetic_listing(512);
        cfg.ui.theme = "playtronics".into();
        let mut app = App::new(core, cfg, fake.home().join("config.toml"), None, Graphics::disabled());
        app.enable_graphical();
        app.graphical.as_mut().unwrap().pixel_layout = true;
        let viewport = Viewport { columns: 150, rows: 43, width: 1500, height: 860, generation: 1 };
        assert!(Controller::scene(&mut app, viewport).list_page.is_none());
        app.graphical.as_mut().unwrap().list_pages = true;
        let initial = Controller::scene(&mut app, viewport);
        let first = initial.list_page.unwrap();
        assert!(first.valid(viewport) && first.atlas.is_some());
        assert!(first.count > first.bounds.height / first.row_height);
        assert_eq!(first.wheel_cursor, 0);
        app.core.send(Command::CursorBy(1));
        app.refresh();
        let second = Controller::scene(&mut app, viewport).list_page.unwrap();
        assert_eq!(first.listing, second.listing);
        assert_eq!(first.atlas, second.atlas);
        assert_eq!(second.cursor, 1);
        app.core.send(Command::SetSort(SortOrder { reverse: true, ..SortOrder::default() }));
        app.refresh();
        let sorted = Controller::scene(&mut app, viewport).list_page.unwrap();
        assert_ne!(sorted.listing, first.listing);
        app.core.send(Command::SetFilter("file-00001".into()));
        app.refresh();
        let filtered = Controller::scene(&mut app, viewport).list_page.unwrap();
        assert_ne!(filtered.listing, sorted.listing);
        app.core.send(Command::ClearFilter);
        app.core.send(Command::ToggleView);
        app.refresh();
        let left = Controller::scene(&mut app, viewport).list_page.unwrap();
        assert_eq!(left.wheel_cursor, 3);
        app.core.send(Command::FocusPane(1));
        app.refresh();
        let right = Controller::scene(&mut app, viewport).list_page.unwrap();
        assert!(right.bounds.x > left.bounds.x);
        assert_ne!(left.listing, right.listing);
    }

    #[test]
    fn replacing_an_identically_named_file_invalidates_presented_clicks() {
        use starcore::terminal_graphics::protocol::Admission;
        let (mut cfg, core, fake) = synthetic_listing(100);
        cfg.ui.theme = "playtronics".into();
        let mut app = App::new(core, cfg, fake.home().join("config.toml"), None, Graphics::disabled());
        app.enable_graphical();
        app.graphical.as_mut().unwrap().pixel_layout = true;
        app.graphical.as_mut().unwrap().list_pages = true;
        let viewport = Viewport { columns: 150, rows: 43, width: 1500, height: 860, generation: 1 };
        let old = Controller::scene(&mut app, viewport);
        let mut admission = Admission::default();
        admission.target(old.revision, 1, old.interaction);
        {
            let mut state = fake.state_mut();
            let listing = state.listings.get_mut(fake.home()).unwrap();
            *listing = Arc::new((**listing).clone());
            state.version += 1;
        }
        app.refresh();
        let new = Controller::scene(&mut app, viewport);
        assert_ne!(old.interaction, new.interaction);
        assert_ne!(old.list_page.unwrap().listing, new.list_page.as_ref().unwrap().listing);
        let click = Input::Pointer { action: "down".into(), button: 0, x: 5, y: 8,
            pixel: Some([50, 195]), modifiers: 0 };
        assert!(!admission.admit(1, old.revision, 1, &new, &click));
    }

    #[test]
    fn deep_windows_keep_absolute_targets_and_independent_commander_marks() {
        use panels::stack::Mark;
        let (cfg, core, fake) = synthetic_listing(512);
        let name = "旅行・か\u{3099}・🛰️-very-long-unicode-file-name.mkv";
        {
            let mut state = fake.state_mut();
            let listing = Arc::make_mut(state.listings.get_mut(fake.home()).unwrap());
            listing.entries[300].display = name.into();
            listing.entries[300].path = fake.home().join(name);
        }
        let mut app = App::new(
            core,
            cfg,
            fake.home().join("config.toml"),
            None,
            Graphics::disabled(),
        );
        app.enable_graphical();
        app.set_now(crate::fold::testing::now());
        let mut viewport = Viewport {
            columns: 120,
            rows: 40,
            width: 1200,
            height: 800,
            generation: 1,
        };
        let top = Controller::scene(&mut app, viewport);
        app.core.send(Command::CursorTo(300));
        app.refresh();
        let deep = Controller::scene(&mut app, viewport);
        assert_ne!(deep.interaction, top.interaction);
        assert!(deep.scroll_interaction.is_some());
        assert_eq!(deep.scroll_interaction, top.scroll_interaction);
        assert!(deep.components.iter().any(|c| matches!(c,
            Component::ListRow { label, selected: true, .. } if label == name)));
        let before = app.view.rows.formatted;
        app.core.send(Command::ToggleMark);
        app.refresh();
        assert_eq!(app.view.rows.formatted, before + 1);
        assert_eq!(app.view.rows.recounts, 0);
        assert_eq!(app.view.rows.window().get(300).unwrap().mark, Mark::Marked);
        assert_eq!(
            app.view.rows.window().get(301).unwrap().mark,
            Mark::Unmarked
        );
        app.core.send(Command::CursorTo(20));
        app.refresh();
        assert_eq!(app.view.rows.marked, 1);
        assert!(app.view.rows.window().get(300).is_none());
        app.core.send(Command::SetFilter("file-00001".into()));
        app.refresh();
        assert_eq!(app.view.rows.marked, 0);
        assert!(app
            .view
            .rows
            .cached
            .iter()
            .all(|r| r.mark == Mark::Unmarked));
        app.core.send(Command::ClearFilter);
        app.core.send(Command::ToggleView);
        app.core.send(Command::CursorTo(250));
        app.refresh();
        let original = app.panes[0].rows.window().get(250).unwrap().name.clone();
        app.core.send(Command::ToggleMark);
        app.core.send(Command::FocusPane(1));
        app.core.send(Command::CursorTo(250));
        app.refresh();
        assert_eq!(app.panes[0].rows.marked, 1);
        assert_eq!(app.panes[1].rows.marked, 0);
        assert_eq!(
            app.panes[1].rows.window().get(250).unwrap().mark,
            Mark::None
        );
        app.core.send(Command::SetSort(SortOrder {
            reverse: true,
            ..SortOrder::default()
        }));
        app.refresh();
        assert_ne!(app.panes[1].rows.window().get(250).unwrap().name, original);
        assert_eq!(app.panes[0].rows.window().get(250).unwrap().name, original);
        for height in [80, 24, 54] {
            viewport.rows = height;
            viewport.height = u32::from(height) * 20;
            viewport.generation += 1;
            Controller::scene(&mut app, viewport);
            for i in 0..2 {
                let pane = app.pane_view(i);
                let track = app.bars.track_of(Bar::Commander(i)).unwrap();
                assert_eq!(
                    pane.rows.visible(pane.scroll, track.height).count(),
                    usize::from(track.height)
                );
                assert!(pane.rows.cached.len() <= 2 * app.row_radius + 1);
            }
        }
        app.core.send(Command::ToggleView);
        app.refresh();
        assert_eq!(app.view.rows.marked, 1);
        let index = app.view.rows.position(name).unwrap();
        app.core.send(Command::CursorTo(index));
        app.refresh();
        assert_eq!(
            app.view.rows.window().get(index).unwrap().mark,
            Mark::Marked
        );
        // Coalesced edits and bulk operations must still report the full filtered total.
        app.core.send(Command::ToggleMark);
        app.core.send(Command::CursorTo(42));
        app.core.send(Command::ToggleMark);
        app.refresh();
        assert_eq!(app.view.rows.marked, 1);
        assert_eq!(app.view.rows.window().get(42).unwrap().mark, Mark::Marked);
        app.core.send(Command::MarkAll);
        app.refresh();
        assert_eq!(app.view.rows.marked, 512);
        app.core.send(Command::InvertMarks);
        app.refresh();
        assert_eq!(app.view.rows.marked, 0);
        assert!(app.view.rows.cached.iter().all(|r| r.mark == Mark::None));
    }

    #[test]
    fn large_listing_reuses_rows_and_transmits_only_the_visible_range() {
        let (cfg, core, fake) = synthetic_listing(100_000);
        let mut app = App::new(
            core,
            cfg,
            fake.home().join("config.toml"),
            None,
            Graphics::disabled(),
        );
        app.enable_graphical();
        // Rows are rebuilt when the wall-clock minute changes (relative file
        // ages); pin the clock so a minute boundary cannot fail the test.
        app.set_now(crate::fold::testing::now());
        let initial = app.view.rows.formatted;
        assert!(initial <= 2 * (app.row_radius + 1));
        let mut times = vec![];
        for _ in 0..100 {
            let started = Instant::now();
            Controller::input(
                &mut app,
                Input::Key {
                    code: "down".into(),
                    modifiers: 0,
                },
            );
            app.refresh();
            let scene = Controller::scene(&mut app, Viewport::default());
            times.push(started.elapsed().as_secs_f64() * 1000.0);
            assert!(app.view.rows.cached.len() <= 2 * app.row_radius + 1);
            assert!(app.view.rows.formatted <= initial + 100 + app.row_radius);
            assert!(
                scene
                    .components
                    .iter()
                    .filter(|c| matches!(c, Component::ListRow { .. }))
                    .count()
                    < 40
            );
            assert!(
                serde_json::to_vec(&scene).unwrap().len() < 100_000,
                "SSH scenes must not contain the full listing"
            );
        }
        times.sort_by(f64::total_cmp);
        println!(
            "100,000 entries: controller + scene p95 {:.3} ms",
            times[94]
        );
    }
}
