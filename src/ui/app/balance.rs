//! Balance shares a command row across the panes. Its actions always use
//! the active selection, even when the pointer is over the other pane.
use super::*;

// One gutter for Places, the parent folder and the file list, independent
// of the frontend’s logical column width.
pub(super) const ICON_X: u16 = 16;
pub(super) const LABEL_X: u16 = ICON_X + 24;

impl App {
    pub(super) fn balance_toolbar(&self, c: &mut Canvas<'_>, d: &Desk, menu: u16, pane: usize) {
        let (mut x, end) = c.sides();
        if menu < 26 {
            return;
        }
        let h = (menu - 12).min(26);
        let y = (menu - h) / 2;
        c.surface.fill(
            R::new(0, menu - 1, c.surface.width, 1),
            &rack::hex(d.shadow),
            0,
        );
        let compact = self.layout.last.as_ref().is_some_and(|r| r.compact_pane.is_some());
        let last = !self.commander || pane == 1 || compact;
        if compact {
            for (i, label) in ["L", "R"].into_iter().enumerate() {
                let face = R::new(x, y, 36, h);
                c.push_button(d, face, label, RackHit::FocusTrack(i), i == pane, (c.rect.y, 2));
                x += 40;
            }
        }
        if pane == 0 && !compact {
            let end = if self.commander { end.min(c.surface.width.saturating_sub(26)) } else { end };
            let actions = if self.commander {
                [
                    ("Copy", RackHit::Transfer(OpKind::Copy)),
                    ("Move", RackHit::Transfer(OpKind::Move)),
                ]
            } else {
                [
                    ("Copy", RackHit::Action(Action::Yank)),
                    ("Paste", RackHit::Action(Action::Paste)),
                ]
            };
            for (label, hit) in [("Places", RackHit::Action(Action::Places))]
                .into_iter()
                .chain(actions)
            {
                let w = desk::width(label, FONT, false) + if label == "Places" { 60 } else { 42 };
                if x + w + if last { 182 } else { 0 } > end {
                    break;
                }
                let face = R::new(x, y, w, h);
                let open = label == "Places" && self.places.is_some();
                let color = if open {
                    d.title
                } else {
                    d.ink
                };
                let top = y + (h - 14) / 2;
                if label == "Places" {
                    // STAR/WM's FOLD mark, drawn as five small native rectangles.
                    let ink = rack::hex(d.title);
                    for (dx, dy, w, height) in [
                        (0, 0, 6, 2), (0, 2, 16, 2), (0, 6, 2, 6),
                        (14, 6, 2, 6), (0, 12, 16, 2),
                    ] {
                        c.surface.fill(R::new(ICON_X + dx, top + dy, w, height), &ink, 0);
                    }
                    let a = x + w - 19;
                    for i in 0..4 {
                        for dx in [i, 6 - i] {
                            c.surface.fill(
                                R::new(a + dx, top + if open { 9 - i } else { 6 + i }, 1, 1),
                                &rack::hex(if open { d.title } else { d.dim }),
                                0,
                            );
                        }
                    }
                    c.surface
                        .fill(R::new(x + w - 1, y + 3, 1, h - 6), &rack::hex(d.shadow), 0);
                } else if label == "Copy" {
                    for offset in [0, 4] {
                        c.surface.fill(
                            R::new(x + 5 + offset, top + offset, 9, 10),
                            &rack::hex(color),
                            2,
                        );
                        c.surface.fill(
                            R::new(x + 6 + offset, top + offset + 1, 7, 8),
                            &rack::hex(d.face),
                            1,
                        );
                    }
                } else {
                    desk::label_centered(
                        &mut c.surface,
                        R::new(x, y, 24, h),
                        "→",
                        color,
                        FONT,
                        true,
                    );
                }
                let label_x = if label == "Places" { LABEL_X } else { x + 28 };
                desk::label(
                    &mut c.surface,
                    R::new(label_x, y, (x + w).saturating_sub(label_x), h),
                    label,
                    color,
                    SMALL,
                    false,
                );
                c.hits.push((c.cells(face, c.rect.y, 2), hit));
                x += w + 8;
            }
        }
        // These commands belong to the active pane, including when the
        // toolbar itself is drawn across both halves of a split window.
        if pane == 0 && !compact {
            let reserve = if last { 320 } else { 32 };
            for (label, action, pressed) in [
                ("New folder", Action::NewFolder, false),
                ("Preview", Action::TogglePreview, self.layout.preview_open),
            ] {
                let w = desk::width(label, FONT, false) + 26;
                if x + w + reserve > end {
                    break;
                }
                c.push_button(d, R::new(x, y, w, h), label, RackHit::Action(action),
                    pressed, (c.rect.y, 2));
                x += w + 8;
            }
        }
        if !last {
            return;
        }

        if self.commander {
            x = x.max(26);
        }
        let space = end.saturating_sub(x);
        let switch =
            desk::width("Single", FONT, false) + desk::width("Commander", FONT, false) + 100;
        let switch = if space >= switch + 115 { switch } else { 72 };
        let limit = end.saturating_sub(switch + 10);
        let window = c
            .surface
            .width
            .saturating_mul(if self.commander { 2 } else { 1 });
        let field_w = limit
            .saturating_sub(x)
            .min(((u32::from(window) * 17 / 100) as u16).clamp(155, 320));
        if field_w >= 90 {
            x = limit - field_w;
            let r = R::new(x, y, field_w, h);
            let active = self.filter.is_some();
            c.surface
                .fill(r, &rack::hex(if active { d.title } else { d.shadow }), 6);
            c.surface.fill(
                R::new(x + 1, y + 1, field_w - 2, h - 2),
                &rack::hex(d.field),
                5,
            );
            let top = y + (h - 12) / 2;
            c.surface
                .fill(R::new(x + 10, top, 10, 10), &rack::hex(d.dim), 5);
            c.surface
                .fill(R::new(x + 11, top + 1, 8, 8), &rack::hex(d.field), 4);
            for i in 0..4 {
                c.surface
                    .fill(R::new(x + 18 + i, top + 8 + i, 2, 2), &rack::hex(d.dim), 1);
            }
            let blank = self.filter.is_none() && self.view.filter.is_empty();
            let room = field_w - 57;
            // Keep the caret in view when editing in the middle of a long
            // Unicode query. CORE clips the suffix at the field boundary.
            let text = if let Some(input) = &self.filter {
                let (before, after) = input.text().split_at(input.cursor());
                let mut start = before.len();
                for (index, _) in before.char_indices().rev() {
                    if desk::width(&before[index..], FONT, false) + 8 > room {
                        break;
                    }
                    start = index;
                }
                format!("{}|{after}", &before[start..])
            } else if blank {
                "Filter files".into()
            } else {
                self.view.filter.clone()
            };
            desk::label(
                &mut c.surface,
                R::new(x + 30, y, room, h),
                text,
                if blank { d.dim } else { d.ink },
                FONT,
                false,
            );
            desk::label_centered(
                &mut c.surface,
                R::new(x + field_w - 24, y, 20, h),
                "/",
                d.dim,
                SMALL,
                false,
            );
            c.hits
                .push((c.cells(r, c.rect.y, 2), RackHit::Action(Action::Filter)));
            x += field_w;
        }
        let cue = self.graphical.as_ref().and_then(|g| g.mode_start);
        view_switch(c, d, menu, self.commander, x, end, cue);
    }
}

pub(super) fn summary(c: &mut Canvas<'_>, d: &Desk, view: &panels::stack::View<'_>, list: Rect) {
    let (y, h) = c.band(list.bottom());
    if h < 12 || y + h > c.surface.height {
        return;
    }
    let (left, right) = c.sides();
    let marked = view.rows.marked;
    let text = if marked > 0 {
        format!("{marked} marked")
    } else if !view.focused {
        "No selection".into()
    } else if let Some(row) = view.rows.get(view.cursor) {
        if row.size.trim().is_empty() {
            "1 selected".into()
        } else {
            format!("1 selected   ·   {}", row.size)
        }
    } else {
        "0 selected".into()
    };
    c.surface
        .fill(R::new(left, y, right - left, 1), &rack::hex(d.shadow), 0);
    let mut end = right - PAD;
    if let Some((total, free)) = view
        .space
        .filter(|(total, _)| *total > 0 && right - left > 320)
    {
        let free_label = format!("{} free", crate::fold::format::size(free));
        let w = desk::width(&free_label, SMALL, false) + 6;
        desk::label_right(
            &mut c.surface,
            R::new(end - w, y, w, h),
            free_label,
            d.dim,
            SMALL,
            false,
        );
        end -= w + 84;
        let used = (u128::from(total.saturating_sub(free)) * 72 / u128::from(total)) as u16;
        c.surface
            .fill(R::new(end, y + h / 2 - 2, 72, 4), &rack::hex(d.shadow), 2);
        if used > 0 {
            c.surface
                .fill(R::new(end, y + h / 2 - 2, used, 4), &rack::hex(d.mint()), 2);
        }
    }
    desk::label(
        &mut c.surface,
        R::new(left + PAD, y, end.saturating_sub(left + PAD), h),
        text,
        d.dim,
        SMALL,
        false,
    );
}
