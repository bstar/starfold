//! Scenes for the period desktops: OS/2 Warp 4 and NeXTSTEP.
//!
//! The rack's scenes lay their controls out in terminal cells. These lay them
//! out in pixels -- a menu bar, a toolbar, a column list, a status bar -- and
//! only come back to cells for the rows the controller scrolls and clicks:
//! list rows stay on the cell rows `panels::stack::split` gives, and every
//! control's pixel box is turned into the cells that cover it for its hit.
use super::*;
#[path = "balance.rs"]
mod balance;
#[path = "tiles.rs"]
mod tiles;
use crate::ui::desk::{self, Desk, FONT, MENU, SMALL};
use crate::fold::sort::SortKey;

/// The margin the desktop keeps around its controls and inside its wells:
/// the window's edge to a control, a well's bevel to its text.
const PAD: u16 = 10;
/// Width of the sort direction mark in a list column header.
const SORT_MARK: u16 = 8;
/// The space between two controls in a row, and between a toolbar and the
/// list under it.
const SPACE: u16 = 6;
/// A push button's height wherever the rows leave room for it.
const BUTTON: u16 = 22;
const OUTLINE_BUTTON: u16 = 32;
/// A strip word button's pixel hit: this, then the word's index.
pub(crate) const WORD_HIT: &str = "word:";

/// A pane's title strip, however tall its row is.
const STRIP: u16 = 24;
/// Space reserved for the local renderer's CPU/GPU indicator.
const BADGE: u16 = 56;
/// STAR/CORE's badge colour.
const BADGE_FILL: starcore::theme::color::Rgb = starcore::theme::color::Rgb {
    r: 0x20,
    g: 0x24,
    b: 0x2b,
};

/// A file list's row height in a preview tree, which has no cells to follow.
const TREE_ROW: u16 = 20;
/// One level of a tree's indentation.
const TREE_STEP: u16 = 16;

impl Canvas<'_> {
    /// The cells a pixel box covers on `rows` rows starting at `row`.
    pub(super) fn cells(&self, px: R, row: u16, rows: u16) -> Rect {
        let width = u32::from(self.surface.width.max(1));
        let columns = u32::from(self.rect.width);
        let start = (u32::from(px.x) * columns / width) as u16;
        let end = ((u32::from(px.x) + u32::from(px.width)) * columns).div_ceil(width) as u16;
        let end = end.min(self.rect.width);
        Rect::new(
            self.rect.x + start.min(end),
            row,
            end.saturating_sub(start),
            rows,
        )
    }

    /// The pixel rows of one cell row, across the whole surface.
    fn band(&self, row: u16) -> (u16, u16) {
        let px = self.pixels(Rect::new(self.rect.x, row, self.rect.width, 1));
        (px.y, px.height)
    }

    /// The pixel columns a pane's contents keep to: one cell in from each
    /// side, so a scroller's cells end exactly on the well's edge.
    fn sides(&self) -> (u16, u16) {
        let r = self.rect;
        if r.width < 4 {
            return (0, self.surface.width);
        }
        let left = self.pixels(Rect::new(r.x + 1, r.y, 1, 1)).x;
        let right = self.pixels(Rect::new(r.right() - 1, r.y, 1, 1)).x;
        (left, right.max(left))
    }

    fn push_button(
        &mut self,
        d: &Desk,
        px: R,
        text: &str,
        hit: RackHit,
        pressed: bool,
        (row, rows): (u16, u16),
    ) {
        d.button(&mut self.surface, px, text, pressed);
        let cells = self.cells(px, row, rows);
        self.hits.push((cells, hit));
    }

    /// Related actions share one border and short separators. Each boundary
    /// belongs to exactly one action, including at fractional cell widths.
    fn action_group(&mut self, d: &Desk, area: R, actions: &[(&str, RackHit, u16)], rows: (u16, u16)) {
        if actions.is_empty() || area.height < 8 || area.width < 6 {
            return;
        }
        d.button_face(&mut self.surface, area, false);
        let mut x = area.x;
        let cells = self.cells(area, rows.0, rows.1);
        let mut left = cells.x;
        for (i, &(label, hit, width)) in actions.iter().enumerate() {
            if i != 0 && area.height > 12 {
                self.surface.fill(
                    R::new(x, area.y + 6, 1, area.height.saturating_sub(12)),
                    &rack::hex(d.shadow), 0,
                );
            }
            let face = R::new(x, area.y, width, area.height);
            desk::label_centered(&mut self.surface, face, label, d.ink, FONT, false);
            x += width;
            let right = self.cells(face, rows.0, rows.1).right();
            self.hits.push((Rect::new(left, cells.y, right - left, cells.height), hit));
            left = right;
        }
    }

    /// The title strip of a pane that has a header row.
    pub(super) fn strip_rect(&self) -> R {
        let (left, right) = self.sides();
        let (y, height) = self.band(self.rect.y + 1);
        R::new(
            left,
            y.saturating_sub(1),
            right - left,
            (height + 2).min(STRIP),
        )
    }
}

/// The menu bar's height in a pane whose first content row is row three.
fn menu_height(placements: &[Placement], pane: Rect, cell: (u16, u16)) -> u16 {
    let rows = pixel_bounds(Rect::new(pane.x, pane.y, pane.width, 3), cell, placements);
    MENU.min(rows.height).max(8)
}

type Placement = starcore::terminal_graphics::placement::Placement;

// Balance paints the divider in the last column of the left surface.
// Draw in coordinates relative to that pixel, clipping to each pane.
fn swap_control(c: &mut Canvas<'_>, d: &Desk, menu: u16, center: i32, hovered: bool) {
    if menu < 26 { return; }
    let width = i32::from(c.surface.width);
    let strip = |x: i32, y, w: i32, h| {
        let start = (center + x).clamp(0, width);
        let end = (center + x + w).clamp(0, width);
        R::new(start as u16, y, (end - start) as u16, h)
    };
    let mid = menu / 2;
    let rose = d.title;
    let ink = rack::hex(if hovered { rose } else { rose.mix(d.face, 0.20) });
    if hovered {
        let bg = rack::hex(d.face.mix(rose, 0.16));
        let h = (menu - 8).min(32);
        for dy in 0..h {
            let inset = match dy.min(h - dy - 1) { 0 => 4, 1 => 2, 2 | 3 => 1, _ => 0 };
            c.surface.fill(strip(-18 + inset, mid - h / 2 + dy, 37 - 2 * inset, 1), &bg, 0);
        }
    }
    for (y, direction) in [(mid - 4, 1), (mid + 3, -1)] {
        c.surface.fill(strip(-8, y, 17, 2), &ink, 0);
        for i in 1..=3 {
            for row in [y - i, y + i] {
                let tip = strip(direction * (7 - i32::from(i)) - i32::from(direction < 0), row, 2, 2);
                if tip.width > 0 {
                    c.surface.fill(tip, &ink, 1);
                }
            }
        }
    }
    let hit = c.cells(strip(-18, 0, 37, menu), c.rect.y, 2);
    c.hits.push((hit, RackHit::SwapPanes));
}

/// The two segments share a single track. Snap their common edge to one
/// controller column so the selected segment never steals its neighbor's hit.
fn view_switch(c: &mut Canvas<'_>, d: &Desk, menu: u16, commander: bool, start: u16, end: u16, cue: Option<Instant>) {
    let h = menu.saturating_sub(12).min(28);
    let labels = ["Single", "Commander"];
    let widths = labels.map(|label| desk::width(label, SMALL, false) + 44);
    let compact = end.saturating_sub(start) < widths.iter().sum();
    let widths = if compact { [36, 36] } else { widths };
    let total = widths[0] + widths[1];
    if h < 14 || end.saturating_sub(start) < total { return; }
    let y = (menu - h) / 2;
    let x = end - total;
    let track = R::new(x, y, total, h);
    c.surface.fill(track, &rack::hex(d.field), 6);
    let cells = c.cells(track, c.rect.y, 2);
    let split = c.cells(R::new(x, y, widths[0], h), c.rect.y, 2).right();
    for (i, label) in labels.into_iter().enumerate() {
        let active = commander == (i == 1);
        let left = if i == 0 { x } else { x + widths[0] };
        let r = R::new(left + 2, y + 2, widths[i] - 4, h - 4);
        if active {
            c.surface.fill(r, &rack::hex(desk::graphite(0x30353a)), 3);
            c.surface.nodes.push(Primitive::Border{rect:r,color:rack::hex(desk::graphite(0x454b51)),radius:3});
            if let Some(start) = cue {
                let remaining = 128 - start.elapsed().as_millis().min(128) as u32;
                let width = (u32::from(r.width) * remaining / 128) as u16;
                if width > 0 {
                    c.surface.fill(R::new(r.x + (r.width - width) / 2, y + h - 2, width, 2),
                        &rack::hex(d.title), 0);
                }
            }
        }
        let color = if active { d.select_ink } else { d.dim };
        let icon = if compact { left + (widths[i] - 14) / 2 } else { left + 12 };
        let top = y + (h - 10) / 2;
        c.surface.fill(R::new(icon, top, 14, 10), &rack::hex(color), 2);
        c.surface.fill(R::new(icon + 1, top + 1, 12, 8), &rack::hex(if active { desk::graphite(0x30353a) } else { d.field }), 1);
        if i == 1 {
            c.surface.fill(R::new(icon + 6, top, 2, 10), &rack::hex(color), 0);
        }
        if !compact {
            desk::label(&mut c.surface, R::new(icon + 22, y, widths[i] - 36, h), label, color, SMALL, false);
        }
        let (a, b) = if i == 0 { (cells.x, split) } else { (split, cells.right()) };
        c.hits.push((Rect::new(a, cells.y, b - a, cells.height), RackHit::View(i == 1)));
    }
}

/// One piece of the menu bar. The bar runs across the sidebar and every file
/// pane; `left` and `right` say which of its words this piece carries.
fn menu_bar(
    c: &mut Canvas<'_>,
    d: &Desk,
    menu: u16,
    hotkeys: bool,
    rows: u16,
    left: bool,
    right: bool,
) {
    let width = c.surface.width;
    let text = menu.saturating_sub(2);
    if left {
        let mut x = if d.outline() { 16 } else { PAD };
        for (label, hit) in [
            ("Places", RackHit::Word(panels::Word::Places)),
            ("Filter", RackHit::Word(panels::Word::Filter)),
            ("Actions", RackHit::Word(panels::Word::Actions)),
        ] {
            let mnemonic = match hit {
                RackHit::Word(word) if hotkeys => word.mnemonic().map(|(_, index)| index),
                _ => None,
            };
            let drawn = d.menu_word(&mut c.surface, (x, 0), text, label, mnemonic, d.ink);
            if drawn == 0 {
                break;
            }
            let cells = c.cells(
                R::new(x.saturating_sub(6), 0, drawn + 12, text),
                c.rect.y,
                rows,
            );
            c.hits.push((cells, hit));
            x += drawn + if d.outline() { 28 } else { 20 };
        }
    }
    if right {
        let (_, edge) = c.sides();
        let w = desk::width("Help", FONT, false);
        if edge > w + PAD {
            let x = edge - w - 2;
            d.menu_word(&mut c.surface, (x, 0), text, "Help", None, d.ink);
            let cells = c.cells(R::new(x.saturating_sub(6), 0, w + 12, text), c.rect.y, rows);
            c.hits.push((cells, RackHit::Action(Action::Help)));
        }
    }
    d.groove(&mut c.surface, 0, menu.saturating_sub(2), width);
}

/// `"PREVIEW · notes.txt"` as a window title: `"Preview - notes.txt"`.
fn window_title(title: &str) -> String {
    let (head, rest) = title.split_once(" · ").unwrap_or((title, ""));
    let head = if head.contains('/') {
        head.to_string()
    } else {
        let mut chars = head.chars();
        chars
            .next()
            .map(|first| {
                first
                    .to_uppercase()
                    .chain(chars.flat_map(char::to_lowercase))
                    .collect()
            })
            .unwrap_or_default()
    };
    if rest.is_empty() {
        head
    } else {
        format!("{head} - {rest}")
    }
}

/// A pane whose contents still come from cells: a title strip over a well.
#[allow(clippy::too_many_arguments)]
pub(super) fn pane(
    scene: &Scene,
    rect: Rect,
    title: &str,
    words: &[panels::Word],
    colors: &Colors,
    cell: (u16, u16),
    hotkeys: bool,
    focused: bool,
    plain: &str,
    d: Desk,
) -> Component {
    use starcore::chrome::header::{self, Word as _};
    let mut c = Canvas::new(rect, cell, colors, &scene.placements);
    let (width, height) = (c.surface.width, c.surface.height);
    let (left, right) = c.sides();
    let mut strip = c.strip_rect();
    if d.outline() && title.starts_with("PREVIEW") && rect.height >= 6 {
        strip = R::new(0, 0, width, c.band(rect.y + 3).0.saturating_sub(2).min(44));
    }
    // AMP paints its own cabinet, header and all; it stands on the window
    // face with no strip of ours above it.
    let player = title.starts_with("STAR/AMP");
    let slots = if player {
        Vec::new()
    } else {
        header::slots(rect, words)
    };
    // A strip's words are buttons as the toolbar's are: as tall, as wide for
    // their labels, packed from the close box leftward with the toolbar's
    // gap. They are hit by their pixels, not the cells of the words' slots.
    let tall = strip.height.saturating_sub(6).max(8);
    let top = strip.y + (strip.height - tall) / 2;
    let button = BUTTON.min(strip.height.saturating_sub(2)).max(8);
    let button_top = strip.y + (strip.height - button) / 2;
    let close = slots
        .iter()
        .any(|(word, _)| *word == panels::Word::Close)
        .then(|| R::new((strip.x + strip.width).saturating_sub(tall + 4), top, tall, tall));
    let mut buttons = Vec::new();
    let mut limit = close.map_or(strip.x + strip.width - 2, |r| r.x.saturating_sub(SPACE));
    for (word, _) in slots.iter().rev().filter(|(word, _)| *word != panels::Word::Close) {
        // A cell header pads some words with spaces; a button's face is its
        // padding, so it measures and draws the word alone.
        let label = word.word().trim().to_string();
        let want = desk::width(&label, FONT, false) + 24;
        if limit < strip.x + want + 2 {
            break;
        }
        let x = limit - want;
        buttons.push((*word, label, R::new(x, button_top, want, button)));
        limit = x.saturating_sub(SPACE);
    }
    let first = buttons
        .last()
        .map(|(_, _, r)| r.x)
        .or(close.map(|r| r.x))
        .unwrap_or(strip.x + strip.width);
    let reserve = (strip.x + strip.width).saturating_sub(first.saturating_sub(SPACE + 4));
    if d.outline() && title.starts_with("PREVIEW · ") && strip.width.saturating_sub(reserve) >= 180 && strip.height >= 14 {
        let name = title.trim_start_matches("PREVIEW · ");
        d.strip(&mut c.surface, strip, "", focused, reserve);
        d.file_icon(&mut c.surface, strip.x+10, strip.y+(strip.height-14)/2, name);
        let label = desk::width("PREVIEW", SMALL, true) + 12;
        desk::label(&mut c.surface, R::new(strip.x+34, strip.y, label, strip.height),
            "PREVIEW", if focused { d.title } else { d.dim }, SMALL, true);
        desk::label(&mut c.surface, R::new(strip.x+34+label, strip.y,
            strip.width.saturating_sub(reserve+34+label), strip.height), name, d.ink, FONT, true);
    } else if !player {
        d.strip(
            &mut c.surface,
            strip,
            &window_title(title),
            focused,
            reserve,
        );
    }
    if d.outline() && title.starts_with("PREVIEW") && width >= 64
        && !scene.placements.iter().any(|p| p.source.y == rect.y && p.source.x < rect.x)
    {
        c.surface.fill(R::new((width - 48) / 2, 0, 48, 3), &rack::hex(d.dim), 1);
    }
    if let Some(r) = close {
        // Flush right, where a window's own close box sits.
        let r = d.close(&mut c.surface, r);
        c.surface.hits.push(starcore::native_surface::HitRegion {
            rect: r,
            action: "close".into(),
        });
    }
    for (word, label, r) in buttons {
        let face = if d.outline() { r } else { d.button_face(&mut c.surface, r, false) };
        let text = desk::width(&label, FONT, false);
        let lead = word.word().chars().take_while(|c| c.is_whitespace()).count();
        let mnemonic = word
            .mnemonic()
            .filter(|_| hotkeys)
            .and_then(|(_, index)| index.checked_sub(lead as u16));
        d.menu_word(
            &mut c.surface,
            (
                face.x + face.width.saturating_sub(text) / 2,
                face.y.saturating_sub(1),
            ),
            face.height + 1,
            &label,
            mnemonic,
            d.ink,
        );
        if let Some(index) = words.iter().position(|w| *w == word) {
            c.surface.hits.push(starcore::native_surface::HitRegion {
                rect: r,
                action: format!("{WORD_HIT}{index}"),
            });
        }
    }
    if rect.width > 4 && rect.height > 4 && !player {
        let (top, _) = c.band(rect.y + 3);
        let well = R::new(
            left,
            top.saturating_sub(2),
            right - left,
            height.saturating_sub(top.saturating_sub(2) + 4),
        );
        if d.outline() {
            c.surface.fill(well, &rack::hex(d.field), 8);
        } else {
            d.sink(&mut c.surface, well, d.field);
        }
        let inner = desk::inset(well, d.edge());
        let body = Rect::new(rect.x + 1, rect.y + 2, rect.width - 2, rect.height - 3);
        let summary = title
            .starts_with("PREVIEW")
            .then(|| panels::preview::body(rect).y);
        let clip = |px: R| -> R {
            let x = px.x.max(inner.x);
            let y = px.y.max(inner.y);
            let x1 = (px.x + px.width).min(inner.x + inner.width);
            let y1 = (px.y + px.height).min(inner.y + inner.height);
            R::new(x, y, x1.saturating_sub(x), y1.saturating_sub(y))
        };
        let mut labels = Vec::new();
        for span in &scene.spans {
            if span.y < body.y || span.y >= body.bottom() {
                continue;
            }
            let mut x = span.x;
            let mut start = None;
            let mut end = 0;
            let mut column = 0;
            for (byte, cluster) in starcore::wrap::clusters(&span.text) {
                let w = starcore::wrap::width_of(cluster);
                if x >= body.x && x + w <= body.right() {
                    if start.is_none() {
                        start = Some(byte);
                        column = x;
                    }
                    end = byte + cluster.len();
                }
                x = x.saturating_add(w);
            }
            let Some(start) = start else {
                continue;
            };
            let text = &span.text[start..end];
            // The cells' own panel colour is the well; only a span that
            // states another background is painted.
            if !span.background.eq_ignore_ascii_case(plain) {
                let background =
                    clip(c.pixels(Rect::new(column, span.y, starcore::wrap::width_of(text), 1)));
                if background.width > 0 && background.height > 0 {
                    c.surface.fill(background, &span.background, 0);
                }
            }
            let text = text.trim_end_matches(' ');
            // Tree rules and a cell scrollbar's blocks are drawn as shapes.
            if text.is_empty()
                || text.trim_start().starts_with(['│', '├', '└', '─'])
                || text
                    .trim_start()
                    .chars()
                    .all(|c| matches!(c, '\u{2580}'..='\u{259f}' | '┃' | '║'))
            {
                continue;
            }
            let lead = text.len() - text.trim_start_matches(' ').len();
            let column = if Some(span.y) == summary {
                body.x + 1
            } else {
                column + lead as u16
            };
            let mut px = c.pixels(Rect::new(
                column,
                span.y,
                body.right().saturating_sub(column),
                1,
            ));
            // Cells start one column in; the rest of the margin is pixels.
            let cell_inset = px.x.saturating_sub(inner.x);
            let shift = PAD.saturating_sub(cell_inset.min(PAD)).min(px.width);
            px.x += shift;
            px.width -= shift;
            px.y += SPACE / 2;
            let px = clip(px);
            labels.push((
                px,
                text.trim_start_matches(' '),
                &span.foreground,
                span.bold,
                Some(span.y) == summary,
            ));
        }
        for (px, text, foreground, bold, sans) in labels {
            if px.width == 0 || px.height == 0 {
                continue;
            }
            c.surface.nodes.push(Primitive::Text {
                rect: px,
                text: text.into(),
                color: if sans {
                    rack::hex(d.dim)
                } else {
                    foreground.clone()
                },
                size: if sans { FONT } else { 12 },
                bold,
                mono: !sans,
            });
        }
    }
    let _ = width;
    Component::Surface {
        rect: rect.into(),
        surface: c.surface,
    }
}

/// A directory preview: dotted connectors, folders and documents.
pub(in crate::ui::app) fn tree(
    rows: &[String],
    scroll: usize,
    size: (u16, u16),
    d: &Desk,
) -> (Surface, usize, usize) {
    let (width, height) = size;
    let visible = usize::from(height / TREE_ROW).clamp(1, 128);
    let scroll = scroll.min(rows.len().saturating_sub(visible));
    let mut s = Surface::new(width, height, rack::hex(d.field)).with_bundled_ui_text();
    let line_color = rack::hex(d.shadow);
    // Dots cost a node each; a deep, tall tree falls back to solid lines
    // rather than run past the surface's node limit. Every row still to come
    // needs its icon, its name and a solid line for each level.
    let budget = 4000usize.saturating_sub(visible * 20);
    let stroke = |s: &mut Surface, x: u16, y: u16, len: u16, vertical: bool| {
        if x >= width || y >= height {
            return;
        }
        let len = if vertical {
            len.min(height - y)
        } else {
            len.min(width - x)
        };
        if s.nodes.len() > budget {
            let rect = if vertical {
                R::new(x, y, 1, len)
            } else {
                R::new(x, y, len, 1)
            };
            s.fill(rect, &line_color, 0);
            return;
        }
        let from = if vertical { y } else { x };
        for at in (from..from + len).filter(|at| at % 2 == 0) {
            let rect = if vertical {
                R::new(x, at, 1, 1)
            } else {
                R::new(at, y, 1, 1)
            };
            s.fill(rect, &line_color, 0);
        }
    };
    for (index, line) in rows.iter().skip(scroll).take(visible).enumerate() {
        let y = index as u16 * TREE_ROW;
        if y + TREE_ROW > height {
            break;
        }
        let chars: Vec<char> = line.chars().collect();
        let mut at = 0;
        let mut x = SPACE;
        let mut branched = false;
        while !branched && at + 4 <= chars.len() {
            let group: String = chars[at..at + 4].iter().collect();
            let center = x + 7;
            match group.as_str() {
                "│   " => stroke(&mut s, center, y, TREE_ROW, true),
                "    " => {}
                "├── " => {
                    stroke(&mut s, center, y, TREE_ROW, true);
                    stroke(&mut s, center, y + TREE_ROW / 2, 9, false);
                    branched = true;
                }
                "└── " => {
                    stroke(&mut s, center, y, TREE_ROW / 2 + 1, true);
                    stroke(&mut s, center, y + TREE_ROW / 2, 9, false);
                    branched = true;
                }
                _ => break,
            }
            at += 4;
            x += TREE_STEP;
        }
        let rest: String = chars[at..].iter().collect();
        if !branched {
            // A notice or "Empty directory": words, not an entry.
            desk::label(
                &mut s,
                R::new(PAD.min(width), y, width.saturating_sub(PAD * 2), TREE_ROW),
                rest.trim(),
                d.dim,
                FONT,
                false,
            );
            continue;
        }
        let (icon, name) = rest.split_once(' ').unwrap_or(("", rest.as_str()));
        let folder = icon == "▸";
        if folder {
            d.folder(&mut s, x + 2, y + 3);
        } else {
            d.document(&mut s, x + 2, y + 3);
        }
        let name = if folder {
            name.replacen('/', "", 1)
        } else {
            name.to_string()
        };
        let text = x + 22;
        if text < width {
            desk::label(
                &mut s,
                R::new(text, y, width - text, TREE_ROW),
                name,
                d.ink,
                FONT,
                false,
            );
        }
    }
    (s, scroll, visible)
}

/// A scroller's trough and knob, drawn over the cells its track is grabbed by.
pub(in crate::ui::app) fn scroller(
    track: Rect,
    thumb: starcore::chrome::scrollbar::Thumb,
    d: &Desk,
    cell: (u16, u16),
    placements: &[Placement],
) -> Component {
    // A file list records a two-cell track. The other panes' tracks are one
    // cell on the well's right edge and are widened to match.
    let own = track.width >= 2;
    let wide = if own {
        track
    } else {
        Rect::new(track.x.saturating_sub(1), track.y, 2, track.height)
    };
    // A pane's own track stops short of its well at both ends: a row for the
    // summary above, a row of padding below. Its trough runs the whole well.
    let pane = placements
        .iter()
        .filter(|p| !own && p.overlay.is_none() && p.source.height >= 6)
        .map(|p| Rect::new(p.source.x, p.source.y, p.source.width, p.source.height))
        .find(|r| r.contains((track.x, track.y).into()) && track.bottom() <= r.bottom());
    let wide = match pane {
        Some(r) => Rect::new(wide.x, r.y + 2, wide.width, r.height - 2),
        None => wide,
    };
    let bounds = pixel_bounds(wide, cell, placements);
    let (width, height) = (bounds.width.max(1), bounds.height.max(1));
    let mut s = Surface::new(width, height, "transparent".into()).with_physical_text();
    let edge = d.edge().min(width / 2);
    let left = own && d.scroller_left();
    // The well's bevel runs down the scroller's outer side.
    let x = if left { edge } else { 0 };
    let w = width - edge;
    // The well starts two pixels above its first row and ends four short of
    // the pane, as `pane` draws it.
    let (top, bottom) = match pane {
        Some(r) => {
            let first = pixel_bounds(Rect::new(wide.x, r.y + 3, 1, 1), cell, placements);
            let top = (first.y.saturating_sub(bounds.y) + d.edge()).saturating_sub(2);
            (
                top.min(height - 1),
                height.saturating_sub(4 + d.edge()).max(top + 1),
            )
        }
        None => (0, height),
    };
    if !d.outline() {
        d.trough(&mut s, R::new(x, top, w, bottom - top));
        let line = if left { x + w - 1 } else { x };
        s.fill(R::new(line, top, 1, bottom - top), &rack::hex(d.shadow), 0);
    }
    let knob = pixel_bounds(
        Rect::new(wide.x, track.y + thumb.start, wide.width, thumb.len.max(1)),
        cell,
        placements,
    );
    let y = knob.y.saturating_sub(bounds.y).clamp(top, bottom - 1);
    let h = knob.height.min(bottom - y);
    let (kx, kw) = if left { (x, w - 1) } else { (x + 1, w - 1) };
    let pad = u16::from(d.scroller_left());
    if d.outline() {
        let width = width.min(5);
        s.fill(R::new(s.width - width, y, width, h), &rack::hex(d.list.mix(d.dim, 0.32)), 2);
    } else {
        d.knob(
            &mut s,
            R::new(
                kx + pad,
                y + pad,
                kw.saturating_sub(pad * 2),
                h.saturating_sub(pad * 2),
            ),
        );
    }
    Component::Surface {
        rect: wide.into(),
        surface: s,
    }
}

impl App {
    /// The file pane, or both of Commander's.
    pub(super) fn desk_files(
        &mut self,
        scene: &mut Scene,
        regions: &Regions,
        cell: (u16, u16),
        d: Desk,
        hits: &mut Vec<(Rect, RackHit)>,
        breadcrumb_hits: &mut Vec<(Rect, usize, PathBuf)>,
    ) {
        use panels::stack::{Kind, Mark};
        let stack = regions.rect_of(ModuleId::Stack);
        let palette = self.theme.rack.clone();
        let hotkeys = self.native_header_hotkeys(ModuleId::Stack);
        let panes = if self.commander { 2 } else { 1 };
        let mut tracks = Vec::new();
        let mut tile_hits = Vec::new();
        for pane in 0..panes {
            let rect = if self.commander {
                regions.pane(pane)
            } else {
                stack
            };
            if rect.is_empty() { continue; }
            let mut c = Canvas::new(rect, cell, &palette, &scene.placements);
            let height = c.surface.height;
            let menu = if d.outline() {
                pixel_bounds(Rect::new(rect.x, rect.y, rect.width, 3), cell, &scene.placements).height.clamp(8, OUTLINE_MENU_HEIGHT as u16)
            } else {
                menu_height(&scene.placements, rect, cell)
            };
            let balance = d.outline() && (!regions.studio || regions.adaptive);
            if balance {
                self.balance_toolbar(&mut c, &d, menu, pane);
                if self.commander && regions.compact_pane.is_none() && c.surface.width >= 48 {
                    let center = if pane == 0 { i32::from(c.surface.width) - 1 } else { -1 };
                    swap_control(&mut c, &d, menu, center, self.graphical.as_ref().unwrap().swap_hovered);
                }
            } else {
                menu_bar(
                    &mut c,
                    &d,
                    menu,
                    hotkeys,
                    2,
                    pane == 0 && !regions.workspace_sidebar,
                    pane + 1 == panes,
                );
            }
            if d.outline() && !balance && pane + 1 == panes {
                let start = if pane == 0 {
                    ["Places", "Filter", "Actions"].iter().map(|s| desk::width(s, FONT, false) + 28).sum::<u16>() + 16
                } else { PAD };
                let mut start = start;
                if self.commander && c.sides().1.saturating_sub(start) >= 124 {
                    swap_control(&mut c, &d, menu, i32::from(start) + 18, self.graphical.as_ref().unwrap().swap_hovered);
                    start += 44;
                }
                let label = if self.layout.studio { "Studio" } else { "Balance" };
                let width = desk::width("Balance", FONT, false) + 30;
                let reserved = desk::width("Help", FONT, false) + 24 + 72 + 12;
                if c.sides().1 >= start + width + reserved && menu >= 26 {
                    let h = (menu - 12).min(30);
                    let face = R::new(start, (menu - 2 - h) / 2, width, h);
                    c.push_button(&d, face, label, RackHit::Action(Action::ToggleLayout), self.layout.studio, (rect.y, 2));
                    start += width + 12;
                }
                let end = c.sides().1.saturating_sub(desk::width("Help", FONT, false) + 24);
                view_switch(&mut c, &d, menu, self.commander, start, end, None);
            }
            let mut view = if self.commander {
                self.pane_view(pane)
            } else {
                self.stack_view()
            };
            if balance {
                // Focus may be in Preview while a file still owns it.
                view.focused = !self.commander || pane == self.active_pane;
            }
            let body = starcore::chrome::frame::body(rect, &panels::words(ModuleId::Stack));
            let split = panels::stack::split(body, view.crumbs.len(), view.fold_rows);
            let list = split.list;
            let (left, right) = c.sides();
            if list.height < 3 || right < left + 160 {
                c.finish(scene, hits);
                continue;
            }
            for span in &scene.spans {
                if split.crumbs.contains((span.x, span.y).into()) {
                    let px = c.pixels(Rect::new(span.x, span.y, split.crumbs.right() - span.x, 1));
                    desk::label(
                        &mut c.surface,
                        px,
                        span.text.trim_end(),
                        d.dim,
                        SMALL,
                        false,
                    );
                }
            }

            // The toolbar: Up, the path in a sunken field, then the actions.
            let (band_y, band_height) = c.band(split.rule.y);
            // Directly under the menu bar the toolbar is centred between its
            // groove and the list, whatever the rows' own heights are.
            let under_menu = split.rule.y == rect.y + 3 && band_y + band_height > menu + 16;
            let path = if self.commander {
                &self.panes[pane].dir
            } else {
                &self.view.active_dir
            };
            // The pane's title strip, over its toolbar: blue while the pane
            // has the focus, as the preview's is.
            let titled = list.y >= split.rule.y + 3;
            let button = if d.outline() { OUTLINE_BUTTON } else { BUTTON };
            let (tool_y, tall, tool_rows) = if titled {
                let top = if under_menu { menu } else { band_y };
                let (last_y, last_height) = c.band(list.y - 2);
                let space = (last_y + last_height).saturating_sub(top);
                let strip_height = if d.outline() {
                    // When short on space, trim the title before the control faces.
                    space.saturating_sub(button + 14).clamp(20, 30)
                } else {
                    STRIP
                };
                let strip = R::new(left, top + 2, right - left, strip_height.min(space / 2));
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string());
                d.strip(
                    &mut c.surface,
                    strip,
                    &format!("Files - {name}"),
                    self.layout.focus() == ModuleId::Stack
                        && (!self.commander || pane == self.active_pane),
                    0,
                );
                let below = strip.y + strip.height;
                let rest = (last_y + last_height).saturating_sub(below);
                let tall = button.min(rest.saturating_sub(if d.outline() { 12 } else { 4 }));
                let rows = if under_menu {
                    (split.rule.y, 2)
                } else {
                    (split.rule.y + 1, 1)
                };
                (below + (rest - tall) / 2, tall, rows)
            } else if under_menu {
                let space = band_y + band_height - menu;
                // The buttons keep their height; a tight row gives up its
                // margins first.
                let tall = button.min(space.saturating_sub(4));
                (menu + (space - tall) / 2, tall, (split.rule.y - 1, 2))
            } else {
                let tall = button.min(band_height.saturating_sub(1));
                (
                    band_y + (band_height.saturating_sub(1) - tall) / 2,
                    tall,
                    (split.rule.y, 1),
                )
            };
            let wide = |text: &str| {
                let measured = desk::width(text, FONT, false) + 24;
                if d.outline() { (measured + 6).max(if text == "Up" { 54 } else { 70 }) } else { measured }
            };
            let mut tools = vec![
                ("Copy", RackHit::Pane(pane, Action::Yank), false),
                ("Paste", RackHit::Pane(pane, Action::Paste), false),
                ("Move", RackHit::Pane(pane, Action::QueueMove), false),
                (
                    "Hidden",
                    RackHit::Word(panels::Word::Hidden),
                    self.view.show_hidden,
                ),
            ];
            let mut nav = vec![("Up", Action::Pop)];
            let mut up = wide("Up");
            let gap = if d.outline() { 10 } else { SPACE };
            let span = |tools: &[(&str, RackHit, bool)]| -> u16 {
                tools.iter().map(|(text, _, _)| wide(text) + gap).sum()
            };
            let available = right.saturating_sub(left);
            if d.outline() {
                for (name, action) in [("Home", Action::GoHome), ("Reload", Action::Reload)] {
                    let next = up + wide(name);
                    if next + gap + 140 + span(&tools) > available { break; }
                    nav.push((name, action));
                    up = next;
                }
            }
            while !tools.is_empty() && up + gap + 140 + span(&tools) > available {
                tools.pop();
            }
            let mut x = left;
            let slot = if self.commander { pane + 1 } else { 0 };
            let grid = balance && available >= 220 && self.graphical.as_ref().unwrap().grid[slot];
            let field = if balance {
                let right = if available >= 220 {right-62} else {right};
                let per_pane_filter = self.commander && available >= 360;
                let w = if per_pane_filter {
                    (available / 4).clamp(96, 174)
                } else { 0 };
                let head_y = c.band(list.y - 1).0;
                if head_y > menu {
                    c.surface.fill(R::new(0, menu, c.surface.width, head_y-menu),
                        &rack::hex(d.list.mix(d.face, 0.6)), 0);
                }
                if available >= 220 {
                    for (i, tiles) in [true, false].into_iter().enumerate() {
                        let x = right + i as u16 * 30;
                        let face = R::new(x, tool_y, 28, tall);
                        let active = grid == tiles;
                        if active {
                            c.surface.fill(face, &rack::hex(desk::graphite(0x30353a)), 3);
                        }
                        let ink = rack::hex(if active {d.select_ink} else {d.dim});
                        let y = tool_y + tall.saturating_sub(12)/2;
                        if tiles {
                            for n in 0..4 {
                                c.surface.nodes.push(Primitive::Border {
                                    rect:R::new(x+8+n%2*7,y+n/2*7,5,5),color:ink.clone(),radius:1,
                                });
                            }
                        } else {
                            for n in 0..3 {
                                c.surface.fill(R::new(x+7,y+1+n*4,2,2),&ink,0);
                                c.surface.fill(R::new(x+11,y+1+n*4,10,1),&ink,0);
                            }
                        }
                        c.hits.push((c.cells(face, tool_rows.0, tool_rows.1), RackHit::Grid(slot,tiles)));
                    }
                }
                if view.focused {
                    c.surface.fill(R::new(0,tool_y+tall,c.surface.width,1),&rack::hex(desk::graphite(0x808b95)),0);
                }
                let back = if available >= 360 { 28 } else { 0 };
                if back != 0 {
                    let face = R::new(6,tool_y,back,tall);
                    balance::navigation_arrow(&mut c.surface, face, balance::Direction::Left, d.ink);
                    c.hits.push((c.cells(face,tool_rows.0,tool_rows.1),RackHit::Pane(pane,Action::Back)));
                }
                let up = R::new(4 + back, tool_y, balance::LABEL_X - 8, tall);
                balance::navigation_arrow(&mut c.surface, up, balance::Direction::Up, d.ink);
                c.hits.push((c.cells(up, tool_rows.0, tool_rows.1), RackHit::Pane(pane, Action::Pop)));
                if per_pane_filter {
                    let h = tall.min(26);
                    let face = R::new(right - w - PAD, tool_y+(tall-h)/2, w, h);
                    c.surface.fill(face, &rack::hex(d.field), 4);
                    let ink = if self.panes[pane].filter.is_empty() { d.dim } else { d.title };
                    c.surface.nodes.push(Primitive::Border{rect:face,color:rack::hex(d.shadow),radius:4});
                    let query = &self.panes[pane].filter;
                    desk::label(&mut c.surface, R::new(face.x+8,face.y,w-16,h),
                        if query.is_empty() {"Filter files"} else {query.as_str()}, ink, 11, false);
                    c.hits.push((c.cells(face, tool_rows.0, tool_rows.1),
                        RackHit::Pane(pane, Action::Filter)));

                }
                let start = balance::LABEL_X + back - (PAD - 2);
                R::new(start, tool_y, right.saturating_sub(start + w + PAD), tall)
            } else if d.outline() {
                let nav: Vec<_> = nav.into_iter().map(|(name, action)| {
                    (name, RackHit::Pane(pane, action), wide(name).min(available))
                }).collect();
                let nav_width = nav.iter().map(|item| item.2).sum::<u16>();
                c.action_group(&d, R::new(x, tool_y, nav_width, tall), &nav, tool_rows);
                x += nav_width + gap;

                // Hidden is a persistent choice, separate from file operations.
                let hidden = (tools.len() == 4).then(|| tools.pop().unwrap());
                let end = if let Some((name, hit, active)) = hidden {
                    let at = right - wide(name);
                    c.push_button(&d, R::new(at, tool_y, wide(name), tall), name, hit, active, tool_rows);
                    at - gap
                } else { right };
                let actions: Vec<_> = tools.into_iter().map(|(name, hit, _)| {
                    (name, hit, wide(name))
                }).collect();
                let w = actions.iter().map(|item| item.2).sum::<u16>();
                c.action_group(&d, R::new(end - w, tool_y, w, tall), &actions, tool_rows);
                let field = R::new(x, tool_y, end.saturating_sub(w + gap + x), tall);
                if field.width >= 4 && field.height >= 4 {
                    c.surface.fill(field, &rack::hex(d.shadow), 5);
                    c.surface.fill(R::new(x + 1, tool_y + 1, field.width - 2, tall - 2), &rack::hex(d.field), 4);
                }
                field
            } else {
                c.push_button(&d, R::new(x, tool_y, up, tall), "Up", RackHit::Pane(pane, Action::Pop), false, tool_rows);
                x += up + gap;
                let field = R::new(x, tool_y, right.saturating_sub(x + span(&tools)), tall);
                x = field.x + field.width + gap;
                for (text, hit, pressed) in tools {
                    c.push_button(&d, R::new(x, tool_y, wide(text), tall), text, hit, pressed, tool_rows);
                    x += wide(text) + gap;
                }
                d.sink(&mut c.surface, field, d.field);
                field
            };
            // The well's light lower edge runs into its white fill, so the
            // white reads a pixel deeper than the frame: the text box starts a
            // pixel lower to sit in the middle of what is seen.
            let inner = R::new(
                field.x + PAD - 2,
                field.y + 2,
                field.width.saturating_sub(PAD * 2 - 4),
                field.height.saturating_sub(2),
            );
            let editing = (pane == self.active_pane)
                .then_some(self.filter.as_ref())
                .flatten();
            let query = editing
                .filter(|_| !balance)
                .map(|input| {
                    let mut query = input.text().to_string();
                    query.insert(input.cursor(), '|');
                    query
                })
                .or_else(|| view.filter.filter(|_| !balance).map(str::to_string));
            if let Some(query) = query {
                let lead = desk::width("Filter:", FONT, true) + 6;
                desk::label(&mut c.surface, inner, "Filter:", d.ink, FONT, true);
                desk::label(
                    &mut c.surface,
                    R::new(
                        inner.x + lead,
                        inner.y,
                        inner.width.saturating_sub(lead),
                        inner.height,
                    ),
                    query,
                    d.ink,
                    FONT,
                    false,
                );
                let cells = c.cells(field, tool_rows.0, tool_rows.1);
                c.hits.push((cells, RackHit::Word(panels::Word::Filter)));
            } else {
                let area = c.cells(field, split.rule.y, 1);
                let crumbs = breadcrumb_slots(area, path, &self.view.home);
                let end = inner.x + inner.width;
                let mut x = inner.x;
                for (index, (_, label, target)) in crumbs.iter().enumerate() {
                    let current = target == path;
                    let size = if balance { SMALL } else { FONT };
                    let w = desk::width(label, size, current) + 2;
                    if x + w > end {
                        break;
                    }
                    desk::label(
                        &mut c.surface,
                        R::new(x, inner.y, w, inner.height),
                        label.as_str(),
                        if current && balance { d.select_ink } else if current { d.ink } else { d.dim },
                        size,
                        current,
                    );
                    let cells = c.cells(
                        R::new(x, field.y, w, field.height),
                        tool_rows.0,
                        tool_rows.1,
                    );
                    breadcrumb_hits.push((cells, pane, target.clone()));
                    x += w;
                    if index + 1 < crumbs.len() && label != "/" && x + 14 <= end {
                        desk::label_centered(
                            &mut c.surface,
                            R::new(x, inner.y, 14, inner.height),
                            "/",
                            d.dim,
                            FONT,
                            false,
                        );
                        x += 14;
                    } else {
                        x += 2;
                    }
                }
                if view.truncated {
                    desk::label_right(
                        &mut c.surface,
                        R::new(x.min(end), inner.y, end.saturating_sub(x), inner.height),
                        "truncated",
                        d.dim,
                        SMALL,
                        false,
                    );
                }
            }

            // The list: a sunken well holding the headings, rows and scroller.
            let edge = d.edge();
            let (head_y, head_height) = c.band(list.y - 1);
            let (last_y, last_height) = c.band(list.bottom() - 1);
            let bottom = (last_y + last_height + edge).min(height);
            let top = head_y.saturating_sub(edge);
            if balance {
                c.surface.fill(R::new(0, head_y, c.surface.width, height-head_y), &rack::hex(d.list), 0);
            } else {
                d.sink(&mut c.surface, R::new(left, top, right - left, bottom - top), d.list);
            }
            let lead = d.scroller_left();
            let bar_x = if lead { rect.x + 1 } else { rect.right() - 3 };
            let bar = c.pixels(Rect::new(bar_x, list.y, 2, 1));
            // The well's bevel takes the scroller's outer pixels.
            let (sx, sw) = if lead {
                (bar.x + edge, bar.width.saturating_sub(edge))
            } else {
                (bar.x, bar.width.saturating_sub(edge))
            };
            let (x0, x1) = if balance { (0, bar.x) } else if lead {
                (bar.x + bar.width, right - edge)
            } else {
                (left + edge, bar.x)
            };
            let arrows = if lead {
                // NeXTSTEP keeps both arrows together at the foot.
                [(list.bottom() - 2, true), (list.bottom() - 1, false)]
            } else {
                [(list.y - 1, true), (list.bottom() - 1, false)]
            };
            let track = if balance { Rect::new(bar_x, list.y, 2, list.height) } else if lead {
                Rect::new(bar_x, list.y - 1, 2, list.height - 1)
            } else {
                Rect::new(bar_x, list.y, 2, list.height - 1)
            };
            if !balance {
                let (track_y, _) = c.band(track.y);
                let (track_end, track_last) = c.band(track.bottom() - 1);
                d.trough(
                    &mut c.surface,
                    R::new(sx, track_y, sw, track_end + track_last - track_y),
                );
                let line = if lead { sx + sw - 1 } else { sx };
                c.surface.fill(
                    R::new(line, top + edge, 1, bottom.saturating_sub(top + edge * 2)),
                    &rack::hex(d.shadow),
                    0,
                );
                for (row, upward) in arrows {
                    let (y, h) = c.band(row);
                    let (ax, aw) = if lead { (sx, sw - 1) } else { (sx + 1, sw - 1) };
                    d.arrow(&mut c.surface, R::new(ax, y, aw, h), upward);
                    c.hits.push((
                        Rect::new(bar_x, row, 2, 1),
                        RackHit::Pane(
                            pane,
                            if upward {
                                Action::CursorUp
                            } else {
                                Action::CursorDown
                            },
                        ),
                    ));
                }
            }
            tracks.push((
                if self.commander {
                    Bar::Commander(pane)
                } else {
                    Bar::Stack
                },
                track,
                view.rows.len() as u32,
                view.scroll as u32,
                u32::from(list.height),
            ));

            let available = x1.saturating_sub(x0);
            let pad = if balance { balance::ICON_X } else { PAD };
            let name_inset = if balance { balance::LABEL_X } else { pad + 24 };
            let gutter = if balance { balance::GAP } else { PAD };
            let size_width = if available >= 260 { 96 } else { 0 };
            let time_width = if available >= 520 { 96 } else { 0 };
            let kind_width = if available >= 380 { 72 } else { 0 };
            let name_width = available - size_width - time_width - kind_width;
            let size_x = x0 + name_width;
            let time_x = size_x + size_width;
            let kind_x = time_x + time_width;
            let sort = if self.commander {
                self.panes[pane].sort
            } else {
                self.view.sort
            };
            for (x, w, text, right_aligned, key) in [
                (x0, name_width, "Name", false, SortKey::Name),
                (size_x, size_width, "Size", true, SortKey::Size),
                (time_x, time_width, "Modified", false, SortKey::Time),
                (kind_x, kind_width, "Type", false, SortKey::Type),
            ] {
                if w == 0 {
                    continue;
                }
                let head = R::new(x, head_y, w, head_height);
                if d.outline() {
                    c.surface.fill(head, &rack::hex(d.list), 0);
                    d.groove(&mut c.surface, x, head_y + head_height.saturating_sub(1), w);
                } else {
                    d.raise(&mut c.surface, head);
                }
                c.hits.push((
                    c.cells(head, list.y - 1, 1),
                    RackHit::Pane(pane, Action::SortBy(key)),
                ));
                let inset = if x == x0 && balance { name_inset } else { gutter };
                let mut text_rect = R::new(x + inset, head_y, w.saturating_sub(inset + gutter), head_height);
                if sort.key == key && text_rect.width > SORT_MARK * 2 {
                    // The sorted column carries its direction: up for the
                    // natural order, down reversed, on the side the label
                    // leaves free.
                    let mark_x = if balance && !right_aligned {
                        text_rect.x + (desk::width(text, SMALL, false) + 9).min(text_rect.width - SORT_MARK)
                    } else if right_aligned {
                        text_rect.x
                    } else {
                        text_rect.x + text_rect.width - SORT_MARK
                    };
                    d.sort_mark(
                        &mut c.surface,
                        R::new(mark_x, head_y, SORT_MARK, head_height),
                        !sort.reverse,
                    );
                    text_rect.width -= SORT_MARK + 2;
                    if right_aligned {
                        text_rect.x += SORT_MARK + 2;
                    }
                }
                let ink = if d.outline() {
                    if sort.key == key { d.title } else { d.dim }
                } else {
                    d.ink
                };
                if right_aligned {
                    desk::label_right(&mut c.surface, text_rect, text, ink, if balance { SMALL } else { FONT }, false);
                } else {
                    desk::label(&mut c.surface, text_rect, text, ink, if balance { SMALL } else { FONT }, false);
                }
            }
            let draw_row = |surface: &mut Surface, row: &panels::stack::Row, y: u16, h: u16,
                            selected: bool, inactive_cursor: bool| {
                let marked = row.mark == Mark::Marked;
                let (ink, meta) = if selected {
                    surface
                        .fill(R::new(x0, y, available, h), &rack::hex(d.select), 0);
                    if balance {
                        surface.fill(R::new(x0, y, 2, h), &rack::hex(desk::graphite(0xa5b5c3)), 0);
                    } else {
                        d.focus(surface, R::new(x0, y, available, h));
                    }
                    (d.select_ink, if d.outline() { d.dim } else { d.select_ink })
                } else {
                    if balance && inactive_cursor {
                        surface.fill(R::new(x0, y, available, h), &rack::hex(d.list.mix(d.ink, 0.08)), 0);
                    }
                    if marked {
                        surface.fill(
                            R::new(x0, y, available, h),
                            &rack::hex(d.list.mix(d.title, 0.18)),
                            0,
                        );
                    }
                    (d.ink, d.dim)
                };
                if balance && !selected && h > 2 {
                    surface.fill(R::new(x0,y+h-1,available,1),&rack::hex(d.list.mix(d.shadow,0.35)),0);
                }
                if d.outline() && marked && h >= 6 {
                    surface.fill(R::new(x0 + 4, y + (h - 5) / 2, 5, 5), &rack::hex(d.title), 1);
                }
                let mut type_ink = meta;
                if balance && row.kind == Kind::Dir {
                    type_ink = d.folder;
                }
                if h >= 14 {
                    let icon_y = y + (h - 14) / 2;
                    if row.kind == Kind::Dir {
                        d.folder(surface, x0 + pad, icon_y);
                    } else if balance {
                        type_ink = d.file_icon(surface, x0 + pad, icon_y, &row.name);
                    } else {
                        d.document(surface, x0 + pad, icon_y);
                    }
                }
                desk::label(
                    surface,
                    R::new(x0 + name_inset, y, name_width.saturating_sub(name_inset + if balance { gutter } else { 6 }), h),
                    row.name.trim_end_matches('/'),
                    ink,
                    if balance { SMALL } else { FONT },
                    marked,
                );
                if size_width > 0 {
                    desk::label_right(
                        surface,
                        R::new(size_x + gutter, y, size_width - gutter * 2, h),
                        row.size.as_str(),
                        meta,
                        if balance { SMALL } else { FONT },
                        false,
                    );
                }
                if time_width > 0 {
                    desk::label(
                        surface,
                        R::new(time_x + gutter, y, time_width - gutter - 4, h),
                        row.time.as_str(),
                        meta,
                        if balance { SMALL } else { FONT },
                        false,
                    );
                }
                if kind_width > 0 {
                    desk::label(
                        surface,
                        R::new(kind_x + gutter, y, kind_width - gutter - 4, h),
                        if balance { row.ext.to_ascii_uppercase() } else { row.ext.clone() },
                        type_ink,
                        if balance { 10 } else { FONT },
                        false,
                    );
                }
            };
            if grid {
                tiles::draw(self, pane, &mut c, &d, &view, list, available, &mut tile_hits);
            } else {
                for (index, row) in view.rows.visible(view.scroll, list.height) {
                    let (y, h) = c.band(list.y + (index - view.scroll) as u16);
                    draw_row(&mut c.surface, row, y, h, view.focused && index == view.cursor,
                        !view.focused && index == view.cursor);
                }
            }

            // Only expose the focused directory, with the same typography,
            // icons and mark styling as the controller's normal composition.
            if !grid && balance && view.focused && self.layout.focus() == ModuleId::Stack
                && self.graphical.as_ref().is_some_and(|g| g.list_pages)
                && !self.view.search_active && !view.loading && view.error.is_none()
                && !self.dnd.drag_active && self.places.is_none() && self.editor.is_none()
                && !view.rows.is_empty() && list.height > 0
            {
                let (y, h) = c.band(list.y);
                let listing = if self.commander {
                    self.panes[pane].rows.listing_revision
                } else {
                    self.view.rows.listing_revision
                };
                // Anchor the atlas to groups of rows so a key repeat can reuse
                // one texture. Limit the page on both axes before drawing it.
                let first = (view.scroll / 4 * 4).saturating_sub(3).max(view.rows.first);
                let end = (view.scroll / 4 * 4 + usize::from(list.height) + 7)
                    .min(view.rows.first + view.rows.cached.len());
                let count = end.saturating_sub(first);
                // A tall browser can leave blank rows after a short
                // filtered listing. They must never become navigation targets.
                let occupied = usize::from(list.height).min(view.rows.len().saturating_sub(view.scroll));
                let bounds = R::new(c.target.x, c.target.y + y, available, h.saturating_mul(occupied as u16));
                let mut page = starcore::terminal_graphics::protocol::ListPage {
                    listing, through: 0, first: first as u32, count: count as u16,
                    total: view.rows.len() as u32, top: view.scroll as u32, cursor: view.cursor as u32,
                    bounds, row_height: h, wheel_cursor: if self.commander { 3 } else { 0 }, atlas: None,
                };
                if count <= 128 && listing != 0 && page.valid(scene.viewport)
                    && (list.y..list.bottom()).all(|line| c.band(line).1 == h)
                {
                    let mut atlas = Surface::new(available, h * 2 * page.count, rack::hex(d.list))
                        .with_bundled_ui_text();
                    for (offset, row) in view.rows.cached[first-view.rows.first..end-view.rows.first].iter().enumerate() {
                        let band = offset as u16 * 2 * h;
                        draw_row(&mut atlas, row, band, h, false, false);
                        draw_row(&mut atlas, row, band + h, h, true, false);
                    }
                    desk::keep_type_size(&mut atlas);
                    if atlas.validate().is_ok() {
                        page.atlas = Some(atlas);
                        scene.list_page = Some(Box::new(page));
                    }
                }
            }
            if balance && body.height >= 6 {
                balance::summary(&mut c, &d, &view, list);
                if self.commander && regions.compact_pane.is_none() && pane == 0 {
                    c.surface.fill(R::new(c.surface.width-1, menu, 1, height-menu), &rack::hex(d.shadow), 0);
                }
            }
            if view.loading || view.error.is_some() {
                let (y, h) = c.band(list.y);
                desk::label_centered(
                    &mut c.surface,
                    R::new(x0, y, available, h * 3),
                    view.error.unwrap_or("Reading directory…"),
                    d.dim,
                    FONT,
                    false,
                );
            }
            c.finish(scene, hits);
        }
        self.graphical.as_mut().unwrap().tiles = tile_hits;
        for (bar, track, total, above, visible) in tracks {
            self.bars.record_viewport(bar, track, total, above, visible);
        }
    }

    /// The workspace column, under the menu bar's left end. `false` when the
    /// workspaces are not in a sidebar and the rack's strip should be drawn.
    pub(in crate::ui::app) fn desk_workspace(
        &mut self,
        scene: &mut Scene,
        regions: &Regions,
        cell: (u16, u16),
    ) -> bool {
        use crate::ui::tabs::Hit;
        let (Some(d), Some(rect)) = (self.theme.rack.desk(), regions.tabs) else {
            return false;
        };
        if !regions.workspace_sidebar {
            return false;
        }
        let palette = self.theme.rack.clone();
        let stack = regions.rect_of(ModuleId::Stack);
        let first_pane = if self.commander {
            pane_rect(stack, 0)
        } else {
            stack
        };
        let menu = menu_height(&scene.placements, first_pane, cell);
        let hotkeys = self.native_header_hotkeys(ModuleId::Stack);
        let mut c = Canvas::new(rect, cell, &palette, &scene.placements);
        let (width, height) = (c.surface.width, c.surface.height);
        menu_bar(&mut c, &d, menu, hotkeys, 1, true, false);
        let x = PAD.min(width);
        // The surface already ends a gutter short of the panes, which keep a
        // cell of their own clear: the column runs to its edge.
        let edge = width;
        let lead = self
            .tab_hits
            .iter()
            .filter(|(_, hit)| matches!(hit, Hit::Tab(_)))
            .map(|(r, _)| r.y)
            .min()
            .unwrap_or(rect.y + 3);
        let (first, _) = c.band(lead);
        if first > menu + 10 {
            // The heading is a title strip, level with the file pane's, over
            // the names it heads. The sidebar never holds the focus, so its
            // strip is never the blue one.
            let room = first.saturating_sub(menu + 2 + d.edge() + 2);
            d.strip(
                &mut c.surface,
                R::new(x, menu + 2, edge.saturating_sub(x), STRIP.min(room)),
                "Workspaces",
                false,
                0,
            );
        }
        let foot = self
            .tab_hits
            .iter()
            .find(|(_, hit)| matches!(hit, Hit::NavigationMode))
            .map_or(height, |(r, _)| {
                // The button sits at the foot of its two rows.
                let r = c.pixels(*r);
                (r.y + r.height).saturating_sub(22.min(r.height) + 3 + 6)
            });
        let top = first.saturating_sub(d.edge());
        let well = R::new(x, top, edge.saturating_sub(x), foot.saturating_sub(top));
        d.sink(&mut c.surface, well, d.list);
        let inner = desk::inset(well, d.edge());
        let items = self.tab_items();
        let active = self.core.state().tabs.active().id;
        let sidebar_mode =
            self.cfg.ui.workspace_navigation == crate::config::WorkspaceNavigation::Sidebar;
        for (cells, hit) in &self.tab_hits {
            let r = c.pixels(*cells);
            match hit {
                Hit::Tab(id) => {
                    let Some(item) = items.iter().find(|item| item.id == *id) else {
                        continue;
                    };
                    if r.y < inner.y || r.y + r.height > inner.y + inner.height {
                        continue;
                    }
                    let selected = *id == active;
                    let (ink, dim) = if selected {
                        let row = R::new(inner.x, r.y, inner.width, r.height);
                        c.surface.fill(row, &rack::hex(d.select), 0);
                        d.focus(&mut c.surface, row);
                        (d.select_ink, d.select_ink)
                    } else {
                        (d.ink, d.dim)
                    };
                    let half = r.height / 2;
                    let text = R::new(
                        inner.x + PAD - 2,
                        r.y + 2,
                        inner.width.saturating_sub(PAD * 2 - 4),
                        half,
                    );
                    desk::label(
                        &mut c.surface,
                        text,
                        item.label.as_str(),
                        ink,
                        FONT,
                        selected,
                    );
                    desk::label(
                        &mut c.surface,
                        R::new(text.x, r.y + half, text.width, half.saturating_sub(2)),
                        item.location.as_str(),
                        dim,
                        SMALL,
                        false,
                    );
                }
                Hit::NavigationMode => {
                    let tall = 22.min(r.height);
                    d.button(
                        &mut c.surface,
                        R::new(x, r.y + r.height - tall - 3, edge.saturating_sub(x), tall),
                        if sidebar_mode {
                            "Numbered tabs"
                        } else {
                            "Sidebar"
                        },
                        false,
                    );
                }
                Hit::New | Hit::Manage => {
                    let tall = 22.min(r.height);
                    let half = edge.saturating_sub(x + SPACE) / 2;
                    let (bx, text) = if matches!(hit, Hit::New) {
                        (x, "New")
                    } else {
                        (edge - half, "Manage")
                    };
                    d.button(&mut c.surface, R::new(bx, r.y + 3, half, tall), text, false);
                }
                _ => {}
            }
        }
        let mut hits = vec![];
        c.finish(scene, &mut hits);
        self.graphical.as_mut().unwrap().rack_hits.extend(hits);
        true
    }

    /// The status bar: a row of sunken fields.
    pub(super) fn desk_footer(
        &mut self,
        scene: &mut Scene,
        regions: &Regions,
        cell: (u16, u16),
        d: Desk,
    ) {
        let area = regions.status;
        let palette = self.theme.rack.clone();
        let mut c = Canvas::new(area, cell, &palette, &scene.placements);
        let (width, height) = (c.surface.width, c.surface.height);
        if width < 40 || height < 12 {
            return;
        }
        c.surface
            .fill(R::new(0, 0, width, 1), &rack::hex(d.light), 0);
        let balance = d.outline() && (!regions.studio || regions.adaptive);
        let offset = if balance && area.height == 4 && height >= 48 {
            let h = 39.min(height - 12);
            for i in 0..3 {
                c.surface.fill(R::new(17, h/2-4+i*4, 14-i*3, 1), &rack::hex(d.title), 0);
            }
            desk::label(&mut c.surface, R::new(43, 0, 95, h), "Operations", d.ink, FONT, true);
            desk::label(&mut c.surface, R::new(140, 0, width.saturating_sub(144), h), "Queue empty", d.dim, FONT, false);
            c.surface.fill(R::new(0, h, width, 1), &rack::hex(d.shadow), 0);
            h
        } else { 0 };
        let tall = (height - offset).saturating_sub(6).max(8);
        let y = offset + (height - offset - tall) / 2 + 1;
        let y = y.min(height - tall);
        let mode = if balance {
            if !self.commander { "Single" } else if self.active_pane == 0 { "Left" } else { "Right" }
        } else if self.commander {
            if self.active_pane == 0 {
                "LEFT"
            } else {
                "RIGHT"
            }
        } else {
            "FOLD"
        };
        let (entries, free) = {
            let view = if self.commander {
                self.pane_view(self.active_pane)
            } else {
                self.stack_view()
            };
            let marked = view.rows.marked;
            (
                format!("{} entries, {marked} marked", view.rows.len()),
                view.space
                    .map(|(_, free)| format!("{} free", crate::fold::format::size(free))),
            )
        };
        let (message, color, progress) = {
            let status = self.status_view(Instant::now());
            let fresh = status
                .note
                .filter(|(_, _, at)| status.now.duration_since(*at) < status::NOTE_FOR);
            let message = fresh
                .map(|(text, _, _)| text.to_string())
                .unwrap_or_else(|| status.progress.unwrap_or("Ready").to_string());
            let color = match fresh.map(|(_, level, _)| level) {
                Some(NoteLevel::Error) => self.theme.error,
                Some(NoteLevel::Warning) => self.theme.warn,
                _ => d.ink,
            };
            (message, color, fresh.is_none() && status.progress.is_some())
        };
        let field = |c: &mut Canvas<'_>,
                     x: u16,
                     w: u16,
                     text: &str,
                     ink,
                     bold: bool,
                     hit: Option<RackHit>| {
            let rect = R::new(x, y, w, tall);
            if !balance { d.sink(&mut c.surface, rect, d.face); }
            desk::label(
                &mut c.surface,
                R::new(x + PAD - 2, y, w.saturating_sub(PAD * 2 - 4), tall),
                text,
                ink,
                FONT,
                bold,
            );
            if let Some(hit) = hit {
                let cells = c.cells(rect, area.bottom() - 2, 2);
                c.hits.push((cells, hit));
            }
        };
        let mode_width = desk::width("RIGHT", FONT, true) + PAD * 2;
        let mut x = PAD;
        if balance {
            c.surface.fill(R::new(x, y + tall / 2 - 3, 6, 6), &rack::hex(d.title), 3);
            x += 6;
        }
        field(&mut c, x, mode_width, mode, if d.outline() { d.title } else { d.ink }, true, None);
        x += mode_width + 3;
        // The right-hand fields give way, last first, before the message does.
        let mut tail: Vec<(String, Option<RackHit>)> = vec![(entries, None)];
        if let Some(free) = free {
            tail.push((free, None));
        }
        if balance {
            tail.clear();
            if regions.adaptive {
                tail.push(("v  View".into(), Some(RackHit::Action(Action::ToggleView))));
            } else {
                tail.push(("V  Balance".into(), Some(RackHit::Action(Action::ToggleLayout))));
            }
        }
        tail.push(("b Places".into(), Some(RackHit::Word(panels::Word::Places))));
        tail.push(("/ Filter".into(), Some(RackHit::Word(panels::Word::Filter))));
        tail.push(("? Help".into(), Some(RackHit::Action(Action::Help))));
        let wide = |text: &str| desk::width(text, FONT, false) + PAD * 2;
        let span = |tail: &[(String, Option<RackHit>)]| -> u16 {
            tail.iter().map(|(text, _)| wide(text) + 3).sum()
        };
        // CORE draws the live renderer indicator after compositing the frame.
        let edge = width.saturating_sub(PAD - 3);
        let badge = R::new(edge.saturating_sub(BADGE + 3), y, BADGE, tall);
        let seated = tall >= 18 && x + 160 + BADGE + 3 <= edge;
        let mut end = if seated { badge.x } else { edge };
        if seated {
            // A compact slot asks CORE for unboxed text using the live backend.
            let (offset, width) = if d.outline() {
                end = badge.x.saturating_sub(SPACE);
                (BADGE - 36, 36)
            } else {
                d.sink(&mut c.surface, badge, BADGE_FILL);
                (11, 52)
            };
            scene.indicator = Some(R::new(
                c.target.x + badge.x + offset,
                c.target.y + badge.y,
                width,
                badge.height,
            ));
        }
        // Stay reachable even when Operations is folded or a note covers progress.
        // Capture the painted operation so a late click cannot stop its successor.
        let active = {
            let state = self.core.state();
            let active = state.queue.iter()
                .find(|op| matches!(op.status, OpStatus::Planning | OpStatus::Running))
                .map(|op| (op.id, op.kind, op.progress.is_cancelled()));
            active
        };
        if let Some((id, kind, stopping)) = active {
            let label = match (stopping, kind) {
                (true, _) => "Stopping…",
                (_, OpKind::Copy) => "Cancel copy   Ctrl+Shift+X",
                (_, OpKind::Move) => "Cancel move   Ctrl+Shift+X",
                _ => "Cancel   Ctrl+Shift+X",
            };
            let space = end.saturating_sub(x + 8);
            let label = if desk::width(label, FONT, true) + PAD * 2 > space && !stopping {
                "Cancel"
            } else { label };
            let w = (desk::width(label, FONT, true) + PAD * 2).min(space);
            let r = R::new(end - w, y, w, tall);
            let ink = if stopping { d.dim } else { self.theme.error };
            c.surface.fill(r, &rack::hex(d.face.mix(ink, 0.18)), 5);
            desk::label_centered(&mut c.surface, r, label, ink, FONT, true);
            if !stopping {
                c.hits.push((c.cells(r, area.bottom().saturating_sub(2).max(area.y), area.height.min(2)), RackHit::StopActive(id)));
            }
            end = r.x.saturating_sub(PAD);
            tail.clear();
        }
        while !tail.is_empty() && x + 160 + span(&tail) > end {
            tail.pop();
        }
        let message_width = end.saturating_sub(x + span(&tail));
        field(
            &mut c,
            x,
            message_width,
            &message,
            color,
            false,
            progress.then_some(RackHit::Action(Action::FocusOperations)),
        );
        x += message_width + 3;
        for (text, hit) in tail {
            let w = wide(&text);
            let ink = if d.outline() && hit.is_some() { d.title } else { d.ink };
            field(&mut c, x, w, &text, ink, false, hit);
            x += w + 3;
        }
        let mut hits = vec![];
        c.finish(scene, &mut hits);
        self.graphical.as_mut().unwrap().rack_hits.extend(hits);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desk(id: &str) -> Desk {
        crate::ui::theme::tests_support::theme(id)
            .rack
            .desk()
            .expect("a desktop theme")
    }

    #[test]
    fn a_pane_title_reads_as_a_window_title() {
        assert_eq!(window_title("PREVIEW · notes.txt"), "Preview - notes.txt");
        assert_eq!(window_title("OPERATIONS"), "Operations");
        assert_eq!(window_title("STAR/AMP"), "STAR/AMP");
    }

    #[test]
    fn a_tree_draws_inside_its_surface_and_clamps_its_scroll() {
        let rows: Vec<String> = [
            "├── ▸ assets/",
            "│   ├── · one.png",
            "│   └── · two.png",
            "└── · notes.txt",
            "… 3 more",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        for id in ["os2-warp", "nextstep"] {
            let (surface, scroll, visible) = tree(&rows, 40, (240, 60), &desk(id));
            assert_eq!(visible, 3);
            assert_eq!(scroll, 2);
            surface.validate().unwrap();
        }
    }

    #[test]
    fn a_deep_tree_stays_under_the_node_limit() {
        let rows: Vec<String> = (0..200)
            .map(|i| format!("│   │   │   │   ├── · file-{i}.txt"))
            .collect();
        let (surface, _, _) = tree(&rows, 0, (600, 2560), &desk("os2-warp"));
        surface.validate().unwrap();
    }
}
