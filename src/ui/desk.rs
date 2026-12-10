//! Period desktop chrome for graphical mode: OS/2 Warp 4 and NeXTSTEP.
//!
//! A theme opts in with `[graphical] chrome = "warp"` or `"nextstep"`. Both
//! share one layout -- a menu bar, a toolbar with the path in a sunken field,
//! a column list with raised headers and a status bar of sunken fields -- and
//! differ in their bevels, selection and scroller, which is what this module
//! holds. Everything is drawn in physical pixels with the bundled sans face.
use super::rack::{hex, Colors};
use starcore::native_surface::{PixelRect as R, Primitive, Surface};
use starcore::theme::color::Rgb;

/// Which desktop a theme's `[graphical] chrome` key names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Chrome {
    Warp,
    Nextstep,
}

/// Body text, in physical pixels.
pub const FONT: u16 = 13;
/// Secondary lines: a workspace's path under its name.
pub const SMALL: u16 = 12;
/// The menu bar's height. The sidebar and the file pane both draw a piece of
/// it, so its groove has to land on the same pixel row in each.
pub const MENU: u16 = 24;
/// The workspace column's width, and the strip of window face between it and
/// the panes. The column's surface covers both, so the menu bar's groove runs
/// unbroken into the file pane.
pub const SIDEBAR: u16 = 180;
pub const GUTTER: u16 = 6;

/// Names the window manager's close box picture. warpwm and nextstep-wm
/// set it for every program they start.
const WM_CLOSE_VAR: &str = "STAR_WM_CLOSE";

/// A window manager's close box, ready to send as a CORE bitmap.
#[derive(Debug)]
struct WmClose {
    asset: String,
    png: String,
    width: u16,
    height: u16,
}

/// The close box of the window manager Starfold runs under, read once.
fn wm_close() -> Option<&'static WmClose> {
    static ART: std::sync::OnceLock<Option<WmClose>> = std::sync::OnceLock::new();
    ART.get_or_init(|| {
        let path = std::env::var_os(WM_CLOSE_VAR)?;
        let art = load_wm_close(std::path::Path::new(&path));
        if art.is_none() {
            tracing::warn!(?path, "Window manager close box unreadable; drawing an X");
        }
        art
    })
    .as_ref()
}

fn close_side(want: u16, room: u16, art: Option<&WmClose>) -> u16 {
    match art {
        Some(a) if a.width.max(a.height) <= room => want.max(a.width.max(a.height)),
        _ => want,
    }
}

/// A title bar button is small: anything larger is not one.
fn load_wm_close(path: &std::path::Path) -> Option<WmClose> {
    let bytes = std::fs::read(path).ok()?;
    let image = starcore::image::load_from_memory(&bytes).ok()?.to_rgba8();
    let (width, height) = image.dimensions();
    if !(1..=64).contains(&width) || !(1..=64).contains(&height) {
        return None;
    }
    let (asset, png) = starcore::terminal_graphics::assets::encode_skin(&image).ok()?;
    Some(WmClose {
        asset,
        png,
        width: width as u16,
        height: height as u16,
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Desk {
    pub chrome: Chrome,
    /// Window and control face.
    pub face: Rgb,
    pub light: Rgb,
    pub shadow: Rgb,
    pub dark: Rgb,
    pub ink: Rgb,
    pub dim: Rgb,
    /// Text wells: the path field, a preview.
    pub field: Rgb,
    /// The file and workspace lists.
    pub list: Rgb,
    pub select: Rgb,
    pub select_ink: Rgb,
    /// A focused pane's title strip.
    pub title: Rgb,
    pub title_ink: Rgb,
    pub folder: Rgb,
    /// The scroller's trough, standing in for the era's dither.
    pub trough: Rgb,
    /// The frontend draws CORE bitmaps, so a window manager's close box
    /// can be shown as it is.
    pub skins: bool,
}

impl Desk {
    pub fn new(chrome: Chrome, p: &Colors) -> Self {
        let contrast =
            |c: Rgb| c.best_contrast_against(&[starcore::theme::WHITE, starcore::theme::BLACK]);
        let white = Rgb::new(255, 255, 255);
        let black = Rgb::new(0, 0, 0);
        match chrome {
            Chrome::Warp => {
                let select = p.selection.unwrap_or(Rgb::new(0, 0, 128));
                Self {
                    chrome,
                    face: p.frame,
                    light: white,
                    shadow: Rgb::new(128, 128, 128),
                    dark: Rgb::new(64, 64, 64),
                    ink: p.foreground,
                    dim: p.muted,
                    field: p.inset,
                    list: p.inset,
                    select,
                    select_ink: contrast(select),
                    title: select,
                    title_ink: contrast(select),
                    folder: Rgb::new(232, 200, 74),
                    trough: p.frame.mix(white, 0.5),
                    skins: p.native_skins(),
                }
            }
            Chrome::Nextstep => {
                let select = p.selection.unwrap_or(white);
                Self {
                    chrome,
                    face: p.frame,
                    light: white,
                    shadow: Rgb::new(85, 85, 85),
                    dark: black,
                    ink: p.foreground,
                    dim: p.muted,
                    field: p.inset,
                    // A browser column is the window's own grey; the white
                    // belongs to the selection.
                    list: p.frame,
                    select,
                    select_ink: contrast(select),
                    title: black,
                    title_ink: white,
                    folder: Rgb::new(196, 184, 150),
                    trough: p.frame.mix(Rgb::new(85, 85, 85), 0.5),
                    skins: p.native_skins(),
                }
            }
        }
    }

    fn next(&self) -> bool {
        self.chrome == Chrome::Nextstep
    }

    /// The scroller sits on the left of a NeXTSTEP list.
    pub fn scroller_left(&self) -> bool {
        self.next()
    }

    /// How many pixels a bevel takes from each edge.
    pub fn edge(&self) -> u16 {
        if self.next() {
            2
        } else {
            1
        }
    }

    fn frame(&self, s: &mut Surface, r: R, top: Rgb, bottom: Rgb) {
        if r.width < 2 || r.height < 2 {
            return;
        }
        s.fill(R::new(r.x, r.y, r.width, 1), &hex(top), 0);
        s.fill(R::new(r.x, r.y, 1, r.height), &hex(top), 0);
        s.fill(R::new(r.x, r.y + r.height - 1, r.width, 1), &hex(bottom), 0);
        s.fill(R::new(r.x + r.width - 1, r.y, 1, r.height), &hex(bottom), 0);
    }

    /// A raised face: lit from the top left.
    pub fn raise(&self, s: &mut Surface, r: R) {
        self.raise_on(s, r, self.face);
    }

    pub fn raise_on(&self, s: &mut Surface, r: R, face: Rgb) {
        if r.width < 4 || r.height < 4 {
            return;
        }
        s.fill(r, &hex(face), 0);
        if self.next() {
            self.frame(s, r, self.light, self.dark);
            // The inner shadow leaves the lit corner pixels alone.
            let i = inset(r, 1);
            s.fill(
                R::new(i.x, i.y + i.height - 1, i.width, 1),
                &hex(self.shadow),
                0,
            );
            s.fill(
                R::new(i.x + i.width - 1, i.y, 1, i.height),
                &hex(self.shadow),
                0,
            );
        } else {
            self.frame(s, r, self.light, self.shadow);
        }
    }

    /// A sunken well filled with `fill`.
    pub fn sink(&self, s: &mut Surface, r: R, fill: Rgb) {
        if r.width < 4 || r.height < 4 {
            return;
        }
        s.fill(r, &hex(fill), 0);
        self.frame(s, r, self.shadow, self.light);
        if self.next() {
            let i = inset(r, 1);
            s.fill(R::new(i.x, i.y, i.width, 1), &hex(self.dark), 0);
            s.fill(R::new(i.x, i.y, 1, i.height), &hex(self.dark), 0);
        }
    }

    /// A horizontal groove two pixels tall.
    pub fn groove(&self, s: &mut Surface, x: u16, y: u16, width: u16) {
        if width == 0 || y + 2 > s.height {
            return;
        }
        s.fill(R::new(x, y, width, 1), &hex(self.shadow), 0);
        s.fill(R::new(x, y + 1, width, 1), &hex(self.light), 0);
    }

    /// A push button. Warp buttons carry a dark outer shadow and darken when
    /// held; NeXTSTEP buttons turn white.
    pub fn button(&self, s: &mut Surface, r: R, text: &str, pressed: bool) {
        if r.width < 6 || r.height < 6 {
            return;
        }
        let face = self.button_face(s, r, pressed);
        let nudge = u16::from(pressed);
        label_centered(
            s,
            R::new(
                face.x + nudge,
                face.y + nudge,
                face.width.saturating_sub(nudge),
                face.height.saturating_sub(nudge),
            ),
            text,
            self.ink,
            FONT,
            false,
        );
    }

    /// The face alone, for a button that carries a drawing. Returns the area
    /// inside its bevel.
    pub fn button_face(&self, s: &mut Surface, r: R, pressed: bool) -> R {
        if self.next() {
            if pressed {
                self.sink(s, r, self.light);
            } else {
                self.raise(s, r);
            }
            return inset(r, 2);
        }
        // The dark line outside the lower right edge is part of the button.
        let body = R::new(r.x, r.y, r.width - 1, r.height - 1);
        s.fill(
            R::new(r.x + 1, r.y + 1, r.width - 1, r.height - 1),
            &hex(self.dark),
            0,
        );
        if pressed {
            s.fill(body, &hex(self.face.mix(Rgb::new(0, 0, 0), 0.1)), 0);
            self.frame(s, body, self.shadow, self.light);
        } else {
            self.raise(s, body);
        }
        inset(body, 1)
    }

    /// A pane's title strip. A focused pane takes the active title colour.
    pub fn strip(&self, s: &mut Surface, r: R, title: &str, focused: bool, reserve: u16) {
        if r.width < 8 || r.height < 8 {
            return;
        }
        let ink = if focused {
            self.raise_on(s, r, self.title);
            self.title_ink
        } else {
            self.raise(s, r);
            self.ink
        };
        label(
            s,
            R::new(
                r.x + 10,
                r.y,
                r.width.saturating_sub(20 + reserve),
                r.height,
            ),
            title,
            ink,
            FONT,
            true,
        );
    }

    /// A small square button holding a cross.
    /// A close box. Under one of our window managers it is that window
    /// manager's own, the one on every title bar, centred in `r` at its
    /// own size; elsewhere, or where it would not fit, a button with an X.
    /// Returns the box as drawn, which the X may widen by a pixel.
    pub fn close(&self, s: &mut Surface, r: R) -> R {
        self.close_with(s, r, wm_close().filter(|_| self.skins))
    }

    /// The side of a close box drawn `want` pixels high where there are
    /// `room`: a window manager's is drawn at its own size, so it gets that
    /// when it fits.
    pub fn close_side(&self, want: u16, room: u16) -> u16 {
        close_side(want, room, wm_close().filter(|_| self.skins))
    }

    fn close_with(&self, s: &mut Surface, r: R, art: Option<&WmClose>) -> R {
        if let Some(art) = art.filter(|a| a.width <= r.width && a.height <= r.height) {
            s.assets.insert(art.asset.clone(), Some(art.png.clone()));
            s.nodes.push(Primitive::Sprite {
                rect: R::new(
                    r.x + (r.width - art.width) / 2,
                    r.y + (r.height - art.height) / 2,
                    art.width,
                    art.height,
                ),
                asset: art.asset.clone(),
                source: R::new(0, 0, art.width, art.height),
                insets: None,
                tint: None,
            });
            return r;
        }
        // A crisp X of two-pixel strokes, `n` rows tall and one pixel wider,
        // centred on the face. A face's sides lose the same inset, so a
        // square box gets a face of the wrong parity across: such a box is
        // drawn a pixel wider, to the left, so the X sits exactly mid-face.
        let r = if r.width % 2 == r.height % 2 && r.x > 0 {
            R::new(r.x - 1, r.y, r.width + 1, r.height)
        } else {
            r
        };
        let face = self.button_face(s, r, false);
        let margin = (face.height / 5).max(2);
        let n = face.height.saturating_sub(margin * 2).min(face.width.saturating_sub(margin * 2 + 1));
        if n < 3 {
            return r;
        }
        let x = face.x + (face.width - (n + 1)) / 2;
        let y = face.y + (face.height - n) / 2;
        let ink = hex(self.ink);
        for i in 0..n {
            s.fill(R::new(x + i, y + i, 2, 1), &ink, 0);
            s.fill(R::new(x + n - 1 - i, y + i, 2, 1), &ink, 0);
        }
        r
    }

    /// The design's folder, sixteen by fourteen: a flat tabbed outline. It
    /// is built from pixel rows, so its lines stay one crisp pixel wide.
    pub fn folder(&self, s: &mut Surface, x: u16, y: u16) {
        if x + 16 > s.width || y + 14 > s.height {
            return;
        }
        let line = hex(Rgb::new(0, 0, 0));
        let face = hex(self.folder);
        s.fill(R::new(x, y + 2, 6, 1), &line, 0);
        s.fill(R::new(x, y + 3, 7, 1), &line, 0);
        s.fill(R::new(x, y + 4, 16, 10), &line, 0);
        s.fill(R::new(x + 1, y + 3, 5, 1), &face, 0);
        s.fill(R::new(x + 1, y + 4, 6, 1), &face, 0);
        s.fill(R::new(x + 1, y + 5, 14, 8), &face, 0);
    }

    /// The design's document: a white sheet with a turned corner.
    pub fn document(&self, s: &mut Surface, x: u16, y: u16) {
        if x + 16 > s.width || y + 14 > s.height {
            return;
        }
        let line = hex(Rgb::new(0, 0, 0));
        let paper = hex(Rgb::new(255, 255, 255));
        s.fill(R::new(x + 3, y, 7, 14), &line, 0);
        s.fill(R::new(x + 10, y + 3, 3, 11), &line, 0);
        s.fill(R::new(x + 4, y + 1, 5, 12), &paper, 0);
        s.fill(R::new(x + 9, y + 4, 3, 9), &paper, 0);
        s.fill(R::new(x + 10, y + 1, 1, 1), &line, 0);
        s.fill(R::new(x + 11, y + 2, 1, 1), &line, 0);
        s.fill(R::new(x + 10, y + 2, 1, 1), &paper, 0);
    }

    /// Warp's cursor emphasis: a dotted line just inside the selected row.
    /// NeXTSTEP's white selection carries none.
    pub fn focus(&self, s: &mut Surface, r: R) {
        if self.next() || r.width < 12 || r.height < 8 {
            return;
        }
        let i = inset(r, 2);
        let color = hex(self.select_ink);
        // A dot is a node; very wide rows space them out to stay cheap.
        let step = if i.width > 1400 { 4 } else { 2 };
        for x in (i.x..i.x + i.width).step_by(step) {
            s.fill(R::new(x, i.y, 1, 1), &color, 0);
            s.fill(R::new(x, i.y + i.height - 1, 1, 1), &color, 0);
        }
        for y in (i.y..i.y + i.height).step_by(2) {
            s.fill(R::new(i.x, y, 1, 1), &color, 0);
            s.fill(R::new(i.x + i.width - 1, y, 1, 1), &color, 0);
        }
    }

    /// CORE's media transport draws rounded, flat buttons with glyphs that
    /// fill them, labelled in the terminal's face. Make them the desktop's
    /// own push buttons: square, bevelled, a small dark glyph on the window
    /// face, the labels in the desktop's type. The surface must carry the
    /// bundled UI text.
    pub fn dress_transport(&self, s: &mut Surface) {
        let mut faces = Vec::new();
        for node in &mut s.nodes {
            match node {
                Primitive::Text { mono, .. } => *mono = false,
                Primitive::Fill {
                    rect,
                    color,
                    radius,
                } if *radius > 2 && rect.height >= 12 && rect.width >= 12 => {
                    *radius = 0;
                    *color = hex(self.face);
                    faces.push(*rect);
                }
                _ => {}
            }
        }
        for node in &mut s.nodes {
            let Primitive::Icon { rect, color, .. } = node else {
                continue;
            };
            let Some(face) = faces
                .iter()
                .find(|f| rect.x >= f.x && rect.x + rect.width <= f.x + f.width && f.width <= 64)
            else {
                continue;
            };
            // A glyph a little over half the button, as a tape deck's are.
            let side = (face.height * 5 / 9).clamp(8, 16).min(rect.width);
            *rect = R::new(
                face.x + (face.width - side) / 2,
                face.y + (face.height - side) / 2,
                side,
                side,
            );
            *color = hex(self.ink);
        }
        for r in faces {
            if self.next() {
                self.frame(s, r, self.light, self.dark);
                let i = inset(r, 1);
                s.fill(
                    R::new(i.x, i.y + i.height - 1, i.width, 1),
                    &hex(self.shadow),
                    0,
                );
                s.fill(
                    R::new(i.x + i.width - 1, i.y, 1, i.height),
                    &hex(self.shadow),
                    0,
                );
            } else {
                let body = R::new(r.x, r.y, r.width - 1, r.height - 1);
                s.fill(
                    R::new(r.x + 1, r.y + r.height - 1, r.width - 1, 1),
                    &hex(self.dark),
                    0,
                );
                s.fill(
                    R::new(r.x + r.width - 1, r.y + 1, 1, r.height - 1),
                    &hex(self.dark),
                    0,
                );
                self.frame(s, body, self.light, self.shadow);
            }
        }
    }

    /// Redraw the embedded player's own chrome in this desktop's style. The
    /// helper owns the geometry and the pointer targets, so every control
    /// stays where it was; only the frames, faces and type change.
    pub fn dress_player(&self, s: &mut Surface) {
        const PAD: u16 = 12;
        const TOP: u16 = 43;
        let (w, h) = (s.width, s.height);
        let within = |inner: &R, outer: &R| {
            inner.x >= outer.x
                && inner.y >= outer.y
                && inner.x + inner.width <= outer.x + outer.width
                && inner.y + inner.height <= outer.y + outer.height
        };
        let Some(old) = s.nodes.iter().find_map(|node| match node {
            Primitive::Fill { rect, .. }
                if rect.x == PAD && rect.y == TOP && rect.width + PAD * 2 == w =>
            {
                Some(*rect)
            }
            _ => None,
        }) else {
            return;
        };
        let buttons: Vec<(R, String)> = s
            .hits
            .iter()
            .filter(|hit| {
                matches!(
                    hit.action.as_str(),
                    "previous" | "play" | "stop" | "next" | "shuffle" | "repeat"
                )
            })
            .map(|hit| (hit.rect, hit.action.clone()))
            .collect();
        let zone = |action: &str| {
            s.hits
                .iter()
                .find(|hit| hit.action == action)
                .map(|hit| hit.rect)
        };
        let (seek, volume) = (zone("seek"), zone("volume"));
        // The pane's strip already names the player, so the display takes
        // the helper's heading row and its contents settle in the middle.
        let top = 8;
        let lift = (TOP - top) / 2;
        let display = R::new(old.x, top, old.width, old.y + old.height - top);
        let rest = |rect: &R| {
            buttons
                .iter()
                .find(|(b, _)| b.x == rect.x && b.y == rect.y && b.width == rect.width)
                .is_some()
        };
        let idle = s.nodes.iter().find_map(|node| match node {
            Primitive::Fill { rect, color, .. }
                if buttons.iter().any(|(b, a)| a == "stop" && b == rect) =>
            {
                Some(color.clone())
            }
            _ => None,
        });
        let mut pressed = Vec::new();
        let mut labels = Vec::new();
        let mut kept = Vec::new();
        let (mut groove, mut played, mut level) = (None, None, None);
        let centred = std::mem::take(&mut s.centered_text);
        let right = std::mem::take(&mut s.right_aligned_text);
        for (index, mut node) in std::mem::take(&mut s.nodes).into_iter().enumerate() {
            match &mut node {
                Primitive::Border { .. } => continue,
                Primitive::Fill {
                    rect,
                    color,
                    radius,
                } => {
                    if rect.y + rect.height <= TOP - 3 || (rect.width == w && rect.height == h) {
                        continue;
                    }
                    if *rect == old {
                        continue;
                    }
                    if rest(rect) && buttons.iter().any(|(b, _)| b == rect) {
                        if idle.as_ref().is_some_and(|idle| idle != color) {
                            pressed.push(*rect);
                        }
                        continue;
                    }
                    let thin = rect.width == 1 || rect.height == 1;
                    if thin
                        && (buttons.iter().any(|(b, _)| within(rect, b))
                            || [2, h.saturating_sub(3), old.y + 2, old.y + old.height - 3]
                                .contains(&rect.y)
                            || [2, w.saturating_sub(3), old.x + 2, old.x + old.width - 3]
                                .contains(&rect.x))
                    {
                        continue;
                    }
                    *radius = 0;
                    if within(rect, &old) {
                        rect.y -= lift;
                    } else if seek.is_some_and(|z| within(rect, &z)) {
                        if groove.is_none() {
                            groove = Some(*rect);
                        } else {
                            played = Some(*rect);
                        }
                    } else if volume.is_some_and(|z| within(rect, &z)) {
                        level = Some(*rect);
                    }
                }
                Primitive::Text {
                    rect,
                    text,
                    mono,
                    size,
                    ..
                } => {
                    if rect.y + rect.height <= TOP - 3 {
                        continue;
                    }
                    if let Some((b, _)) = buttons.iter().find(|(b, _)| within(rect, b)) {
                        if !text.is_empty() {
                            let mut words = text.to_lowercase().replace("rep ", "repeat ");
                            if let Some(first) = words.get_mut(0..1) {
                                first.make_ascii_uppercase();
                            }
                            labels.push((*b, words));
                        }
                        continue;
                    }
                    *mono = false;
                    *size = (*size).min(FONT);
                    if within(rect, &old) {
                        rect.y -= lift;
                    }
                }
                Primitive::Icon { rect, .. } => {
                    if let Some((b, _)) = buttons.iter().find(|(b, _)| within(rect, b)) {
                        let side = 17.min(b.width).min(b.height);
                        let nudge = u16::from(pressed.contains(b));
                        *rect = R::new(
                            b.x + (b.width - side) / 2 + nudge,
                            b.y + (b.height - side) / 2 + nudge,
                            side,
                            side,
                        );
                    }
                }
                _ => {}
            }
            kept.push((index as u16, node));
        }
        s.fill(R::new(0, 0, w, h), &hex(self.face), 0);
        self.sink(s, display, self.field);
        for (b, _) in &buttons {
            self.button_face(s, *b, pressed.contains(b));
        }
        if let Some(g) = groove {
            let around = R::new(
                g.x.saturating_sub(1),
                g.y.saturating_sub(1),
                g.width + 2,
                g.height + 2,
            );
            self.sink(s, around, self.trough);
        }
        // The helper's own groove would cover the trough just drawn.
        let mut first = groove.is_some();
        for (index, node) in kept {
            if first {
                if let Primitive::Fill { rect, .. } = &node {
                    if Some(*rect) == groove {
                        first = false;
                        continue;
                    }
                }
            }
            let at = s.nodes.len() as u16;
            if centred.contains(&index) {
                s.centered_text.push(at);
            }
            if right.contains(&index) {
                s.right_aligned_text.push(at);
            }
            s.nodes.push(node);
        }
        for (b, words) in labels {
            let nudge = u16::from(pressed.contains(&b));
            label_centered(
                s,
                R::new(b.x + nudge, b.y + nudge, b.width - 1, b.height - 1),
                words,
                self.ink,
                FONT,
                false,
            );
        }
        // A slider carries a thumb where its filled part ends.
        if let (Some(g), Some(p)) = (
            groove,
            played.or(groove.map(|g| R::new(g.x, g.y, 0, g.height))),
        ) {
            let x = (p.x + p.width)
                .saturating_sub(5)
                .clamp(g.x, (g.x + g.width).saturating_sub(10));
            self.knob(s, R::new(x, g.y.saturating_sub(4), 10, g.height + 8));
        }
        if let (Some(z), Some(l)) = (volume, level) {
            let x = (l.x + l.width)
                .saturating_sub(5)
                .clamp(z.x, (z.x + z.width).saturating_sub(10));
            self.knob(s, R::new(x, l.y.saturating_sub(7), 10, 17));
        }
    }

    /// A scroller's arrow button.
    pub fn arrow(&self, s: &mut Surface, r: R, up: bool) {
        let face = self.button_face(s, r, false);
        triangle(s, face, up, self.ink);
    }

    /// A list header's sort direction: a bare triangle, no button face.
    pub fn sort_mark(&self, s: &mut Surface, r: R, up: bool) {
        triangle(s, r, up, self.ink);
    }

    /// A scroller's trough.
    pub fn trough(&self, s: &mut Surface, r: R) {
        s.fill(r, &hex(self.trough), 0);
    }

    /// A scroller's knob. NeXTSTEP's carries a dimple.
    pub fn knob(&self, s: &mut Surface, r: R) {
        self.raise(s, r);
        if self.next() && r.width >= 12 && r.height >= 12 {
            let x = r.x + r.width / 2 - 3;
            let y = r.y + r.height / 2 - 3;
            s.fill(R::new(x, y, 6, 6), &hex(self.shadow), 3);
            s.fill(R::new(x + 1, y + 1, 5, 5), &hex(self.light), 3);
            s.fill(R::new(x + 1, y + 1, 4, 4), &hex(self.face), 2);
        }
    }

    /// A menu word, its mnemonic underlined when `mnemonic` gives the letter's
    /// index. Returns the word's width, or zero when it does not fit.
    pub fn menu_word(
        &self,
        s: &mut Surface,
        at: (u16, u16),
        height: u16,
        word: &str,
        mnemonic: Option<u16>,
        ink: Rgb,
    ) -> u16 {
        let (x, y) = at;
        let w = width(word, FONT, false);
        if x + w + 2 > s.width || y + height > s.height {
            return 0;
        }
        label(s, R::new(x, y, w + 2, height), word, ink, FONT, false);
        let Some(index) = mnemonic.map(usize::from) else {
            return w;
        };
        let before: String = word.chars().take(index).collect();
        let Some(letter) = word.chars().nth(index) else {
            return w;
        };
        let start = x + width(&before, FONT, false).saturating_sub(u16::from(index > 0));
        let baseline = y + height / 2 + FONT / 2 + 1;
        if baseline < s.height {
            s.fill(
                R::new(start, baseline, advance(letter, FONT, false), 1),
                &hex(ink),
                0,
            );
        }
        w
    }
}

pub fn inset(r: R, by: u16) -> R {
    R::new(
        r.x + by,
        r.y + by,
        r.width.saturating_sub(by * 2),
        r.height.saturating_sub(by * 2),
    )
}

/// A solid triangle built from pixel rows, centred in `r`.
fn triangle(s: &mut Surface, r: R, up: bool, color: Rgb) {
    let rows = 4u16.min(r.height).min(r.width / 2);
    if rows == 0 {
        return;
    }
    let cx = r.x + r.width / 2;
    let top = r.y + (r.height - rows) / 2;
    for i in 0..rows {
        let half = if up { i + 1 } else { rows - i };
        s.fill(R::new(cx - half, top + i, half * 2, 1), &hex(color), 0);
    }
}

/// Proportional text, left aligned and vertically centred in `rect`.
pub fn label(s: &mut Surface, rect: R, text: impl Into<String>, color: Rgb, size: u16, bold: bool) {
    if rect.width == 0 || rect.height == 0 {
        return;
    }
    s.nodes.push(Primitive::Text {
        rect,
        text: text.into(),
        color: hex(color),
        size,
        bold,
        mono: false,
    });
}

pub fn label_centered(
    s: &mut Surface,
    rect: R,
    text: impl Into<String>,
    color: Rgb,
    size: u16,
    bold: bool,
) {
    if rect.width == 0 || rect.height == 0 {
        return;
    }
    let node = s.nodes.len() as u16;
    label(s, rect, text, color, size, bold);
    s.centered_text.push(node);
}

pub fn label_right(
    s: &mut Surface,
    rect: R,
    text: impl Into<String>,
    color: Rgb,
    size: u16,
    bold: bool,
) {
    if rect.width == 0 || rect.height == 0 {
        return;
    }
    let node = s.nodes.len() as u16;
    label(s, rect, text, color, size, bold);
    s.right_aligned_text.push(node);
}

/// Give every label the height its type needs. CORE shrinks a label whose
/// box is shorter than its line, which is how a tight row used to change the
/// size of the type in it; a box grown about its middle draws the same line
/// at the size it asked for.
pub fn keep_type_size(s: &mut Surface) {
    if s.cell_size.is_some() {
        return;
    }
    let height = s.height;
    for node in &mut s.nodes {
        if let Primitive::Text { rect, size, .. } = node {
            let line = (*size * 6).div_ceil(5) + 1;
            // A primitive may not leave its surface.
            if rect.height < line && line <= height {
                rect.y = rect
                    .y
                    .saturating_sub((line - rect.height) / 2)
                    .min(height - line);
                rect.height = line;
            }
        }
    }
}

/// One glyph's advance in the bundled sans face, in pixels at `size`.
///
/// The frontend shapes the text; the controller only needs widths to lay
/// words side by side and to underline a mnemonic. These are the Helvetica
/// metrics Liberation Sans was drawn to match.
fn units(c: char) -> u32 {
    match c {
        ' ' | '!' | ',' | '.' | '/' | ':' | ';' | 'I' | '[' | '\\' | ']' | 'f' | 't' => 278,
        '"' => 355,
        '\'' => 191,
        '(' | ')' | '-' | '`' | 'r' | '{' | '}' => 333,
        '*' => 389,
        '+' | '<' | '=' | '>' | '~' => 584,
        '%' => 889,
        '@' => 1015,
        '^' => 469,
        '|' => 260,
        'C' | 'D' | 'H' | 'N' | 'R' | 'U' | 'w' => 722,
        'G' | 'O' | 'Q' => 778,
        'F' | 'T' | 'Z' => 611,
        'J' | 'c' | 'k' | 's' | 'v' | 'x' | 'y' | 'z' => 500,
        'M' | 'm' => 833,
        'W' => 944,
        'i' | 'j' | 'l' => 222,
        'A' | 'B' | 'E' | 'K' | 'P' | 'S' | 'V' | 'X' | 'Y' | '&' => 667,
        '…' => 1000,
        c if c.is_ascii() => 556,
        // Anything wider than Latin is rare in a label; err on the wide side.
        _ => 1000,
    }
}

fn advance(c: char, size: u16, bold: bool) -> u16 {
    let units = units(c) * if bold { 107 } else { 100 } / 100;
    ((units * u32::from(size) + 500) / 1000) as u16
}

/// A label's width in pixels, rounded up.
pub fn width(text: &str, size: u16, bold: bool) -> u16 {
    let units: u32 = text
        .chars()
        .map(|c| units(c) * if bold { 107 } else { 100 } / 100)
        .sum();
    (units * u32::from(size))
        .div_ceil(1000)
        .min(u32::from(u16::MAX)) as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desk(chrome: Chrome) -> Desk {
        let theme = crate::ui::theme::tests_support::theme(match chrome {
            Chrome::Warp => "os2-warp",
            Chrome::Nextstep => "nextstep",
        });
        theme.rack.desk().expect("a desktop theme")
    }

    #[test]
    fn every_control_stays_inside_its_surface() {
        for chrome in [Chrome::Warp, Chrome::Nextstep] {
            let d = desk(chrome);
            let mut s = Surface::new(200, 120, hex(d.face)).with_bundled_ui_text();
            d.raise(&mut s, R::new(0, 0, 200, 24));
            d.sink(&mut s, R::new(4, 30, 192, 60), d.field);
            d.button(&mut s, R::new(4, 94, 60, 22), "Yank", false);
            d.button(&mut s, R::new(70, 94, 60, 22), "Hidden", true);
            d.strip(&mut s, R::new(0, 0, 200, 22), "Preview", true, 20);
            d.close(&mut s, R::new(180, 3, 16, 16));
            d.folder(&mut s, 8, 34);
            d.document(&mut s, 8, 54);
            d.arrow(&mut s, R::new(179, 31, 17, 17), true);
            d.trough(&mut s, R::new(179, 48, 17, 24));
            d.knob(&mut s, R::new(179, 48, 17, 20));
            d.groove(&mut s, 0, 22, 200);
            assert!(d.menu_word(&mut s, (8, 0), 22, "Places", Some(4), d.ink) > 0);
            s.validate().unwrap();
        }
    }

    #[test]
    fn the_two_desktops_differ_where_their_originals_did() {
        let warp = desk(Chrome::Warp);
        let next = desk(Chrome::Nextstep);
        assert_eq!(warp.select, Rgb::new(0, 0, 128));
        assert_eq!(warp.select_ink, Rgb::new(255, 255, 255));
        assert!(!warp.scroller_left());
        // A NeXTSTEP browser selects in white on the window's grey.
        assert_eq!(next.select, Rgb::new(255, 255, 255));
        assert_eq!(next.list, next.face);
        assert_eq!(next.title, Rgb::new(0, 0, 0));
        assert!(next.scroller_left());
    }

    #[test]
    fn widths_follow_the_sans_metrics() {
        assert_eq!(width("", FONT, false), 0);
        // "Places": 667 + 222 + 556 + 500 + 556 + 500 units at 13 pixels.
        assert_eq!(width("Places", FONT, false), 40);
        assert!(width("Places", FONT, true) > width("Places", FONT, false));
    }

    #[test]
    fn a_window_managers_close_box_is_drawn_as_it_is_or_an_x_stands_in() {
        let dir = std::env::temp_dir().join(format!("starfold-wm-close-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("close.png");
        let mut art = starcore::image::RgbaImage::new(15, 15);
        art.put_pixel(7, 7, starcore::image::Rgba([0, 0, 0, 255]));
        art.save(&path).unwrap();
        let close = load_wm_close(&path).expect("a 15 px close box loads");
        assert_eq!((close.width, close.height), (15, 15));
        assert!(load_wm_close(&dir.join("missing.png")).is_none());
        std::fs::remove_dir_all(&dir).unwrap();

        let d = desk(Chrome::Nextstep);
        let sprites = |s: &Surface| {
            s.nodes
                .iter()
                .filter_map(|n| match n {
                    Primitive::Sprite { rect, insets, .. } => Some((*rect, *insets)),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let paths = |s: &Surface| s.nodes.iter().filter(|n| matches!(n, Primitive::Path { .. })).count();

        // Centred at its own size, never stretched, with its picture sent.
        let mut s = Surface::new(100, 60, hex(d.face)).with_bundled_ui_text();
        d.close_with(&mut s, R::new(70, 10, 22, 22), Some(&close));
        assert_eq!(sprites(&s), vec![(R::new(73, 13, 15, 15), None)]);
        assert!(s.assets.contains_key(&close.asset));
        assert_eq!(paths(&s), 0);
        s.validate().unwrap();

        assert_eq!(close_side(10, 24, Some(&close)), 15);
        assert_eq!(close_side(18, 24, Some(&close)), 18);
        assert_eq!(close_side(10, 12, Some(&close)), 10);
        assert_eq!(close_side(10, 24, None), 10);

        // Too small a box, or no window manager's: the X, exactly centred
        // on the button's face in either chrome.
        for chrome in [Chrome::Warp, Chrome::Nextstep] {
            let d = desk(chrome);
            for (r, art) in [
                (R::new(70, 10, 12, 12), Some(&close)),
                (R::new(70, 10, 18, 18), None),
                (R::new(70, 10, 17, 17), None),
                (R::new(70, 10, 18, 17), None),
            ] {
                let mut s = Surface::new(100, 60, hex(d.face)).with_bundled_ui_text();
                let drawn = d.close_with(&mut s, r, art);
                assert!(sprites(&s).is_empty());
                assert_eq!(paths(&s), 0);
                assert_eq!(drawn.x + drawn.width, r.x + r.width, "the right edge stays put");
                let mut probe = Surface::new(100, 60, hex(d.face));
                let face = d.button_face(&mut probe, drawn, false);
                let ink: Vec<R> = s
                    .nodes
                    .iter()
                    .filter_map(|n| match n {
                        Primitive::Fill { rect, color, .. }
                            if *color == hex(d.ink) && rect.width == 2 && rect.height == 1 =>
                        {
                            Some(*rect)
                        }
                        _ => None,
                    })
                    .collect();
                assert!(!ink.is_empty(), "{chrome:?} {r:?}");
                let left = ink.iter().map(|r| r.x).min().unwrap();
                let right = ink.iter().map(|r| r.x + r.width).max().unwrap();
                let top = ink.iter().map(|r| r.y).min().unwrap();
                let bottom = ink.iter().map(|r| r.y + 1).max().unwrap();
                assert_eq!(left - face.x, face.x + face.width - right, "{chrome:?} {r:?} across");
                assert_eq!(top - face.y, face.y + face.height - bottom, "{chrome:?} {r:?} down");
            }
        }
    }
}
