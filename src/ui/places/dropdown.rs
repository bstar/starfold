//! Native Places menu. Row geometry and actions are captured together so
//! discovery cannot redirect a click to a different mount between frames.
use super::*;
use crate::ui::{
    desk::{self, Desk, FONT, SMALL},
    rack::hex,
};
use starcore::native_surface::{Cursor, PixelRect as R, Surface};
use starcore::terminal_graphics::{
    placement::Placement,
    protocol::{Component, Scene, Viewport},
};

#[derive(Debug, Clone, Hash)]
enum Hit {
    Tab(Tab),
    Quick(PlaceGroup, PathBuf),
    Item {
        group: PlaceGroup,
        path: PathBuf,
        more: bool,
    },
    Key(KeyCode),
    Back,
    Bookmark,
}

#[derive(Debug, Default)]
pub(crate) struct Dropdown {
    tab: Option<Tab>,
    hits: Vec<(R, Hit)>,
    bounds: Option<R>,
    more: Option<(PlaceGroup, PathBuf)>,
    command: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Tab {
    Folders,
    Usb,
    Bookmarks,
    Other,
}

impl Tab {
    const ALL: [Self; 4] = [Self::Folders, Self::Usb, Self::Bookmarks, Self::Other];

    fn of(item: &PlaceItem) -> Self {
        match item.group {
            PlaceGroup::Standard => Self::Folders,
            PlaceGroup::Bookmarks => Self::Bookmarks,
            PlaceGroup::Devices | PlaceGroup::Volumes
                if item
                    .info
                    .as_ref()
                    .and_then(|info| info.transport.as_deref())
                    .is_some_and(|t| t.eq_ignore_ascii_case("usb")) =>
            {
                Self::Usb
            }
            _ => Self::Other,
        }
    }
}

impl Dropdown {
    pub(super) fn accepts(&self, item: &PlaceItem) -> bool {
        self.tab.is_none_or(|t| t == Tab::of(item))
    }
}

impl Places {
    pub(crate) fn begin_dropdown(&mut self) {
        self.switch_tab(Tab::Folders);
    }

    pub(super) fn select_mount_tab(&mut self, index: usize) {
        if self.dropdown.tab.is_some() {
            self.switch_tab(Tab::of(&self.items[index]));
        }
    }

    fn switch_tab(&mut self, tab: Tab) {
        if self.dropdown.tab != Some(tab) {
            self.dropdown.tab = Some(tab);
            self.search = TextInput::single();
            self.notice = None;
            self.selected = 0;
            self.scroll = 0;
        }
    }

    pub(super) fn dropdown_key(&mut self, key: KeyEvent) -> Option<PlaceAction> {
        if self.dropdown.more.is_none() && matches!(self.mode, Mode::Browse) {
            let tab = self.dropdown.tab?;
            let empty = self.search.text().is_empty();
            let back = match key.code {
                KeyCode::Tab => key.modifiers.contains(KeyModifiers::SHIFT),
                KeyCode::BackTab => true,
                KeyCode::Left | KeyCode::Right if empty => key.code == KeyCode::Left,
                _ => return None,
            };
            let n = Tab::ALL.len();
            let index = Tab::ALL.iter().position(|t| *t == tab)?;
            self.switch_tab(Tab::ALL[(index + if back { n - 1 } else { 1 }) % n]);
            return Some(PlaceAction::Consumed);
        }
        self.dropdown.more.as_ref()?;
        let commands: Vec<_> = self
            .dropdown
            .hits
            .iter()
            .filter_map(|(_, hit)| match hit {
                Hit::Key(key) => Some(*key),
                _ => None,
            })
            .collect();
        match key.code {
            KeyCode::Esc | KeyCode::Left => self.dropdown.more = None,
            KeyCode::Down | KeyCode::Tab => {
                self.dropdown.command =
                    (self.dropdown.command + 1).min(commands.len().saturating_sub(1))
            }
            KeyCode::Up => self.dropdown.command = self.dropdown.command.saturating_sub(1),
            KeyCode::Enter => {
                self.dropdown.more = None;
                if let Some(code) = commands.get(self.dropdown.command) {
                    return Some(self.handle_browse(KeyEvent::new(*code, KeyModifiers::NONE)));
                }
            }
            _ => {
                self.dropdown.more = None;
                return None;
            }
        }
        Some(PlaceAction::Consumed)
    }

    pub(crate) fn dropdown_pointer(
        &mut self,
        action: &str,
        button: u8,
        x: u32,
        y: u32,
    ) -> Option<PlaceAction> {
        let bounds = self.dropdown.bounds?;
        let inside = x < u32::from(bounds.x) + u32::from(bounds.width)
            && y < u32::from(bounds.y) + u32::from(bounds.height)
            && bounds.contains(x as u16, y as u16);
        if !inside {
            return Some(if action == "down" {
                PlaceAction::Close
            } else {
                PlaceAction::Consumed
            });
        }
        if matches!(action, "scroll_up" | "scroll_down") {
            self.dropdown.more = None;
            if matches!(self.mode, Mode::Browse) {
                self.scroll(action == "scroll_down");
            }
            return Some(PlaceAction::Consumed);
        }
        if !matches!(action, "down" | "move") {
            return Some(PlaceAction::Consumed);
        }
        let item = self
            .dropdown
            .hits
            .iter()
            .find(|(r, _)| r.contains(x as u16 - bounds.x, y as u16 - bounds.y))
            .map(|(_, hit)| hit.clone());
        let press = action == "down";
        let result = match item {
            Some(Hit::Quick(group, path)) if press && button == 0 => {
                if self
                    .items
                    .iter()
                    .any(|i| i.group == group && i.path == path)
                {
                    PlaceAction::Open(path)
                } else {
                    PlaceAction::Consumed
                }
            }
            Some(Hit::Tab(tab)) if press && button == 0 => {
                self.switch_tab(tab);
                PlaceAction::Consumed
            }
            Some(Hit::Item { group, path, more }) => {
                let Some(index) = self
                    .filtered_items()
                    .iter()
                    .position(|&i| self.items[i].group == group && self.items[i].path == path)
                else {
                    return Some(PlaceAction::Consumed);
                };
                self.selected = index;
                if press && (more || button != 0) {
                    self.dropdown.command = 0;
                    self.dropdown.more = Some((group, path));
                    PlaceAction::Consumed
                } else if press {
                    PlaceAction::Open(path)
                } else {
                    PlaceAction::Consumed
                }
            }
            Some(Hit::Key(code)) if !press && self.dropdown.more.is_some() => {
                if let Some(i) = self
                    .dropdown
                    .hits
                    .iter()
                    .filter(|(_, h)| matches!(h, Hit::Key(_)))
                    .position(|(_, h)| matches!(h,Hit::Key(k) if *k == code))
                {
                    self.dropdown.command = i;
                }
                PlaceAction::Consumed
            }
            Some(Hit::Key(code)) if press && button == 0 => {
                self.dropdown.more = None;
                self.handle(KeyEvent::new(code, KeyModifiers::NONE))
            }
            Some(Hit::Bookmark) if press && button == 0 => PlaceAction::BookmarkHere,
            Some(Hit::Back) if press => {
                self.dropdown.more = None;
                PlaceAction::Consumed
            }
            _ => PlaceAction::Consumed,
        };
        Some(result)
    }

    pub(crate) fn mount_dropdown(&mut self, scene: &mut Scene, d: Desk, anchor: (u16, u16)) {
        use std::hash::{Hash, Hasher};
        let Viewport {
            width,
            height,
            columns,
            rows: screen_rows,
            ..
        } = scene.viewport;
        let (x, y) = anchor;
        let available = (width as u16).saturating_sub(x + 8);
        let w = available.min(376);
        let room = (height as u16).saturating_sub(y + 8);
        if w < 156 || room < 120 {
            return;
        }
        let step = 32.min(room / 5);
        if self.dropdown.tab.is_none() {
            self.switch_tab(Tab::Folders);
        }
        let mut rows = self.rows();
        if self.dropdown.tab != Some(Tab::Other) {
            rows.retain(|r| matches!(r, Row::Item(_)));
        }
        let mut commands = Vec::new();
        if let Some((group, path)) = &self.dropdown.more {
            if let Some(item) = self
                .selected_item()
                .filter(|i| i.group == *group && i.path == *path)
            {
                commands.push(("Details", "F3", KeyCode::F(3)));
                if item.group == PlaceGroup::Bookmarks {
                    commands.push(("Rename", "F2", KeyCode::F(2)));
                    commands.push(("Remove bookmark", "Del", KeyCode::Delete));
                }
                if item.unmount_source.is_some() {
                    commands.push(("Unmount", "F6", KeyCode::F(6)));
                }
                if item.info.is_some() {
                    commands.push(("Empty trash", "F7", KeyCode::F(7)));
                }
            } else {
                self.dropdown.more = None;
            }
        }
        let more = !commands.is_empty();
        let visible = if more {
            commands.len()
        } else {
            rows.len()
                .max(1)
                .min(usize::from((room / step).saturating_sub(4).min(16)))
        };
        let details =
            matches!(self.mode, Mode::Details).then(|| detail_lines(self.selected_item()));
        let h = match &self.mode {
            Mode::Browse => (visible as u16 + if more { 1 } else { 4 }) * step,
            Mode::Details => (details.as_ref().unwrap().len() as u16 * 24 + 2 * step).min(room),
            _ => 4 * step,
        };
        let quick = available >= 440
            && !more
            && matches!(self.mode, Mode::Browse)
            && self.dropdown.tab == Some(Tab::Folders)
            && self.search.text().is_empty();
        let w = if quick { 440 } else { w };
        let h = if quick {
            h.max((step * 10).min(room))
        } else {
            h
        };
        let target = R::new(x, y, w, h);
        let mut surface = Surface::new(w, h, hex(d.shadow)).with_bundled_ui_text();
        let s = &mut surface;
        s.fill(R::new(1, 1, w - 2, h - 2), &hex(d.face), 0);
        let mut hits = Vec::new();
        if let Some(lines) = details {
            desk::label(
                s,
                R::new(14, 0, w - 28, step),
                "‹   Details",
                d.title,
                FONT,
                true,
            );
            hits.push((R::new(0, 0, w, step), Hit::Key(KeyCode::Esc)));
            let line_h = ((h - 2 * step) / lines.len() as u16).max(16);
            for (i, (label, value)) in lines.into_iter().enumerate() {
                let top = step + i as u16 * line_h;
                if top + line_h > h - step {
                    break;
                }
                let split = (w / 3).min(110);
                desk::label(
                    s,
                    R::new(14, top, split - 14, line_h),
                    if i == 0 { "Name" } else { label },
                    d.dim,
                    SMALL,
                    false,
                );
                desk::label(
                    s,
                    R::new(split, top, w - split - 12, line_h),
                    value,
                    d.ink,
                    SMALL,
                    false,
                );
            }
            let open = R::new(0, h - step, w, step);
            desk::label_centered(s, open, "Open location", d.title, FONT, true);
            hits.push((open, Hit::Key(KeyCode::Enter)));
        } else if !matches!(self.mode, Mode::Browse) {
            self.draw_form(s, d, step, &mut hits);
        } else if more {
            let title = self.selected_item().unwrap().name.clone();
            desk::label(
                s,
                R::new(14, 0, w - 26, step),
                format!("‹   {title}"),
                d.title,
                FONT,
                true,
            );
            hits.push((R::new(0, 0, w, step), Hit::Back));
            for (i, (label, hint, key)) in commands.into_iter().enumerate() {
                let top = (i as u16 + 1) * step;
                let active = self.dropdown.command == i;
                if active {
                    s.fill(
                        R::new(5, top + 1, w - 10, step - 2),
                        &hex(d.face.mix(d.title, 0.13)),
                        4,
                    );
                }
                desk::label(
                    s,
                    R::new(16, top, w - 70, step),
                    label,
                    if active { d.title } else { d.ink },
                    FONT,
                    active,
                );
                desk::label_right(s, R::new(w - 52, top, 36, step), hint, d.dim, SMALL, false);
                hits.push((R::new(0, top, w, step), Hit::Key(key)));
            }
        } else {
            self.draw_list(s, d, step, &rows, visible, &mut hits);
        }
        s.fill(R::new(1, step - 1, w - 2, 1), &hex(d.shadow), 0);
        for (r, _) in &hits {
            s.cursor(*r, Cursor::Pointer);
        }
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        scene.interaction.hash(&mut hasher);
        for (r, hit) in &hits {
            (r.x, r.y, r.width, r.height, hit).hash(&mut hasher);
        }
        scene.interaction = hasher.finish();
        self.dropdown.bounds = Some(target);
        self.dropdown.hits = hits;
        let rect = Rect::new(0, 0, columns.min(w), screen_rows.min(h.div_ceil(step))).into();
        let mut p = Placement::new(rect, target);
        p.overlay = Some(vec![]);
        scene.placements.push(p);
        scene.components.push(Component::Menu { rect });
        scene.components.push(Component::Surface { rect, surface });
    }

    fn draw_form(&self, s: &mut Surface, d: Desk, step: u16, hits: &mut Vec<(R, Hit)>) {
        let (w, h) = (s.width, s.height);
        let (title, name, path, ok, key) = match &self.mode {
            Mode::Edit {
                input,
                path,
                rename,
                error,
            } => {
                let mut name = input.text().to_owned();
                name.insert(input.cursor(), '│');
                (
                    if *rename {
                        "Rename bookmark"
                    } else {
                        "New bookmark"
                    },
                    name,
                    error
                        .map(str::to_owned)
                        .unwrap_or_else(|| path.display().to_string()),
                    "Save",
                    KeyCode::Enter,
                )
            }
            Mode::ConfirmRemove { name, path } => (
                "Remove bookmark?",
                name.clone(),
                path.display().to_string(),
                "Remove",
                KeyCode::Char('y'),
            ),
            Mode::ConfirmUnmount { name, path, .. } => (
                "Unmount volume?",
                name.clone(),
                path.display().to_string(),
                "Unmount",
                KeyCode::Char('y'),
            ),
            Mode::ConfirmEmptyTrash { name, path } => (
                "Empty drive trash permanently?",
                name.clone(),
                path.display().to_string(),
                "Empty trash",
                KeyCode::Char('y'),
            ),
            _ => unreachable!(),
        };
        let ink = if key == KeyCode::Enter {
            d.title
        } else {
            d.folder
        };
        desk::label(s, R::new(14, 0, w - 28, step), title, ink, FONT, true);
        if key == KeyCode::Enter {
            s.fill(R::new(8, step + 3, w - 16, step - 5), &hex(d.field), 4);
        }
        desk::label(s, R::new(14, step, w - 28, step), name, d.ink, FONT, false);
        desk::label(
            s,
            R::new(14, step * 2, w - 28, step),
            elide_middle(&path, (w - 28) / 7),
            d.dim,
            SMALL,
            false,
        );
        s.fill(R::new(1, h - step, w - 2, 1), &hex(d.shadow), 0);
        for (left, label, code, color) in
            [(0, "Cancel", KeyCode::Esc, d.dim), (w / 2, ok, key, ink)]
        {
            let r = R::new(left, h - step, w / 2, step);
            desk::label_centered(s, r, label, color, FONT, true);
            hits.push((r, Hit::Key(code)));
        }
    }

    fn draw_list(
        &mut self,
        s: &mut Surface,
        d: Desk,
        step: u16,
        rows: &[Row],
        visible: usize,
        hits: &mut Vec<(R, Hit)>,
    ) {
        let (mut w, h) = (s.width, s.height);
        if w == 440 {
            w = 220;
            s.fill(R::new(w, 8, 1, h - 16), &hex(d.shadow), 0);
            let mut y = 0;
            for (title, tab) in [("Pinned", Tab::Bookmarks), ("Devices", Tab::Other)] {
                if y + step > h {
                    break;
                }
                desk::label(s, R::new(w + 14, y, 188, step), title, d.dim, 11, true);
                hits.push((R::new(w + 1, y, w - 2, step), Hit::Tab(tab)));
                y += step;
                let mut count = 0;
                for item in self
                    .items
                    .iter()
                    .filter(|i| {
                        if tab == Tab::Bookmarks {
                            i.group == PlaceGroup::Bookmarks
                        } else {
                            matches!(
                                i.group,
                                PlaceGroup::Devices | PlaceGroup::Volumes | PlaceGroup::Network
                            )
                        }
                    })
                    .take(4)
                {
                    if y + step > h {
                        break;
                    }
                    count += 1;
                    let mid = y + step / 2;
                    if tab == Tab::Bookmarks {
                        d.folder(s, w + 14, mid - 7);
                    } else {
                        s.fill(R::new(w + 14, mid - 5, 15, 10), &hex(d.dim), 2);
                        s.fill(R::new(w + 15, mid - 4, 13, 8), &hex(d.face), 1);
                        s.fill(R::new(w + 17, mid, 3, 2), &hex(d.title), 1);
                    }
                    let free = item.info.as_ref().and_then(|info| info.available);
                    let reserve = if free.is_some() { 76 } else { 0 };
                    desk::label(
                        s,
                        R::new(w + 38, y, w - 50 - reserve, step),
                        &item.name,
                        d.ink,
                        SMALL,
                        false,
                    );
                    if let Some(bytes) = free {
                        desk::label_right(
                            s,
                            R::new(2 * w - 88, y, 76, step),
                            crate::fold::format::size(bytes),
                            d.dim,
                            10,
                            false,
                        );
                    }
                    hits.push((
                        R::new(w + 1, y, w - 2, step),
                        Hit::Quick(item.group, item.path.clone()),
                    ));
                    y += step;
                }
                if count == 0 && y + step <= h {
                    desk::label(
                        s,
                        R::new(w + 14, y, w - 24, step),
                        if tab == Tab::Bookmarks {
                            "No bookmarks yet"
                        } else {
                            "No devices"
                        },
                        d.dim,
                        11,
                        false,
                    );
                    y += step;
                }
            }
        }
        self.keep_selected_visible(rows, visible);
        let selected = self.filtered_items().get(self.selected).copied();
        let mut search = self.search.text().to_owned();
        if !search.is_empty() {
            search.insert(self.search.cursor(), '│');
        }
        let query = search.as_str();
        let count = self.items.iter().filter(|i| Tab::of(i) == Tab::Usb).count();
        for (i, tab) in Tab::ALL.into_iter().enumerate() {
            let label = match tab {
                Tab::Folders if w < 230 => "Local".to_owned(),
                Tab::Folders => "Folders".to_owned(),
                Tab::Usb if w >= 300 => format!("USB  {count}"),
                Tab::Usb => "USB".into(),
                Tab::Bookmarks if w < 230 => "Saved".into(),
                Tab::Bookmarks => "Bookmarks".into(),
                Tab::Other => "Other".into(),
            };
            let left = w * [0, 25, 45, 78][i] / 100;
            let right = w * [25, 45, 78, 100][i] / 100;
            let r = R::new(left, 0, right - left, step);
            let active = self.dropdown.tab == Some(tab);
            desk::label_centered(
                s,
                r,
                label,
                if active { d.title } else { d.dim },
                if w < 230 { 10 } else { SMALL },
                active,
            );
            if active {
                s.fill(
                    R::new(left + 6, step - 3, right - left - 12, 2),
                    &hex(d.title),
                    1,
                );
            }
            hits.push((r, Hit::Tab(tab)));
        }
        s.fill(R::new(1, 2 * step - 1, w - 2, 1), &hex(d.shadow), 0);
        s.fill(R::new(7, step + 4, w - 86, step - 8), &hex(d.field), 4);
        let cy = step + step / 2;
        s.fill(R::new(15, cy - 6, 10, 10), &hex(d.dim), 5);
        s.fill(R::new(16, cy - 5, 8, 8), &hex(d.field), 4);
        for j in 0..4 {
            s.fill(R::new(23 + j, cy + 2 + j, 2, 2), &hex(d.dim), 1);
        }
        desk::label(
            s,
            R::new(38, step, w - 112, step),
            if query.is_empty() {
                "Find a place"
            } else {
                query
            },
            if query.is_empty() { d.dim } else { d.ink },
            FONT,
            false,
        );
        desk::label_right(
            s,
            R::new(w - 76, step, 62, step),
            if self.loading {
                "Scanning…"
            } else {
                "Refresh"
            },
            d.title,
            SMALL,
            false,
        );
        hits.push((R::new(w - 78, step, 78, step), Hit::Key(KeyCode::F(5))));
        if rows.is_empty() {
            desk::label(
                s,
                R::new(16, 2 * step, w - 32, step),
                match self.dropdown.tab {
                    _ if !query.is_empty() => "No matching places",
                    _ if self.loading => "Scanning…",
                    Some(Tab::Usb) => "No USB drives mounted",
                    Some(Tab::Bookmarks) => "No bookmarks yet",
                    _ => "No other locations",
                },
                d.dim,
                FONT,
                false,
            );
        }
        for (n, row) in rows.iter().skip(self.scroll).take(visible).enumerate() {
            let top = (n as u16 + 2) * step;
            match *row {
                Row::Heading(group) => {
                    desk::label(
                        s,
                        R::new(16, top, w - 32, step),
                        group.title(),
                        d.dim,
                        11,
                        true,
                    );
                }
                Row::Item(i) => {
                    let item = &self.items[i];
                    let active = selected == Some(i);
                    let face = if active {
                        d.face.mix(d.title, 0.13)
                    } else {
                        d.face
                    };
                    if active {
                        s.fill(R::new(5, top + 1, w - 10, step - 2), &hex(face), 4);
                        s.fill(R::new(5, top + 6, 3, step - 12), &hex(d.title), 1);
                    }
                    let mid = top + step / 2;
                    if matches!(item.group, PlaceGroup::Bookmarks | PlaceGroup::Standard) {
                        d.folder(s, 15, mid - 7);
                    } else {
                        let color = if item.group == PlaceGroup::Network {
                            d.dim
                        } else {
                            d.title
                        };
                        s.fill(R::new(16, mid - 5, 15, 11), &hex(color), 2);
                        s.fill(R::new(17, mid - 4, 13, 9), &hex(face), 1);
                        s.fill(R::new(19, mid + 1, 3, 2), &hex(color), 1);
                    }
                    let detail = if self.unmounting.as_ref() == Some(&item.path) {
                        format!("{} Unmounting", self.spinner)
                    } else {
                        item.info
                            .as_ref()
                            .and_then(|i| i.available)
                            .map(|n| format!("{} free", crate::fold::format::size(n)))
                            .unwrap_or_default()
                    };
                    let reserve = if detail.is_empty() || w < 270 { 0 } else { 106 };
                    desk::label(
                        s,
                        R::new(40, top, w - 84 - reserve, step),
                        &item.name,
                        if active { d.title } else { d.ink },
                        FONT,
                        active,
                    );
                    desk::label_right(
                        s,
                        R::new(w - 44 - reserve, top, reserve, step),
                        detail,
                        d.dim,
                        SMALL,
                        false,
                    );
                    for j in 0..3 {
                        s.fill(R::new(w - 29 + j * 5, mid - 1, 3, 3), &hex(d.dim), 1);
                    }
                    hits.push((
                        R::new(0, top, w - 40, step),
                        Hit::Item {
                            group: item.group,
                            path: item.path.clone(),
                            more: false,
                        },
                    ));
                    hits.push((
                        R::new(w - 40, top, 40, step),
                        Hit::Item {
                            group: item.group,
                            path: item.path.clone(),
                            more: true,
                        },
                    ));
                }
            }
        }
        let foot = h - 2 * step;
        if rows.len() > visible {
            let travel = usize::from(foot - 2 * step);
            let thumb = (travel * visible / rows.len()).max(8);
            let offset = (travel - thumb) * self.scroll / (rows.len() - visible);
            s.fill(
                R::new(w - 5, 2 * step + offset as u16, 3, thumb as u16),
                &hex(d.shadow.mix(d.dim, 0.4)),
                1,
            );
        }
        let path = self
            .selected_item()
            .map(|i| i.path.to_string_lossy().into_owned())
            .unwrap_or_default();
        let note = self.notice.as_ref().or(self.error.as_ref());
        desk::label(
            s,
            R::new(15, foot, w - 30, step),
            elide_middle(note.unwrap_or(&path), (w - 30) / 7),
            if note.is_some() { d.folder } else { d.dim },
            SMALL,
            false,
        );
        s.fill(R::new(1, h - step, w - 2, 1), &hex(d.shadow), 0);
        desk::label(
            s,
            R::new(15, h - step, w - 30, step),
            "+   Bookmark current folder",
            d.title,
            FONT,
            false,
        );
        hits.push((R::new(0, h - step, w, step), Hit::Bookmark));
    }
}
