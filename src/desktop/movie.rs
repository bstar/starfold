use super::*;
use std::sync::Arc;

pub type Decoded = (String, Arc<starcore::image::RgbaImage>);
use starcore::native_surface::PixelRect;

pub struct Layer {
    id: String,
    bounds: PixelRect,
    zoom: u16,
    overlays: Vec<PixelRect>,
}

fn overlays(scene: &Scene) -> Vec<PixelRect> {
    if scene.placements.is_empty() {
        // Fullscreen controls use viewport coordinates directly.
        return scene
            .components
            .iter()
            .filter_map(|c| match c {
                Component::Surface { rect, .. } => bounds(scene, *rect),
                _ => None,
            })
            .collect();
    }
    scene
        .placements
        .iter()
        .filter(|p| p.overlay.is_some())
        .map(|p| p.target)
        .collect()
}

pub fn layer(scene: &Scene) -> Option<Layer> {
    scene.components.iter().find_map(|c| match c {
        Component::Image { id, rect, zoom, .. } if id.starts_with("video-") => Some(Layer {
            id: id.clone(),
            bounds: bounds(scene, *rect)?,
            zoom: *zoom,
            overlays: overlays(scene),
        }),
        _ => None,
    })
}

use eframe::{egui_wgpu::RenderState, wgpu};

pub struct Movie {
    pub layer: Option<Layer>,
    texture: Option<(String, wgpu::Texture)>,
    display: presentation::Display,
    state: RenderState,
}
impl Movie {
    pub fn new(state: RenderState) -> Self {
        Self {
            layer: None,
            texture: None,
            display: presentation::Display::new(state.clone()),
            state,
        }
    }

    pub fn paint(
        &mut self,
        painter: &egui::Painter,
        area: Rect,
        v: Viewport,
        decoded: Option<Decoded>,
        chrome: egui::TextureId,
    ) {
        let Some(Layer {
            id,
            bounds: r,
            zoom,
            overlays,
        }) = &self.layer
        else {
            self.texture = None;
            self.display.clear();
            return;
        };
        if let Some((key, pixels)) = decoded.filter(|(key, _)| key == id) {
            // The decoder already supplies opaque RGBA. Upload it directly so a
            // 4K frame need not pass through an extra 32 MiB ColorImage.
            let size = wgpu::Extent3d {
                width: pixels.width(),
                height: pixels.height(),
                depth_or_array_layers: 1,
            };
            if self.texture.as_ref().is_none_or(|(_, t)| t.size() != size) {
                let texture = self.state.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("STAR/FOLD movie"),
                    size,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                });
                self.display.update(
                    painter.ctx(),
                    presentation::FrameImage::Texture(texture.clone()),
                );
                self.texture = Some((key.clone(), texture));
            }
            let (name, texture) = self.texture.as_mut().unwrap();
            *name = key;
            self.state.queue.write_texture(
                texture.as_image_copy(),
                pixels.as_raw(),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(size.width * 4),
                    rows_per_image: None,
                },
                size,
            );
        }
        let Some((key, texture)) = &self.texture else {
            return;
        };
        if key != id {
            return;
        }
        let pitch = area.size() / Vec2::new(v.width.max(1) as f32, v.height.max(1) as f32);
        let bounds = Rect::from_min_size(
            area.min + pitch * Vec2::new(r.x as f32, r.y as f32),
            pitch * Vec2::new(r.width as f32, r.height as f32),
        );
        let size = Vec2::new(texture.width() as f32, texture.height() as f32);
        let scale =
            (bounds.width() / size.x).min(bounds.height() / size.y) * f32::from(*zoom) / 100.;
        painter
            .with_clip_rect(bounds.intersect(area).intersect(painter.clip_rect()))
            .image(
                self.display.id().unwrap(),
                Rect::from_center_size(bounds.center(), size * scale),
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1., 1.)),
                egui::Color32::WHITE,
            );

        // Restore the already rendered controls above each decoded frame.
        // Only the clip changes, so both textures keep their original UVs.
        for overlay in overlays {
            let clip = Rect::from_min_size(
                area.min + pitch * Vec2::new(overlay.x as f32, overlay.y as f32),
                pitch * Vec2::new(overlay.width as f32, overlay.height as f32),
            )
            .intersect(bounds)
            .intersect(painter.clip_rect())
            .intersect(area);
            if clip.is_positive() {
                painter.with_clip_rect(clip).image(
                    chrome,
                    area,
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1., 1.)),
                    egui::Color32::WHITE,
                );
            }
        }
    }
}

fn bounds(scene: &Scene, row: starcore::terminal_graphics::protocol::Rect) -> Option<PixelRect> {
    let v = scene.viewport;
    let right = row.x.checked_add(row.width)?;
    let bottom = row.y.checked_add(row.height)?;
    if row.width == 0 || row.height == 0 || right > v.columns || bottom > v.rows {
        return None;
    }
    let (x1, x2, y1, y2) = if scene.placements.is_empty() {
        let x = |col| (u32::from(col) * v.width).div_ceil(u32::from(v.columns)) as u16;
        let y = |line| (u32::from(line) * v.height).div_ceil(u32::from(v.rows)) as u16;
        (x(row.x), x(right), y(row.y), y(bottom))
    } else {
        let p = scene.placements.iter().rev().find(|p| {
            p.source.contains(row.x, row.y) && p.source.contains(right - 1, bottom - 1)
        })?;
        let x = |col| {
            p.target.x
                + (u32::from(col - p.source.x) * u32::from(p.target.width))
                    .div_ceil(u32::from(p.source.width)) as u16
        };
        let y = |line| p.target.y + p.row_edge(line - p.source.y).ceil() as u16;
        (x(row.x), x(right), y(row.y), y(bottom))
    };
    Some(PixelRect::new(
        x1,
        y1,
        x2.checked_sub(x1)?,
        y2.checked_sub(y1)?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use starcore::terminal_graphics::{placement::Placement, protocol::Rect};

    #[test]
    fn movie_keeps_its_bounds_when_the_transport_appears() {
        let mut scene: Scene = serde_json::from_value(serde_json::json!({
            "revision":1, "viewport":{"columns":40,"rows":20,"width":400,"height":400,"generation":1},
            "foreground":"#eeeeee", "background":"#111111", "spans":[], "components":[]
        })).unwrap();
        let rect = Rect {
            x: 0,
            y: 0,
            width: 40,
            height: 20,
        };
        scene.components.push(Component::Image {
            rect,
            id: "video-1".into(),
            png: None,
            zoom: 125,
            scale: Default::default(),
        });
        scene
            .placements
            .push(Placement::new(rect, PixelRect::new(0, 0, 400, 400)));
        let hidden = layer(&scene).unwrap();
        assert!(hidden.overlays.is_empty());
        let target = PixelRect::new(0, 320, 400, 80);
        let mut strip = Placement::new(
            Rect {
                y: 16,
                height: 4,
                ..rect
            },
            target,
        );
        strip.overlay = Some(vec![]);
        scene.placements.push(strip);
        let shown = layer(&scene).unwrap();
        assert_eq!(shown.bounds, hidden.bounds);
        assert_eq!(shown.zoom, hidden.zoom);
        assert_eq!(shown.overlays, vec![target]);
    }
}
