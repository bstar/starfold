//! The portal renders directly into a pixel surface. Its input targets are the
//! rectangles painted in the last presented viewport.
use super::*;
use crate::ui::{
    desk::{self, label, label_centered, label_right, Desk},
    rack::hex,
};
use starcore::native_surface::{Cursor, PixelRect as R, Surface, TextCaret};
use starcore::terminal_graphics::protocol::{Component, Scene, Viewport};

#[derive(Clone, Copy)]
enum Hit {
    Parent,
    Home,
    Cancel,
    Submit,
    Row(usize),
    Field,
}

impl Hit {
    fn cursor(self) -> Cursor {
        match self {
            Self::Field => Cursor::Text,
            _ => Cursor::Pointer,
        }
    }
}

#[derive(Default)]
pub(super) struct Native {
    viewport: Option<Viewport>,
    hits: Vec<(R, Hit)>,
    last_folder: Option<(PathBuf, [u32; 2], Instant)>,
}

impl Native {
    fn target(&mut self, s: &mut Surface, r: R, hit: Hit) {
        self.hits.push((r, hit));
        s.cursor(r, hit.cursor());
    }

    fn hit(&self, [x, y]: [u32; 2]) -> Option<Hit> {
        let v = self.viewport?;
        if x >= v.width || y >= v.height {
            return None;
        }
        self.hits
            .iter()
            .rev()
            .find(|(rect, _)| rect.contains(x as u16, y as u16))
            .map(|(_, hit)| *hit)
    }
    fn button(&mut self, s: &mut Surface, d: &Desk, r: R, text: &str, hit: Hit) {
        if matches!(hit, Hit::Submit) {
            s.fill(r, &hex(d.title), 6);
            let ink = d
                .title
                .best_contrast_against(&[starcore::theme::WHITE, starcore::theme::BLACK]);
            label_centered(s, r, text, ink, 14, true);
        } else {
            d.button(s, r, text, false);
        }
        self.target(s, r, hit);
    }
}

impl App {
    #[cfg(feature = "native-window")]
    pub(crate) fn picker_cursor(&self, pixel: [u32; 2]) -> Option<Cursor> {
        self.picker.as_ref()?.native.hit(pixel).map(Hit::cursor)
    }

    pub(in crate::ui::app) fn cancel_picker_click(&mut self) {
        if let Some(picker) = &mut self.picker {
            picker.native.last_folder = None;
        }
    }

    pub(in crate::ui::app) fn picker_pointer(
        &mut self,
        action: &str,
        button: u8,
        cell: [u16; 2],
        pixel: Option<[u32; 2]>,
    ) {
        let picker = self.picker.as_mut().unwrap();
        let Some(v) = picker.native.viewport else {
            return;
        };
        let [x, y] = pixel.unwrap_or_else(|| {
            [
                (2 * u32::from(cell[0]) + 1) * v.width / (2 * u32::from(v.columns)),
                (2 * u32::from(cell[1]) + 1) * v.height / (2 * u32::from(v.rows)),
            ]
        });
        if matches!(action, "move" | "up") {
            return;
        }
        let previous = picker.native.last_folder.take();
        if x >= v.width || y >= v.height {
            return;
        }
        if matches!(action, "scroll_up" | "scroll_down") {
            let delta = if action == "scroll_up" { -3 } else { 3 };
            picker.first = picker.first.saturating_add_signed(delta);
            self.core.send(Command::CursorBy(delta as i32));
            self.repaint = true;
            return;
        }
        if action != "down" || button != 0 {
            return;
        }
        let Some(target) = picker.native.hit([x, y]) else {
            return;
        };
        self.repaint = true;
        picker.error = None;
        match target {
            Hit::Parent => self.core.send(Command::Back),
            Hit::Home => self.core.send(Command::Push(self.view.home.clone())),
            Hit::Cancel => self.quit = true,
            Hit::Submit => self.confirm_picker(),
            Hit::Field => {
                if let Some(name) = &mut picker.name {
                    let text = name.text();
                    let offset = text
                        .char_indices()
                        .map(|(i, _)| i)
                        .chain([text.len()])
                        .min_by_key(|&i| {
                            desk::width(&text[..i], 14, false)
                                .abs_diff((x as u16).saturating_sub(110))
                        })
                        .unwrap_or_default();
                    name.set_cursor(offset);
                }
            }
            Hit::Row(index) => {
                let Some(path) = self.view.rows.path(index) else {
                    return;
                };
                self.core.send(Command::CursorTo(index));
                let state = self.core.state();
                let Some(entry) = state.cursor_entry().filter(|e| e.path == path) else {
                    return;
                };
                let folder =
                    entry.kind == EntryKind::Dir || entry.link_kind == Some(EntryKind::Dir);
                let mark = picker.multiple && entry.kind == EntryKind::File;
                drop(state);
                if folder {
                    let now = Instant::now();
                    if previous.is_some_and(|(last, [px, py], at)| {
                        last == path
                            && now.duration_since(at) < starcore::mouse::DOUBLE_CLICK
                            && px.abs_diff(x) <= 5
                            && py.abs_diff(y) <= 5
                    }) {
                        self.picker_enter();
                    } else {
                        picker.native.last_folder = Some((path.to_owned(), [x, y], now));
                    }
                } else if mark {
                    self.core.send(Command::ToggleMark);
                }
            }
        }
    }

    pub(in crate::ui::app) fn picker_scene(&mut self, viewport: Viewport) -> Scene {
        use std::hash::{Hash, Hasher};
        let (w, h) = (viewport.width as u16, viewport.height as u16);
        self.refresh();
        let count = usize::from(h.saturating_sub(184) / 30).min(180);
        self.resize_row_windows(count.max(1));
        let picker = self.picker.as_mut().unwrap();
        let ui = &mut picker.native;
        ui.viewport = Some(viewport);
        ui.hits.clear();
        let p = &self.theme.rack;
        let d = p
            .desk()
            .unwrap_or_else(|| Desk::new(desk::Chrome::Outline, p));
        let mut s = Surface::new(w, h, hex(d.face)).with_bundled_ui_text();
        let mut targets = std::collections::hash_map::DefaultHasher::new();
        self.view.rows.listing_revision.hash(&mut targets);
        self.view.active_dir.hash(&mut targets);
        if w >= 300 && h >= 214 {
            let (title, submit) = if picker.name.is_some() {
                ("Save as", "Save")
            } else if picker.directory {
                ("Choose folder", "Select")
            } else if picker.multiple {
                ("Open files", "Open")
            } else {
                ("Open file", "Open")
            };
            label(&mut s, R::new(20, 10, w - 190, 34), title, d.ink, 19, true);
            ui.button(&mut s, &d, R::new(w - 159, 12, 66, 30), "Home", Hit::Home);
            ui.button(&mut s, &d, R::new(w - 85, 12, 65, 30), "Up", Hit::Parent);
            let path = R::new(18, 52, w - 36, 32);
            d.sink(&mut s, path, d.field);
            d.folder(&mut s, 28, 60);
            label(
                &mut s,
                R::new(52, 52, w - 82, 32),
                self.view.active_dir.to_string_lossy(),
                d.ink,
                14,
                false,
            );
            let list = R::new(18, 94, w - 36, h - 182);
            d.sink(&mut s, list, d.list);
            let rows = self.view.rows.window();
            // A press must not move its row out from under the second click.
            let cursor = self.view.cursor;
            picker.first = picker
                .first
                .min(cursor)
                .max(cursor.saturating_sub(count.saturating_sub(1)))
                .min(self.view.rows.len().saturating_sub(count));
            picker.first.hash(&mut targets);
            for (i, row) in rows
                .cached
                .iter()
                .skip(picker.first.saturating_sub(rows.first))
                .take(count)
                .enumerate()
            {
                let index = picker.first + i;
                let selected =
                    self.view.cursor == index || matches!(row.mark, panels::stack::Mark::Marked);
                let y = 96 + i as u16 * 30;
                let r = R::new(21, y, w - 48, 29);
                if selected {
                    s.fill(r, &hex(d.select), 4);
                }
                let color = if selected { d.select_ink } else { d.ink };
                let folder = row.kind == panels::stack::Kind::Dir || row.name.ends_with('/');
                if folder {
                    d.folder(&mut s, 31, y + 7);
                } else {
                    d.file_icon(&mut s, 31, y + 7, &row.name);
                }
                let extra = if w >= 660 {
                    260
                } else if w >= 450 {
                    110
                } else {
                    0
                };
                label(
                    &mut s,
                    R::new(56, y, w - 92 - extra, 29),
                    row.name.trim_end_matches('/'),
                    color,
                    14,
                    folder,
                );
                if extra > 0 {
                    label_right(
                        &mut s,
                        R::new(w - 135, y, 96, 29),
                        if folder { "Folder" } else { &row.size },
                        d.dim,
                        12,
                        false,
                    );
                }
                if extra > 110 {
                    label_right(
                        &mut s,
                        R::new(w - 294, y, 142, 29),
                        &row.time,
                        d.dim,
                        12,
                        false,
                    );
                }
                ui.target(&mut s, r, Hit::Row(index));
            }
            let total = self.view.rows.len();
            if total == 0 {
                label_centered(
                    &mut s,
                    list,
                    if self.view.loading {
                        "Loading…"
                    } else {
                        "Empty folder"
                    },
                    d.dim,
                    14,
                    false,
                );
            } else if total > count {
                let track = list.height - 8;
                let thumb = (usize::from(track) * count / total).max(12) as u16;
                let offset = usize::from(track - thumb) * picker.first / (total - count);
                s.fill(R::new(w - 25, 98 + offset as u16, 4, thumb), &hex(d.dim), 2);
            }
            if let Some(name) = &picker.name {
                label(
                    &mut s,
                    R::new(20, h - 80, 78, 32),
                    "File name",
                    d.ink,
                    13,
                    true,
                );
                let field = R::new(100, h - 80, w - 120, 32);
                d.sink(&mut s, field, d.field);
                let node = s.nodes.len() as u16;
                label(
                    &mut s,
                    R::new(110, h - 80, w - 140, 32),
                    name.text(),
                    d.ink,
                    14,
                    false,
                );
                s.text_carets.push(TextCaret {
                    node,
                    byte: name.cursor(),
                    color: hex(d.title),
                });
                ui.target(&mut s, field, Hit::Field);
            } else {
                label(
                    &mut s,
                    R::new(20, h - 80, w - 40, 32),
                    if picker.directory {
                        "Double-click to enter · Select returns the current folder"
                    } else if picker.multiple {
                        "Click files to mark · Double-click folders to enter"
                    } else {
                        "Select a file · Double-click folders to enter"
                    },
                    d.dim,
                    13,
                    false,
                );
            }
            if let Some(error) = picker.error.or(self.view.error.as_deref()) {
                label(
                    &mut s,
                    R::new(20, h - 42, w - 232, 32),
                    error,
                    self.theme.error,
                    13,
                    true,
                );
            }
            ui.button(
                &mut s,
                &d,
                R::new(w - 206, h - 42, 86, 32),
                "Cancel",
                Hit::Cancel,
            );
            ui.button(
                &mut s,
                &d,
                R::new(w - 112, h - 42, 92, 32),
                submit,
                Hit::Submit,
            );
        } else {
            label_centered(
                &mut s,
                R::new(0, 0, w, h),
                "Enlarge the window",
                d.ink,
                13,
                false,
            );
        }
        Scene {
            revision: 0,
            interaction: targets.finish(),
            scroll_interaction: None,
            list_page: None,
            viewport,
            background: hex(d.face),
            foreground: hex(d.ink),
            accent: hex(d.title),
            border: hex(d.shadow),
            spans: vec![],
            components: vec![Component::Surface {
                rect: Rect::new(0, 0, viewport.columns, viewport.rows).into(),
                surface: s,
            }],
            placements: vec![],
            resize_handles: vec![],
            pointer_regions: vec![],
            indicator: None,
        }
    }
}
