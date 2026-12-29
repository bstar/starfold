//! Integer artwork shared by rows, tiles, preview headers and the chooser.
//! Scaling the same strokes keeps grid icons sharp without loading images.
use super::*;
use crate::fold::file_type::{classify, FileType};

pub const WIDTH: u16 = 16;
pub const HEIGHT: u16 = 14;

impl Desk {
    pub fn file_icon(&self, s: &mut Surface, x: u16, y: u16, name: &str) -> Rgb {
        self.entry_icon(s, R::new(x, y, WIDTH, HEIGHT), Some(name))
    }

    /// A directory has no filename classification. Center whole pixels inside
    /// the supplied area, including when a tile shrinks to a single row.
    pub fn entry_icon(&self, s: &mut Surface, area: R, name: Option<&str>) -> Rgb {
        use FileType::*;
        let scale = (area.width / WIDTH).min(area.height / HEIGHT).min(3);
        if scale == 0
            || area.width > s.width
            || area.x > s.width - area.width
            || area.height > s.height
            || area.y > s.height - area.height
        {
            return self.dim;
        }
        let x = area.x + (area.width - WIDTH * scale) / 2;
        let y = area.y + (area.height - HEIGHT * scale) / 2;
        let kind = name.map(|n| classify(std::path::Path::new(n), &[]));
        let ink = match kind {
            None => self.folder,
            Some(Video) => graphite(0xb6b6cc),
            Some(Image) => graphite(0xa6c0bb),
            Some(Audio) => graphite(0xb0bdcf),
            Some(Pdf | Comic) => graphite(0xd0aba1),
            Some(Archive) => graphite(0xc9bb94),
            Some(Code) => graphite(0x9fbdd0),
            _ => self.dim,
        };
        let color = hex(ink);
        let mut stroke = |dx: u16, dy: u16, w: u16, h: u16| {
            s.fill(
                R::new(x + dx * scale, y + dy * scale, w * scale, h * scale),
                &color,
                0,
            );
        };
        match kind {
            None => {
                stroke(1, 1, 6, 1);
                stroke(0, 2, 1, 10);
                stroke(7, 2, 1, 1);
                stroke(8, 3, 7, 1);
                stroke(15, 4, 1, 8);
                stroke(1, 5, 14, 1);
                stroke(1, 12, 14, 1);
            }
            Some(Audio) => {
                stroke(5, 2, 9, 2);
                stroke(5, 4, 1, 7);
                stroke(13, 4, 1, 6);
                stroke(2, 9, 4, 3);
                stroke(10, 8, 4, 3);
            }
            Some(Code) => {
                for i in 0..4 {
                    for dx in [4 - i, 11 + i] {
                        stroke(dx, 3 + i, 1, 2);
                        stroke(dx, 9 - i, 1, 2);
                    }
                }
                for i in 0..4 {
                    stroke(9 - i, 1 + i * 3, 1, 3);
                }
            }
            Some(Font) => {
                stroke(2, 1, 12, 2);
                stroke(2, 3, 1, 2);
                stroke(13, 3, 1, 2);
                stroke(7, 3, 2, 9);
                stroke(5, 12, 6, 1);
            }
            Some(Archive) => {
                stroke(1, 1, 14, 1);
                stroke(1, 2, 1, 3);
                stroke(14, 2, 1, 3);
                stroke(2, 4, 12, 1);
                stroke(2, 5, 1, 8);
                stroke(13, 5, 1, 8);
                stroke(3, 12, 10, 1);
                stroke(6, 7, 4, 1);
            }
            Some(Image | Video) => {
                stroke(1, 1, 14, 1);
                stroke(0, 2, 1, 10);
                stroke(15, 2, 1, 10);
                stroke(1, 12, 14, 1);
                if kind == Some(Video) {
                    for i in 0..4 {
                        stroke(6 + i, 3 + i, 1, 8 - i * 2);
                    }
                } else {
                    stroke(3, 3, 2, 2);
                    for (dx, dy) in [10, 9, 8, 7, 8, 9, 8, 7, 6, 5, 6, 7, 8, 9]
                        .into_iter()
                        .enumerate()
                    {
                        stroke(dx as u16 + 1, dy, 1, 2);
                    }
                }
            }
            Some(Text | Binary | Comic | Pdf) => {
                stroke(2, 0, 8, 1);
                stroke(2, 1, 1, 13);
                stroke(3, 13, 11, 1);
                stroke(13, 4, 1, 9);
                stroke(9, 1, 1, 4);
                stroke(10, 4, 3, 1);
                for i in 0..3 {
                    stroke(10 + i, 1 + i, 1, 1);
                }
                match kind {
                    Some(Text) => {
                        stroke(5, 6, 6, 1);
                        stroke(5, 9, 4, 1);
                    }
                    Some(Pdf) => {
                        stroke(1, 7, 10, 3);
                    }
                    Some(Comic) => {
                        stroke(4, 6, 3, 5);
                        stroke(8, 6, 4, 2);
                        stroke(8, 9, 4, 2);
                    }
                    _ => {}
                }
            }
        }
        ink
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn entry_art_fits_at_each_scale() {
        let d = crate::ui::theme::tests_support::theme("playtronics")
            .rack
            .desk()
            .unwrap();
        for scale in 1..=3 {
            let area = R::new(0, 0, WIDTH * scale, HEIGHT * scale);
            for name in [
                None,
                Some("x.jpg"),
                Some("x.mkv"),
                Some("x.mp3"),
                Some("x.pdf"),
                Some("x.cbz"),
                Some("x.zip"),
                Some("x.txt"),
                Some("x.ttf"),
                Some("x.rs"),
                Some("x.bin"),
            ] {
                let mut surface = Surface::new(area.width, area.height, hex(d.list));
                d.entry_icon(&mut surface, area, name);
                assert!(!surface.nodes.is_empty());
                surface.validate().unwrap();
            }
        }
    }
}
