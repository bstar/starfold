//! Visible image tiles only. Decoding never runs in the drawing path.
use crate::fold::location::Location;
use crossbeam_channel::{bounded, Receiver, Sender};
use starcore::image::{imageops::FilterType, ImageReader, Limits};
use starcore::native_surface::{PixelRect as R, Primitive, Surface};
use std::{collections::HashMap, path::PathBuf};

type Key = (u64, usize);
type Asset = (String, String);
pub(super) struct Gallery {
    jobs: Sender<(Key, PathBuf)>,
    done: Receiver<(Key, Option<Asset>)>,
    cache: HashMap<Key, Option<Asset>>,
    pending: std::collections::HashSet<Key>,
    recent: std::collections::VecDeque<Key>,
}

fn decode(path: PathBuf) -> Option<Asset> {
    let Location::Filesystem(path) = Location::from_key(&path).ok()? else {
        return None;
    };
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > 24 * 1024 * 1024 {
        return None;
    }
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    let mut bytes = Vec::new();
    file.take(24 * 1024 * 1024).read_to_end(&mut bytes).ok()?;
    let mut reader = ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(96 << 20);
    reader.limits(limits);
    let image = reader.decode().ok()?;
    // Crop before resizing so even a one-pixel panorama stays bounded.
    let (w, h) = (image.width(), image.height());
    let cw = w.min(h * 12 / 7).max(1);
    let ch = h.min(w * 7 / 12).max(1);
    let image = image
        .crop_imm((w - cw) / 2, (h - ch) / 2, cw, ch)
        .resize_exact(144, 84, FilterType::Triangle);
    starcore::terminal_graphics::assets::encode_skin(&image.to_rgba8()).ok()
}

impl Default for Gallery {
    fn default() -> Self {
        let (jobs, input) = bounded(8);
        let (output, done) = bounded(8);
        std::thread::Builder::new()
            .name("starfold-tiles".into())
            .spawn(move || {
                while let Ok((key, path)) = input.recv() {
                    if output.send((key, decode(path))).is_err() {
                        break;
                    }
                }
            })
            .expect("thumbnail worker");
        Self {
            jobs,
            done,
            cache: Default::default(),
            pending: Default::default(),
            recent: Default::default(),
        }
    }
}

impl Gallery {
    pub(super) fn poll(&mut self) -> bool {
        let mut changed = false;
        for (key, asset) in self.done.try_iter() {
            changed = true;
            self.pending.remove(&key);
            if self.recent.len() >= 192 {
                self.cache.remove(&self.recent.pop_front().unwrap());
            }
            self.recent.push_back(key);
            self.cache.insert(key, asset);
        }
        changed
    }

    pub(super) fn paint(
        &mut self,
        s: &mut Surface,
        rect: R,
        key: Key,
        path: &std::path::Path,
    ) -> bool {
        if let Some(result) = self.cache.get(&key) {
            if let Some((asset, png)) = result {
                s.assets.insert(asset.clone(), Some(png.clone()));
                s.nodes.push(Primitive::Sprite {
                    rect,
                    asset: asset.clone(),
                    source: R::new(0, 0, 144, 84),
                    insets: Some([0; 4]),
                    tint: None,
                });
                return true;
            }
        } else if !self.pending.contains(&key) && self.jobs.try_send((key, path.to_owned())).is_ok()
        {
            self.pending.insert(key);
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tiles_are_bounded_and_never_follow_symlinks() {
        let fixture = crate::fold::testing::Fixture::tree();
        let path = fixture.path("panorama.png");
        starcore::image::RgbaImage::new(8192, 1)
            .save(&path)
            .unwrap();
        let (_, data) = decode(path.clone()).unwrap();
        assert!(data.len() < 80000);
        let link = fixture.path("link.png");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(decode(link).is_none());
    }
    proptest::proptest! {
        #[test]
        fn arbitrary_thumbnail_bytes_are_fallible(bytes in proptest::collection::vec(proptest::num::u8::ANY,0..512)) {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("photo.jpg");
            std::fs::write(&path,bytes).unwrap();
            if let Some((_,data)) = decode(path) {
                proptest::prop_assert!(data.len() < 80000);
            }
        }
    }
}
