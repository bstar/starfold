use super::*;
use panels::stack::{Kind, Mark};

/// Partition the same logical page used by Vim motion, scroll and drag.
pub(super) fn draw(
    app: &App,
    pane: usize,
    c: &mut Canvas<'_>,
    d: &Desk,
    view: &panels::stack::View<'_>,
    list: Rect,
    stop: u16,
    tiles: &mut Vec<(Rect, u16)>,
) {
    let g = app.graphical.as_ref().unwrap();
    let rows = if app.commander {
        &app.panes[pane].rows
    } else {
        &app.view.rows
    };
    let cols = (stop / 138).clamp(1, 12).min(list.height);
    let lines = list.height.div_ceil(cols);
    let width = (list.width.saturating_sub(3)).max(cols);
    for n in 0..lines * cols {
        let (column, line) = (n % cols, n / cols);
        let y = list.y + line * list.height / lines;
        let bottom = list.y + (line + 1) * list.height / lines;
        let x = list.x + column * width / cols;
        let end = list.x + (column + 1) * width / cols;
        let cells = Rect::new(x, y, end - x, bottom - y);
        let r = c.pixels(cells);
        let index = view.scroll + usize::from(n);
        let hit = if n < list.height {
            list.y + n
        } else {
            list.bottom()
        };
        tiles.push((cells, hit));
        if n >= list.height || r.width < 30 || r.height < 16 {
            continue;
        }
        let Some(row) = view.rows.get(index) else {
            continue;
        };
        let current = index == view.cursor;
        let marked = row.mark == Mark::Marked;
        let face = R::new(r.x + 3, r.y + 2, r.width - 6, r.height - 4);
        let selected = marked || (current && view.focused);
        let ink = if selected { d.select_ink } else { d.ink };
        let fill = if selected {
            d.select
        } else {
            d.list.mix(d.face, 0.5)
        };
        c.surface.fill(face, &rack::hex(fill), 3);
        if current || marked {
            c.surface.nodes.push(Primitive::Border {
                rect: face,
                color: rack::hex(if selected { desk::graphite(0x798692) } else { d.shadow }),
                radius: 3,
            });
        }
        let caption = face.height.min(21);
        let art_h = face.height.saturating_sub(caption + 6);
        if art_h >= 14 {
            let art_w = (face.width - 10).min((u32::from(art_h) * 12 / 7) as u16);
            let height = (art_w * 7 / 12).max(1);
            let art = R::new(
                face.x + (face.width - art_w) / 2,
                face.y + 3 + (art_h - height) / 2,
                art_w,
                height,
            );
            let photo = g.skin_mode
                && n < 48
                && matches!(row.kind, Kind::File | Kind::Hidden)
                && matches!(
                    row.ext.to_ascii_lowercase().as_str(),
                    "jpg" | "jpeg" | "png" | "webp"
                )
                && rows.path(index).is_some_and(|path| {
                    g.gallery
                        .borrow_mut()
                        .get_or_insert_with(Default::default)
                        .paint(&mut c.surface, art, (rows.listing_revision, index), path)
                });
            if !photo {
                let x = face.x + (face.width - 16) / 2;
                let y = face.y + 3 + (art_h - 14) / 2;
                if row.kind == Kind::Dir {
                    d.folder(&mut c.surface, x, y);
                } else {
                    d.file_icon(&mut c.surface, x, y, &row.name);
                }
            }
        }
        if marked && face.width >= 18 && face.height >= 18 {
            let badge = R::new(face.x + face.width - 17, face.y + 4, 13, 13);
            c.surface.fill(badge, &rack::hex(desk::graphite(0xe0e5e9)), 2);
            for (dx, dy) in [(2,6),(3,7),(4,8),(5,7),(6,6),(7,5),(8,4),(9,3)] {
                c.surface.fill(R::new(badge.x + dx, badge.y + dy, 2, 2), &rack::hex(d.list), 0);
            }
        }
        desk::label_centered(
            &mut c.surface,
            R::new(
                face.x + 4,
                face.y + face.height - caption,
                face.width - 8,
                caption,
            ),
            row.name.trim_end_matches('/'),
            ink,
            11,
            false,
        );
    }
}
