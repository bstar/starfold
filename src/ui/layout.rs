//! FOLD's pane policy over CORE's shared responsive layout engine.
//!
//! The browser remains primary. Preview opens independently of Operations;
//! media/editor activity and queue state supply preferred heights. CORE owns
//! allocation, gaps, visibility reasons, focus traversal and resize arithmetic.
//! `regions` solves once per frame; painting and hit testing read the same result.
//!
//! Cell presentation keeps its established 60x21 floor and vertical stack.
//! Native presentation uses full-width Preview and conditional Operations rows;
//! CORE pixel placements preserve its physical browser density. User preview
//! height survives temporary window clamping and focus never reallocates panes.

use starcore::chrome::header;
use starcore::panes::{
    self, Focus, FocusPolicy, Node, ResizeCapture, ResizeEdge, Size, Visibility,
};
use starcore::ratatui::layout::Rect;

use super::panels::{ModuleId, COLUMN};

/// Shared geometry for drawing and hit-testing Commander's two file panes.
pub fn pane_rect(area: Rect, pane: usize) -> Rect {
    let gap = starcore::chrome::frame::extra_rows().max(1).min(area.width);
    let width = area.width.saturating_sub(gap);
    let left = width / 2;
    if pane == 0 {
        Rect {
            width: left,
            ..area
        }
    } else {
        Rect {
            x: area.x + left + gap,
            width: width - left,
            ..area
        }
    }
}

pub fn rack_browser(regions: &Regions) -> bool {
    let stack = regions.rect_of(ModuleId::Stack);
    regions.desk || (stack.width >= 100 && stack.height >= 10)
}

/// Below this the layout is not drawn at all.
///
/// Sixty columns is the narrowest a row of metadata beside a file name is
/// worth drawing. Twenty-one rows is arithmetic rather than judgement: it is
/// the sum of the constants below, which is what makes it the height at
/// which every module still has a row of content -- the same 60x21 floor as
/// STAR/CORD's.
pub const MIN_COLS: u16 = 60;

/// A module with nothing open in it: two borders, the header row the action
/// words sit on, and one row of content. A module with no content row is a
/// box with a title.
pub const COLLAPSED_ROWS: u16 = 2 + header::ROWS + 1;
const MIN_RESIZE_ROWS: u16 = 2;
pub const BALANCE_ROW_PX: u16 = 32;

/// The fewest rows the active level's listing is worth drawing at.
pub const LIST_ROWS_MIN: u16 = 7;

/// The stack's floor: two borders, the header row, one crumb row (parent
/// levels squeezed to a single `▸ ~ › projects › …` line), the active
/// level's rule, and its listing at [`LIST_ROWS_MIN`].
pub const STACK_MIN_ROWS: u16 = 2 + header::ROWS + 1 + 1 + LIST_ROWS_MIN;

/// The stack at its floor, plus PREVIEW and OPERATIONS both folded, plus the
/// status row.
pub const MIN_ROWS: u16 = STACK_MIN_ROWS + 2 * COLLAPSED_ROWS + 1;

/// The fewest rows a period desktop lays itself out in: a padded file pane
/// at its floor, a folded preview, the gap between them, two rows of tabs
/// and the status bar.
pub const DESK_MIN_ROWS: u16 = STACK_MIN_ROWS + COLLAPSED_ROWS + 4 + 1 + 2 + 2;

/// One frame's geometry.
#[derive(Debug, Clone, PartialEq)]
pub struct Regions {
    /// The whole of it, padding already taken off.
    pub area: Rect,
    pub studio: bool,
    /// Negotiated Playtronics layout. Only the active track is allocated at panel widths.
    pub adaptive: bool,
    pub compact_pane: Option<usize>,
    /// One rect per module, indexed by [`ModuleId::index`], in [`COLUMN`]
    /// order. Native rows occupy the browser width beside workspace navigation.
    modules: [Rect; 3],
    /// Terminal rows traded for taller native file rows. Pixel allocation
    /// and divider bounds retain the original height.
    pub browser_spare: u16,
    /// Largest file grid reachable by dragging this split, independent of
    /// its current position. Used to choose one pitch for the whole drag.
    pub balance_max_rows: Option<u16>,
    pub panes: panes::Layout<ModuleId>,
    pub status: Rect,
    pub tabs: Option<Rect>,
    pub workspace_sidebar: bool,
    /// A visible embedded player needs its own physical display height.
    pub audio_active: bool,
    /// A period desktop draws its own file pane at any width.
    pub desk: bool,
}

impl Regions {
    pub fn pane(&self, index: usize) -> Rect {
        let stack = self.rect_of(ModuleId::Stack);
        if let Some(active) = self.compact_pane {
            return if active == index { stack } else { Rect::default() };
        }
        if !self.studio {
            return pane_rect(stack, index);
        }
        let top = stack.height.saturating_sub(1) / 2;
        if index == 0 {
            Rect { height: top, ..stack }
        } else {
            Rect { y: stack.y + top + 1, height: stack.height - top - 1, ..stack }
        }
    }

    pub fn pane_at(&self, x: u16, y: u16) -> usize {
        usize::from(self.pane(1).contains((x, y).into()))
    }

    pub fn rect_of(&self, m: ModuleId) -> Rect {
        self.modules[m.index()]
    }

    /// Which module a cell is in.
    pub fn hit(&self, x: u16, y: u16) -> Option<ModuleId> {
        self.panes.hit(x, y)
    }
}

/// A smaller list may need to reveal the cursor without the user scrolling.
/// Keep one reversible adjustment per Commander track in this workspace.
#[derive(Clone, Copy)]
struct CompactScroll {
    listing: u64,
    cursor: usize,
    wide: usize,
    compact: usize,
}

/// Which module has the keyboard, whether PREVIEW is open, and what each
/// module is configured to grow to.
pub struct LayoutState {
    focus: Focus<ModuleId>,
    /// Whether PREVIEW draws more than its folded line. Unlike STAR/CORD's
    /// lists, this is not an accordion against OPERATIONS: the two fold
    /// independently, so this is its own flag rather than an `Option` shared
    /// with anything else.
    pub preview_open: bool,
    pub tabs_visible: bool,
    /// Pixel presentation reserves extra vertical padding for tabs.
    pub tab_rows: u16,
    pub workspace_sidebar: bool,
    /// Native rack layout uses a shared lower deck on roomy viewports.
    pub native_rack: bool,
    /// A period desktop keeps its own layout down to the smallest window it
    /// can draw, rather than changing to the compact one on the way there.
    pub desk: bool,
    /// Outline keeps workspaces above both panes and gives Preview the full width.
    pub outline: bool,
    pub cell_height: u16,
    pub studio: bool,
    /// Indexed by mode and width class, per workspace. Legacy presentation
    /// keeps its own row request, including across a temporary cell switch.
    adaptive_slot: Option<usize>,
    saved_rows: [Option<u16>; 5],
    compact_pane: Option<usize>,
    inspector_cols: Option<u16>,
    mode_focus: [ModuleId; 2],
    compact_scroll: [Option<CompactScroll>; 2],
    /// Temporary expansion never overwrites the user's divider position.
    pub preview_expanded: bool,
    /// An embedded player reserves ten body rows when possible, five at
    /// the terminal floor, temporarily borrowing rows from the file list.
    pub audio_active: bool,
    /// An embedded terminal editor takes the available vertical room in
    /// Preview while it owns keyboard focus.
    pub editor_active: bool,
    /// Grow OPERATIONS while a file operation is active without taking focus.
    pub ops_active: bool,
    /// `[ui] preview_rows`: how far PREVIEW grows when it is open but not
    /// focused.
    pub preview_rows: u16,
    /// User-sized preview in either presentation; focus never changes it.
    pub native_preview_rows: Option<u16>,
    pub preview_resize: Option<ResizeCapture>,
    /// `[ui] ops_rows`: how far OPERATIONS grows while focused, up to its own
    /// queue length.
    pub ops_rows: u16,
    /// `[ui] fold_rows`: how many rows a folded parent level may draw before
    /// the stack squeezes them into one crumb row. The stack panel reads
    /// this to lay out its own content within whatever height it was given;
    /// it plays no part in the arithmetic below, because [`STACK_MIN_ROWS`]
    /// already assumes the squeezed case.
    pub fold_rows: u16,
    pub last: Option<Regions>,
}

impl LayoutState {
    pub fn new(preview_rows: u16, ops_rows: u16, fold_rows: u16) -> Self {
        Self {
            focus: Focus::new(Some(ModuleId::Stack)),
            preview_open: true,
            tabs_visible: false,
            tab_rows: 1,
            workspace_sidebar: false,
            native_rack: false,
            desk: false,
            outline: false,
            cell_height: 0,
            studio: false,
            adaptive_slot: None,
            saved_rows: [None; 5],
            compact_pane: None,
            inspector_cols: None,
            mode_focus: [ModuleId::Stack; 2],
            compact_scroll: [None; 2],
            preview_expanded: false,
            audio_active: false,
            editor_active: false,
            ops_active: false,
            preview_rows,
            native_preview_rows: None,
            preview_resize: None,
            ops_rows,
            fold_rows,
            last: None,
        }
    }

    #[cfg(feature = "terminal-graphics")]
    pub fn native_mode(&mut self, width: Option<u32>, commander: bool, active: usize) {
        let slot = width.map(|w| usize::from(commander) + 2 * usize::from(w <= 780));
        self.compact_pane = (slot == Some(3)).then_some(active);
        if self.adaptive_slot != slot {
            self.preview_resize = None;
            self.saved_rows[self.adaptive_slot.unwrap_or(4)] = self.native_preview_rows;
            if self.adaptive_slot.is_none() && self.saved_rows[..4].iter().all(Option::is_none) {
                self.saved_rows[..4].fill(self.native_preview_rows);
            }
            self.native_preview_rows = self.saved_rows[slot.unwrap_or(4)];
            self.adaptive_slot = slot;
        }
    }

    pub fn commander_scroll(
        &mut self,
        pane: usize,
        listing: u64,
        cursor: usize,
        top: usize,
        rows: usize,
    ) -> usize {
        let saved = &mut self.compact_scroll[pane];
        let compact = self.compact_pane.is_some();
        let clamped = starcore::list::clamp_scroll(cursor, top, rows);
        // Track even a compact view that initially fits. A later cursor
        // move past its last row is navigation, not a resize adjustment.
        let wide = match saved.take() {
            Some(anchor) if (listing, cursor, top)
                == (anchor.listing, anchor.cursor, anchor.compact) => anchor.wide,
            Some(_) => clamped,
            None => top,
        };
        if compact {
            *saved = Some(CompactScroll { listing, cursor, wide, compact: clamped });
            clamped
        } else if wide != top {
            starcore::list::clamp_scroll(cursor, wide, rows)
        } else {
            clamped
        }
    }

    pub fn switch_view_focus(&mut self, from_commander: bool) {
        self.preview_resize = None;
        if self.adaptive_slot.is_some() {
            // Refresh must not clamp the restored scroll against the
            // departing view's file capacity before the next solve.
            self.last = None;
            self.mode_focus[usize::from(from_commander)] = self.focus();
            self.focus_set(self.mode_focus[usize::from(!from_commander)]);
        } else {
            self.focus_set(ModuleId::Stack);
        }
    }

    pub fn balance_controls(&self) -> bool {
        self.outline && (self.adaptive_slot.is_some() || !self.studio)
    }

    /// `queued` is how many entries are in the operations queue, for
    /// OPERATIONS' open height. Whether an op is currently running changes
    /// no height: the module stays at whatever height focus already gives
    /// it, and draws the progress bar on its one summary line instead of a
    /// queue count.
    pub fn regions(&mut self, full: Rect, pad: (u16, u16), queued: u16) -> Option<&Regions> {
        if !self.outline || !self.preview_open || self.audio_active || self.editor_active {
            self.preview_expanded = false;
        }
        let area = inset(full, pad);
        if self.last.as_ref().is_some_and(|last| last.area != area) {
            self.preview_resize = None;
        }
        let extra = starcore::chrome::frame::extra_rows();
        let gap = extra / 2;
        let gutters = gap * 2;
        let collapsed_rows = COLLAPSED_ROWS + extra;
        let desk = self.desk && self.native_rack && extra > 0;
        let min_rows = if desk {
            // A file pane at its floor over a folded preview: the queue only
            // opens where there is room for it.
            STACK_MIN_ROWS + extra + collapsed_rows + gap + 2 + self.tab_rows
        } else {
            MIN_ROWS + 3 * extra + gutters
        };
        let adaptive = self.adaptive_slot.is_some() && desk;
        let min_cols = if adaptive { 36 } else { MIN_COLS };
        if area.width < min_cols || area.height < min_rows {
            self.last = None;
            return None;
        }

        // The status line first, off the bottom, because it is never hidden,
        // never focused and never resized.
        let status_rows = if !adaptive && self.native_rack && self.outline && !self.studio
            && queued == 0 && !self.ops_active && area.height >= 36 {
            4
        } else if self.native_rack || extra > 0 { 2 } else { 1 };
        let status = Rect {
            y: area.y + area.height - status_rows,
            height: status_rows,
            ..area
        };
        let sidebar = self.workspace_sidebar
            && !self.outline
            && self.native_rack
            && self.tabs_visible
            && if desk {
                area.width >= MIN_COLS + 24
            } else {
                area.width >= 124 && area.height >= 40
            };
        let tab_rows = if self.tabs_visible && !sidebar {
            self.tab_rows
                .clamp(1, area.height.saturating_sub(min_rows).saturating_add(1))
        } else {
            0
        };
        let tabs = self.tabs_visible.then(|| {
            if sidebar {
                Rect::new(area.x, area.y, 22, area.height - status_rows)
            } else {
                Rect::new(area.x, area.y, area.width, tab_rows)
            }
        });
        let body = Rect {
            x: area.x + if sidebar { 24 } else { 0 },
            width: area.width.saturating_sub(if sidebar { 24 } else { 0 }),
            y: area.y + tab_rows,
            height: area.height - status_rows - tab_rows,
        };

        if self.native_rack && extra > 0 {
            // Native modules form full-width rows. An empty queue has neither
            // allocation nor focus/hit geometry; transient worker activity
            // also counts as work even though it is not a queued file op.
            let has_work = queued > 0 || self.ops_active;
            let stack_floor = STACK_MIN_ROWS + extra;
            let ops = if has_work {
                if self.outline && self.focus() != ModuleId::Operations {
                    2
                } else if body.height >= 42 {
                    14
                } else {
                    6
                }
            } else {
                0
            };
            let gaps = gap * if has_work { 2 } else { 1 };
            let ops = ops.min(
                body.height
                    .saturating_sub(stack_floor + collapsed_rows + gaps),
            );
            // Keep this bottom edge independent of Preview's requested height,
            // so a divider drag exchanges rows with the browser without drift.
            // Use every available logical row. Reserving an eighth of the
            // grid made CORE stretch the remaining file rows over the same
            // pixel area, adding padding around the fixed-size filenames.
            let logical_height = body.height;
            let available = logical_height.saturating_sub(stack_floor + ops + gaps);
            let default_rows = if adaptive {
                logical_height * 2 / 5
            } else if self.outline && !self.studio {
                let tall = u32::from(area.height) * u32::from(self.cell_height) > 1050;
                (u32::from(logical_height) * if tall { 66 } else { 57 } / 100) as u16
            } else if self.outline {
                logical_height / 2
            } else {
                logical_height * 2 / 5
            };
            let requested = if !self.preview_open {
                collapsed_rows
            } else if self.editor_active || self.preview_expanded {
                available
            } else if self.audio_active {
                collapsed_rows + 9
            } else {
                self.native_preview_rows
                    .map(|r| r.saturating_add(collapsed_rows))
                    .unwrap_or(default_rows.max(collapsed_rows))
            };
            let preview_rows = requested.min(available).max(collapsed_rows);
            let stack_rows = logical_height.saturating_sub(preview_rows + ops + gaps);
            let preview = Node::pane(ModuleId::Preview).height(Size::fixed(preview_rows));
            let preview = if self.preview_open {
                preview
            } else {
                preview
                    .visibility(Visibility::Collapsed)
                    .compact(Size::fill(1), Size::fixed(collapsed_rows))
            };
            let operations = Node::pane(ModuleId::Operations)
                .height(Size::fixed(ops))
                .focus(FocusPolicy::Direct)
                .visibility(if has_work {
                    Visibility::Expanded
                } else {
                    Visibility::Hidden
                });
            let browser_height = |rows: u16| {
                if !self.outline || self.cell_height == 0 {
                    return rows;
                }
                let content = u32::from(rows.saturating_sub(3)) * u32::from(self.cell_height);
                let pitch = u32::from(BALANCE_ROW_PX);
                ((content + pitch / 2) / pitch + 3).max(11).min(u32::from(rows)) as u16
            };
            // Keep the preference when a small viewport or expanded media
            // temporarily needs the full-width preview.
            if self.adaptive_slot == Some(0) && self.preview_open && !self.preview_expanded
                && !self.audio_active && !self.editor_active && self.native_preview_rows != Some(u16::MAX)
                && body.width >= 72
            {
                let max = body.width - gap - 40;
                let cols = self.inspector_cols.unwrap_or((u32::from(body.width) * 36 / 100) as u16)
                    .clamp(28, max);
                let side = Node::row(vec![
                    Node::pane(ModuleId::Stack),
                    Node::pane(ModuleId::Preview).width(Size::fixed(cols)),
                ]).gap(gap);
                let rows = body.height.saturating_sub(ops + gap);
                let browser = browser_height(rows);
                let logical = Rect { height: body.height - (rows - browser), ..body };
                self.finish(Node::column(vec![side, operations]).gap(gap), logical, area, status, tabs);
                self.last.as_mut().unwrap().browser_spare = rows - browser;
                return self.last.as_ref();
            }
            if !adaptive && self.studio && self.outline && self.preview_open && !self.preview_expanded
                && !self.audio_active && self.native_preview_rows != Some(u16::MAX)
                && body.width >= 100 && body.height.saturating_sub(ops + gap) >= 2 * stack_floor + 1
            {
                let files = Node::pane(ModuleId::Stack)
                    .width(Size::fixed((body.width / 5 * 2).max(48)));
                let side = Node::row(vec![files, Node::pane(ModuleId::Preview)]).gap(gap);
                let tree = Node::column(vec![side, operations]).gap(gap);
                self.finish(tree, body, area, status, tabs);
                return self.last.as_ref();
            }
            // Keep the Preview allocation in terminal rows. Only the file
            // browser uses the study's 32px pitch, with one logical row per
            // entry for scrolling, drag targets and keyboard navigation.
            let browser_rows = browser_height(stack_rows);
            let balance_max_rows = (self.outline && self.cell_height > 0 && self.preview_open
                && !self.editor_active && !self.audio_active).then(|| {
                let smallest_preview = collapsed_rows + MIN_RESIZE_ROWS;
                browser_height(stack_rows + preview_rows.saturating_sub(smallest_preview))
            });
            let tree = Node::column(vec![
                Node::pane(ModuleId::Stack).height(Size::fixed(browser_rows)),
                preview,
                operations,
            ])
            .gap(gap);
            let logical_body = Rect::new(
                body.x,
                body.y,
                body.width,
                browser_rows + preview_rows + ops + gaps,
            );
            self.finish(tree, logical_body, area, status, tabs);
            if let Some(regions) = &mut self.last {
                regions.browser_spare = stack_rows.saturating_sub(browser_rows);
                regions.balance_max_rows = balance_max_rows;
            }
            return self.last.as_ref();
        }

        // Everyone at their floor is the baseline; `room` is how much taller
        // than that the body is. The `MIN_ROWS` check above guarantees this
        // does not underflow.
        let stack_min = if self.audio_active || self.editor_active {
            8 + extra
        } else {
            STACK_MIN_ROWS + extra
        }
        .saturating_sub(tab_rows);
        let ops_floor = if extra > 0 { 2 } else { collapsed_rows };
        let room = body
            .height
            .saturating_sub(gutters + stack_min + collapsed_rows + ops_floor);

        // OPERATIONS only grows while focused, and then it is served first:
        // focusing it is asking to see the queue, and a queue that could not
        // open because the preview had the room was the first thing a real
        // terminal showed to be wrong.
        let ops_desired = if extra == 0 && (queued > 1 || self.ops_active) {
            // One entry of the queue already shows on the folded line.
            queued
                .max(if self.ops_active { 2 } else { 1 })
                .min(self.ops_rows)
                .saturating_sub(1)
        } else {
            0
        };

        // PREVIEW takes what it asked for, but never more than half the room
        // while the stack has focus: at thirty rows the room is nine, and a
        // preview of ten pinned the listing to its seven-row floor, which
        // made a roomy terminal feel like the smallest one allowed.
        let preview_desired = if extra > 0 {
            if self.preview_open {
                self.native_preview_rows
                    .unwrap_or_else(|| self.preview_rows.min(room / 2))
            } else {
                0
            }
        } else if self.editor_active {
            room
        } else if self.audio_active {
            9 // 13 outer rows: border + header + ten-row player body.
        } else if !self.preview_open {
            0
        } else {
            self.native_preview_rows
                .unwrap_or_else(|| self.preview_rows.min(room / 2))
        };
        if self.studio && !self.native_rack && self.preview_open && !self.audio_active
            && body.width >= 100
            && body.height.saturating_sub(ops_floor + ops_desired + 1) >= 2 * STACK_MIN_ROWS + 1
        {
            let files = Node::pane(ModuleId::Stack)
                .width(Size::fixed((body.width / 5 * 2).max(48)));
            let side = Node::row(vec![files, Node::pane(ModuleId::Preview)]).gap(1);
            let operations = Node::pane(ModuleId::Operations)
                .height(Size::fixed(ops_floor + ops_desired))
                .focus(FocusPolicy::Direct);
            self.finish(Node::column(vec![side, operations]).gap(1), body, area, status, tabs);
            return self.last.as_ref();
        }
        let preview = Node::pane(ModuleId::Preview)
            .height(Size::bounded(
                collapsed_rows,
                collapsed_rows.saturating_add(preview_desired),
                collapsed_rows.saturating_add(preview_desired),
            ))
            .priority(if self.audio_active { 3 } else { 1 });
        let preview = if self.preview_open {
            preview
        } else {
            preview
                .visibility(Visibility::Collapsed)
                .compact(Size::fill(1), Size::fixed(collapsed_rows))
        };
        let tree = Node::column(vec![
            Node::pane(ModuleId::Stack).height(Size::fill(stack_min)),
            preview,
            Node::pane(ModuleId::Operations)
                .height(Size::bounded(
                    ops_floor,
                    ops_floor.saturating_add(ops_desired),
                    ops_floor.saturating_add(ops_desired),
                ))
                .priority(2)
                .focus(FocusPolicy::Direct),
        ])
        .gap(gap);
        self.finish(tree, body, area, status, tabs);
        self.last.as_ref()
    }

    fn finish(
        &mut self,
        tree: Node<ModuleId>,
        body: Rect,
        area: Rect,
        status: Rect,
        tabs: Option<Rect>,
    ) {
        let panes = tree
            .layout(body)
            .expect("unique, bounded application pane tree");
        let modules = COLUMN.map(|id| panes.rect_of(id).unwrap_or_default());
        self.focus.reconcile(&panes);
        self.last = Some(Regions {
            area,
            studio: modules[ModuleId::Preview.index()].x > modules[ModuleId::Stack.index()].x && (self.studio || self.adaptive_slot == Some(0)),
            adaptive: self.adaptive_slot.is_some(),
            compact_pane: self.compact_pane,
            modules,
            browser_spare: 0,
            balance_max_rows: None,
            panes,
            status,
            audio_active: self.audio_active && self.preview_open,
            desk: self.desk && self.native_rack,
            workspace_sidebar: self.workspace_sidebar
                && tabs.is_some_and(|r| r.width < area.width && r.height > self.tab_rows),
            tabs,
        });
    }

    /// Begin from the painted allocation, never from a configured preference.
    pub fn begin_preview_resize(&mut self, y: i32, row_pixels: i32) -> bool {
        let Some(regions) = &self.last else {
            return false;
        };
        if regions.studio {
            if !regions.adaptive { return false; }
            let cols = regions.rect_of(ModuleId::Preview).width;
            let max = cols + regions.rect_of(ModuleId::Stack).width.saturating_sub(40);
            self.preview_resize = Some(
                ResizeCapture::new(y, cols, 28, max, ResizeEdge::Leading)
                    .step(row_pixels.clamp(1, i32::from(u16::MAX)) as u16),
            );
            return true;
        }
        let extra = starcore::chrome::frame::extra_rows();
        let rows = regions
            .rect_of(ModuleId::Preview)
            .height
            .saturating_sub(COLLAPSED_ROWS + extra);
        let floor = STACK_MIN_ROWS + extra;
        let max_rows = rows.saturating_add(
            regions
                .rect_of(ModuleId::Stack)
                .height
                .saturating_add(regions.browser_spare)
                .saturating_sub(floor),
        );
        self.preview_resize = Some(
            ResizeCapture::new(y, rows, MIN_RESIZE_ROWS, max_rows, ResizeEdge::Leading)
                .step(row_pixels.clamp(1, i32::from(u16::MAX)) as u16),
        );
        true
    }

    pub fn resize_preview(&mut self, y: i32) -> bool {
        let Some(capture) = self.preview_resize else {
            return false;
        };
        let rows = capture.size_at(y);
        if self.last.as_ref().is_some_and(|r| r.adaptive && r.studio) {
            return self.inspector_cols.replace(rows) != Some(rows);
        }
        let changed = self.native_preview_rows != Some(rows);
        self.preview_expanded = false;
        self.native_preview_rows = Some(rows);
        changed
    }

    pub fn focus(&self) -> ModuleId {
        self.focus.active().unwrap_or(ModuleId::Stack)
    }

    /// Focus a module. Focusing PREVIEW opens it -- a module you are about to
    /// read is a module you can see.
    pub fn focus_set(&mut self, m: ModuleId) {
        if m == ModuleId::Preview {
            self.preview_open = true;
        }
        self.focus.request(m);
    }

    pub fn focus_next(&mut self) {
        self.step_focus(true);
    }

    pub fn focus_prev(&mut self) {
        self.step_focus(false);
    }

    fn step_focus(&mut self, forward: bool) {
        let next = if let Some(last) = &self.last {
            self.focus.step(&last.panes, forward)
        } else {
            self.focus
                .step_in(&[ModuleId::Stack, ModuleId::Preview], forward)
        };
        if let Some(next) = next {
            self.focus_set(next);
        }
    }

    /// `i`: open PREVIEW if it was folded; fold it, landing focus on the
    /// stack, if it was open and focused. Folding it while it is open but
    /// not the one in focus leaves focus wherever it already was -- there is
    /// nothing to land, because nothing was looking at it.
    pub fn toggle_preview(&mut self) {
        if self.preview_open {
            self.preview_open = false;
            if self.focus() == ModuleId::Preview {
                self.focus.request(ModuleId::Stack);
            }
        } else {
            self.preview_open = true;
        }
    }

    /// Whether `m` is drawing more than its one folded line right now.
    pub fn is_open(&self, m: ModuleId) -> bool {
        match m {
            ModuleId::Stack => true,
            ModuleId::Preview => self.preview_open,
            ModuleId::Operations => {
                self.focus() == ModuleId::Operations
                    || self.ops_active
                    || self.last.as_ref().is_some_and(|r| {
                        r.rect_of(ModuleId::Operations).height
                            > COLLAPSED_ROWS + starcore::chrome::frame::extra_rows()
                    })
            }
        }
    }
}

/// Shrink a rect by the configured padding, never past nothing.
fn inset(area: Rect, pad: (u16, u16)) -> Rect {
    let (x, y) = pad;
    let width = area.width.saturating_sub(x.saturating_mul(2));
    let height = area.height.saturating_sub(y.saturating_mul(2));
    if width == 0 || height == 0 {
        return Rect {
            width: 0,
            height: 0,
            ..area
        };
    }
    Rect {
        x: area.x + x,
        y: area.y + y,
        width,
        height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "terminal-graphics")]
    #[test]
    fn compact_scroll_only_reverses_geometry_changes() {
        let mut layout = LayoutState::new(10, 6, 2);
        layout.native_mode(Some(780), true, 0);
        assert_eq!(layout.commander_scroll(0, 1, 7, 0, 4), 4);
        assert_eq!(layout.commander_scroll(1, 2, 3, 0, 4), 0);
        assert_eq!(layout.commander_scroll(1, 2, 4, 0, 4), 1);
        layout.native_mode(Some(1500), true, 0);
        assert_eq!(layout.commander_scroll(0, 1, 7, 4, 9), 0);
        assert_eq!(layout.commander_scroll(1, 2, 4, 1, 9), 1);

        layout.native_mode(Some(780), true, 0);
        assert_eq!(layout.commander_scroll(0, 1, 7, 0, 4), 4);
        layout.native_mode(Some(1500), true, 0);
        assert_eq!(layout.commander_scroll(0, 3, 7, 4, 9), 4);
    }

    #[test]
    fn outline_expands_the_queue_only_on_focus() {
        let _padding = starcore::chrome::frame::padding_scope(true);
        let mut layout = LayoutState::new(10, 8, 3);
        layout.native_rack = true;
        layout.desk = true;
        layout.outline = true;
        let area = Rect::new(0, 0, 140, 50);
        for (focus, rows) in [(ModuleId::Stack, 2), (ModuleId::Operations, 14), (ModuleId::Preview, 2)] {
            layout.focus_set(focus);
            let regions = layout.regions(area, (0, 0), 3).unwrap();
            assert_eq!(regions.rect_of(ModuleId::Operations).height, rows);
            assert_eq!(regions.rect_of(ModuleId::Preview).width, area.width);
        }
    }

    #[test]
    fn native_rows_collapse_and_expanded_content_keeps_full_width() {
        let _padding = starcore::chrome::frame::padding_scope(true);
        let mut layout = LayoutState::new(10, 8, 3);
        layout.native_rack = true;
        layout.tabs_visible = true;
        layout.tab_rows = 5;
        let area = Rect::new(0, 0, 160, 60);
        let open = layout.regions(area, (0, 0), 3).unwrap().clone();
        assert!(open.rect_of(ModuleId::Operations).y >= open.rect_of(ModuleId::Preview).bottom());
        assert_eq!(open.rect_of(ModuleId::Preview).width, area.width);
        assert_eq!(open.rect_of(ModuleId::Operations).width, area.width);
        layout.preview_open = false;
        let closed = layout.regions(area, (0, 0), 3).unwrap().clone();
        assert!(closed.rect_of(ModuleId::Preview).height < open.rect_of(ModuleId::Preview).height);
        layout.preview_open = true;
        layout.native_preview_rows = Some(u16::MAX);
        let expanded = layout.regions(area, (0, 0), 3).unwrap();
        assert_eq!(expanded.rect_of(ModuleId::Preview).width, area.width);
        assert!(expanded.rect_of(ModuleId::Operations).y > expanded.rect_of(ModuleId::Preview).y);
        layout.native_preview_rows = None;
        layout.audio_active = true;
        assert_eq!(
            layout
                .regions(area, (0, 0), 3)
                .unwrap()
                .rect_of(ModuleId::Preview)
                .width,
            area.width
        );
        layout.audio_active = false;
        layout.editor_active = true;
        assert_eq!(
            layout
                .regions(area, (0, 0), 3)
                .unwrap()
                .rect_of(ModuleId::Preview)
                .width,
            area.width
        );
    }
    use proptest::prelude::*;

    fn state() -> LayoutState {
        LayoutState::new(10, 6, 6)
    }

    #[test]
    fn native_operations_row_appears_for_work_and_releases_its_geometry_when_cleared() {
        let _padding = starcore::chrome::frame::padding_scope(true);
        let mut layout = state();
        layout.native_rack = true;
        for width in [80, 160] {
            let area = Rect::new(0, 0, width, 60);
            let idle = layout.regions(area, (0, 0), 0).unwrap().clone();
            assert!(idle.rect_of(ModuleId::Operations).is_empty());
            for (queued, active) in [(1, false), (0, true), (12, true)] {
                layout.ops_active = active;
                let busy = layout.regions(area, (0, 0), queued).unwrap().clone();
                let operations = busy.rect_of(ModuleId::Operations);
                assert!(!operations.is_empty());
                assert_eq!(operations.width, area.width);
                assert!(operations.y >= busy.rect_of(ModuleId::Preview).bottom());
                layout.focus_set(ModuleId::Operations);
                layout.ops_active = false;
                let cleared = layout.regions(area, (0, 0), 0).unwrap().clone();
                assert!(cleared.rect_of(ModuleId::Operations).is_empty());
                assert_ne!(layout.focus(), ModuleId::Operations);
                assert_eq!(
                    cleared.rect_of(ModuleId::Stack),
                    idle.rect_of(ModuleId::Stack)
                );
                assert_eq!(
                    cleared.rect_of(ModuleId::Preview),
                    idle.rect_of(ModuleId::Preview)
                );
            }
        }
    }

    #[test]
    fn native_preview_focus_never_changes_height_and_manual_size_survives_clamping() {
        let _padding = starcore::chrome::frame::padding_scope(true);
        let mut layout = state();
        for rows in [None, Some(2), Some(20), Some(500)] {
            layout.native_preview_rows = rows;
            for height in [40, 60, 100] {
                let area = Rect::new(0, 0, 120, height);
                layout.focus_set(ModuleId::Stack);
                let before = layout.regions(area, (0, 0), 0).unwrap().clone();
                layout.focus_set(ModuleId::Preview);
                assert_eq!(&before, layout.regions(area, (0, 0), 0).unwrap());
                assert_eq!(layout.native_preview_rows, rows);
            }
        }
    }

    #[test]
    fn native_operations_do_not_resize_panes_as_work_starts_or_finishes() {
        let _chrome = starcore::chrome::frame::padding_scope(true);
        let mut layout = state();
        let area = Rect::new(0, 0, 160, 60);
        let idle = layout.regions(area, (1, 0), 0).cloned().unwrap();
        for (active, count) in [(true, 1), (true, 12), (false, 12), (false, 0)] {
            layout.ops_active = active;
            assert_eq!(layout.regions(area, (1, 0), count).unwrap(), &idle);
        }
        layout.focus_set(ModuleId::Operations);
        assert_eq!(layout.regions(area, (1, 0), 12).unwrap(), &idle);
    }

    #[test]
    fn native_gutters_separate_panes_and_do_not_capture_clicks() {
        let _chrome = starcore::chrome::frame::padding_scope(true);
        let mut layout = state();
        let regions = layout
            .regions(Rect::new(0, 0, 100, MIN_ROWS + 8), (0, 0), 0)
            .cloned()
            .unwrap();
        let stack = regions.rect_of(ModuleId::Stack);
        let preview = regions.rect_of(ModuleId::Preview);
        let operations = regions.rect_of(ModuleId::Operations);
        assert_eq!(preview.y, stack.bottom() + 1);
        assert_eq!(operations.y, preview.bottom() + 1);
        assert_eq!(operations.bottom(), regions.status.y);
        assert_eq!(regions.hit(stack.x, stack.bottom()), None);
        let left = pane_rect(stack, 0);
        let right = pane_rect(stack, 1);
        assert_eq!(right.x, left.right() + 2);
        assert_eq!(right.right(), stack.right());
        assert!(!left.contains((left.right(), left.y).into()));
        assert!(!right.contains((left.right(), left.y).into()));
    }

    fn min_height(m: ModuleId) -> u16 {
        match m {
            ModuleId::Stack => STACK_MIN_ROWS,
            ModuleId::Preview | ModuleId::Operations => COLLAPSED_ROWS,
        }
    }

    /// The property the whole module rests on: the modules cover the body
    /// exactly, top to bottom, each of them the full width. A gap is a cell
    /// nothing redraws, which keeps whatever was there last; an overlap is
    /// two modules writing the same cell in an order nobody chose.
    #[test]
    fn the_modules_tile_the_body_from_top_to_bottom() {
        for width in [59u16, 60, 61, 100, 200] {
            for height in [20u16, 21, 22, 30, 60] {
                for focus in COLUMN {
                    for preview_open in [false, true] {
                        for queued in [0u16, 2, 9] {
                            let mut s = state();
                            s.focus_set(focus);
                            s.preview_open = preview_open;
                            let full = Rect::new(0, 0, width, height);
                            let Some(r) = s.regions(full, (0, 0), queued).cloned() else {
                                assert!(
                                    width < MIN_COLS || height < MIN_ROWS,
                                    "{width}x{height} refused to lay out"
                                );
                                continue;
                            };

                            let mut y = r.area.y;
                            for m in COLUMN {
                                let rect = r.rect_of(m);
                                assert_eq!(rect.x, r.area.x, "{m:?} at {width}x{height}");
                                assert_eq!(rect.width, r.area.width, "{m:?} at {width}x{height}");
                                assert_eq!(rect.y, y, "{m:?} at {width}x{height} is not stacked");
                                assert!(
                                    rect.height >= min_height(m),
                                    "{m:?} is {rect:?}, below its floor"
                                );
                                y += rect.height;
                            }
                            assert_eq!(y, r.status.y, "the stack does not reach the status line");
                            assert_eq!(r.status.height, 1);
                            assert_eq!(r.status.y, r.area.y + r.area.height - 1);
                        }
                    }
                }
            }
        }
    }

    /// Below the floor there is no layout at all, and the caller draws one
    /// line saying so.
    #[test]
    fn a_terminal_below_the_floor_gets_nothing() {
        for (w, h) in [(59u16, 30u16), (60, 20), (40, 8), (0, 0)] {
            let mut s = state();
            let r = s.regions(Rect::new(0, 0, w, h), (0, 0), 3);
            assert!(r.is_none(), "{w}x{h} laid out");
            assert!(s.last.is_none());
            // And the next frame at a workable size recovers.
            assert!(s.regions(Rect::new(0, 0, 100, 30), (0, 0), 3).is_some());
        }
    }

    /// Padding comes off the outside and the floor is measured after it, so
    /// a padded sixty-four-column terminal is a sixty-column layout.
    #[test]
    fn padding_is_taken_before_the_floor_is_measured() {
        let mut s = state();
        let r = s
            .regions(Rect::new(0, 0, MIN_COLS + 4, MIN_ROWS + 2), (2, 1), 3)
            .cloned()
            .expect("60x21 left");
        assert_eq!(r.area, Rect::new(2, 1, MIN_COLS, MIN_ROWS));

        let mut s = state();
        assert!(
            s.regions(Rect::new(0, 0, MIN_COLS + 3, MIN_ROWS + 2), (2, 1), 3)
                .is_none(),
            "59 columns after padding is below the floor"
        );
    }

    /// Whatever anybody asks for, the stack keeps its minimum.
    #[test]
    fn the_stack_never_drops_below_its_minimum() {
        for height in MIN_ROWS..=60 {
            for focus in COLUMN {
                for queued in [0u16, 5, 200] {
                    let mut s = state();
                    s.focus_set(focus);
                    let r = s
                        .regions(Rect::new(0, 0, 100, height), (0, 0), queued)
                        .cloned()
                        .unwrap();
                    assert!(
                        r.rect_of(ModuleId::Stack).height >= STACK_MIN_ROWS,
                        "{height} rows, focus {focus:?}, queued {queued}"
                    );
                }
            }
        }
    }

    /// At the floor every module is exactly its own minimum.
    #[test]
    fn at_the_floor_every_module_is_its_minimum() {
        assert_eq!(MIN_ROWS, 21);
        let mut s = state();
        let r = s
            .regions(Rect::new(0, 0, MIN_COLS, MIN_ROWS), (0, 0), 50)
            .cloned()
            .unwrap();
        assert_eq!(r.rect_of(ModuleId::Stack).height, STACK_MIN_ROWS);
        assert_eq!(r.rect_of(ModuleId::Preview).height, COLLAPSED_ROWS);
        assert_eq!(r.rect_of(ModuleId::Operations).height, COLLAPSED_ROWS);
        assert_eq!(COLLAPSED_ROWS, 4);
        assert_eq!(STACK_MIN_ROWS, 12);
    }

    #[test]
    fn operations_allocation_is_independent_of_focus() {
        let mut s = state();
        let area = Rect::new(0, 0, 100, 40);
        let original = s.regions(area, (0, 0), 9).unwrap().clone();
        assert!(s.is_open(ModuleId::Operations));
        for focus in COLUMN {
            s.focus_set(focus);
            let r = s.regions(area, (0, 0), 9).unwrap();
            for pane in COLUMN {
                assert_eq!(r.rect_of(pane), original.rect_of(pane));
            }
        }
    }

    #[test]
    fn active_work_expands_operations_without_changing_focus() {
        let mut s = state();
        s.ops_active = true;
        let area = Rect::new(0, 0, 100, 30);
        let r = s.regions(area, (0, 0), 1).cloned().unwrap();
        assert_eq!(s.focus(), ModuleId::Stack);
        assert!(s.is_open(ModuleId::Operations));
        assert!(r.rect_of(ModuleId::Operations).height > COLLAPSED_ROWS);
        s.ops_active = false;
        let r = s.regions(area, (0, 0), 1).cloned().unwrap();
        assert_eq!(r.rect_of(ModuleId::Operations).height, COLLAPSED_ROWS);
        s.ops_active = true;
        let r = s
            .regions(Rect::new(0, 0, MIN_COLS, MIN_ROWS), (0, 0), 1)
            .cloned()
            .unwrap();
        assert_eq!(r.rect_of(ModuleId::Operations).height, COLLAPSED_ROWS);
    }

    /// At thirty rows the room is nine: the preview gets four of it, the
    /// stack the other five, and a focused queue of three opens fully.
    #[test]
    fn a_thirty_row_terminal_shares_the_room_between_the_stack_and_the_preview() {
        let mut s = state();
        s.focus_set(ModuleId::Stack);
        let full = Rect::new(0, 0, 100, 30);
        let r = s.regions(full, (0, 0), 0).cloned().unwrap();
        assert_eq!(r.rect_of(ModuleId::Preview).height, COLLAPSED_ROWS + 4);
        assert_eq!(r.rect_of(ModuleId::Stack).height, STACK_MIN_ROWS + 5);

        s.focus_set(ModuleId::Operations);
        let r = s.regions(full, (0, 0), 3).cloned().unwrap();
        assert_eq!(
            r.rect_of(ModuleId::Operations).height,
            COLLAPSED_ROWS + 2,
            "a focused queue opens before the preview is served"
        );
    }

    /// PREVIEW open and unfocused grows to `preview_rows`; open and focused
    /// it grows to as much as half the body.
    #[test]
    fn the_preview_takes_half_the_body_when_focused() {
        let mut s = state();
        s.focus_set(ModuleId::Stack);
        let full = Rect::new(0, 0, 100, 60);
        let r = s.regions(full, (0, 0), 0).cloned().unwrap();
        assert_eq!(
            r.rect_of(ModuleId::Preview).height,
            COLLAPSED_ROWS + s.preview_rows,
            "unfocused and open, capped at preview_rows"
        );

        s.focus_set(ModuleId::Preview);
        let r = s.regions(full, (0, 0), 0).cloned().unwrap();
        let body_height = COLLAPSED_ROWS + s.preview_rows;
        assert_eq!(
            r.rect_of(ModuleId::Preview).height,
            body_height,
            "focus preserves the allocated preview height"
        );
        assert_eq!(
            r.rect_of(ModuleId::Preview).height,
            COLLAPSED_ROWS + s.preview_rows
        );
    }

    /// Focusing PREVIEW opens it; folding it while it has focus lands focus
    /// on the stack.
    #[test]
    fn focusing_preview_opens_it_and_toggling_it_lands_on_the_stack() {
        let mut s = state();
        s.preview_open = false;
        s.focus_set(ModuleId::Preview);
        assert!(s.preview_open);
        assert_eq!(s.focus(), ModuleId::Preview);

        s.toggle_preview();
        assert!(!s.preview_open);
        assert_eq!(s.focus(), ModuleId::Stack);

        // Toggling it open again does not move focus.
        s.focus_set(ModuleId::Operations);
        s.toggle_preview();
        assert!(s.preview_open);
        assert_eq!(s.focus(), ModuleId::Operations);
    }

    #[test]
    fn focus_next_and_prev_cycle_browser_and_preview() {
        let mut s = state();
        assert_eq!(s.focus(), ModuleId::Stack);
        s.focus_next();
        assert_eq!(s.focus(), ModuleId::Preview);
        s.focus_next();
        assert_eq!(s.focus(), ModuleId::Stack);
        s.focus_prev();
        assert_eq!(s.focus(), ModuleId::Preview);
        s.focus_prev();
        assert_eq!(s.focus(), ModuleId::Stack);
        s.focus_set(ModuleId::Operations);
        s.focus_next();
        assert_eq!(s.focus(), ModuleId::Stack);
        s.focus_set(ModuleId::Operations);
        s.focus_prev();
        assert_eq!(s.focus(), ModuleId::Preview);
    }

    #[test]
    fn hit_testing_answers_the_module_that_was_drawn() {
        let mut s = state();
        let r = s
            .regions(Rect::new(0, 0, 100, 30), (0, 0), 3)
            .cloned()
            .unwrap();
        for m in COLUMN {
            let rect = r.rect_of(m);
            assert_eq!(r.hit(rect.x, rect.y), Some(m));
            assert_eq!(
                r.hit(rect.x + rect.width - 1, rect.y + rect.height - 1),
                Some(m)
            );
        }
        assert_eq!(
            r.hit(r.status.x, r.status.y),
            None,
            "the status is not a module"
        );
    }

    #[test]
    fn audio_reserves_compact_or_full_body_without_hiding_browser() {
        let mut s = state();
        s.audio_active = true;
        for focus in COLUMN {
            s.focus_set(focus);
            for (height, body_height) in [(21, 5), (26, 10), (40, 10)] {
                let r = s.regions(Rect::new(0, 0, 60, height), (0, 0), 100).unwrap();
                assert_eq!(
                    header::body(r.rect_of(ModuleId::Preview)).height,
                    body_height
                );
                assert!(r.rect_of(ModuleId::Stack).height >= 8);
                assert!(r.rect_of(ModuleId::Operations).height >= COLLAPSED_ROWS);
                assert_eq!(r.status.bottom(), height);
            }
        }
    }

    /// What the state's invariants are, stated once: focus is always one of
    /// the three modules, and a focused PREVIEW is always open -- there is no
    /// sequence of focus changes and toggles that leaves the reader looking
    /// at a fold with the keyboard behind it.
    #[derive(Debug, Clone, Copy)]
    enum Op {
        FocusSet(usize),
        FocusNext,
        FocusPrev,
        TogglePreview,
    }

    proptest! {
        #[test]
        fn focus_and_toggle_sequences_hold_the_invariants(ops in proptest::collection::vec(
            prop_oneof![
                (0usize..3).prop_map(Op::FocusSet),
                Just(Op::FocusNext),
                Just(Op::FocusPrev),
                Just(Op::TogglePreview),
            ],
            0..40,
        )) {
            let mut s = state();
            for op in ops {
                match op {
                    Op::FocusSet(i) => s.focus_set(COLUMN[i]),
                    Op::FocusNext => s.focus_next(),
                    Op::FocusPrev => s.focus_prev(),
                    Op::TogglePreview => s.toggle_preview(),
                }
                prop_assert!(COLUMN.contains(&s.focus()), "{:?} is not a module", s.focus());
                if s.focus() == ModuleId::Preview {
                    prop_assert!(s.preview_open, "a focused preview is folded");
                }
            }
        }
    }
}
