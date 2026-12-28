//! Scene rendering, texture updates and surface resizing share the UI thread.
use anyhow::{Context, Result};
use eframe::{egui, egui_wgpu::RenderState, wgpu};
use starcore::terminal_graphics::{
    renderer::{Backend, SceneRenderer, TextureRenderer},
    Scene,
};

#[derive(Clone)]
pub enum FrameImage {
    Texture(wgpu::Texture),
    Pixels(egui::ColorImage),
}

pub struct Painter {
    gpu: Option<TextureRenderer>,
    cpu: Option<SceneRenderer>,
}

impl Painter {
    pub fn new(state: &RenderState) -> Self {
        let info = state.adapter.get_info();
        let enabled = info.device_type != wgpu::DeviceType::Cpu
            && matches!(
                info.backend,
                wgpu::Backend::Vulkan | wgpu::Backend::Metal | wgpu::Backend::Dx12
            )
            && std::env::var("STAR_GRAPHICS_RENDERER").as_deref() != Ok("cpu");
        let gpu = if enabled {
            TextureRenderer::new(state.device.clone(), state.queue.clone())
                .map_err(|e| eprintln!("STAR/FOLD falling back to CPU scene rendering: {e:#}"))
                .ok()
        } else {
            None
        };
        Self { gpu, cpu: None }
    }

    pub fn draw(&mut self, scene: &Scene) -> Result<FrameImage> {
        scene.viewport.validate()?;
        if let Some(gpu) = &mut self.gpu {
            match gpu.render(scene) {
                Ok(texture) => return Ok(FrameImage::Texture(texture)),
                Err(error) => {
                    eprintln!("STAR/FOLD switching to CPU scene rendering: {error:#}");
                    self.gpu = None;
                }
            }
        }
        let cpu = match &mut self.cpu {
            Some(cpu) => cpu,
            None => self.cpu.insert(SceneRenderer::new(Backend::Cpu)?),
        };
        let pixels = cpu.render(scene).context("Rasterize native scene")?;
        let size = [pixels.width() as usize, pixels.height() as usize];
        Ok(FrameImage::Pixels(
            egui::ColorImage::from_rgba_unmultiplied(size, pixels.as_raw()),
        ))
    }
}

pub struct Display {
    state: RenderState,
    native: Option<egui::TextureId>,
    uploaded: Option<egui::TextureHandle>,
}

impl Display {
    pub fn new(state: RenderState) -> Self {
        Self {
            state,
            native: None,
            uploaded: None,
        }
    }
    pub fn id(&self) -> Option<egui::TextureId> {
        self.native
            .or_else(|| self.uploaded.as_ref().map(|h| h.id()))
    }
    pub fn clear(&mut self) {
        if let Some(id) = self.native.take() {
            self.state.renderer.write().free_texture(&id);
        }
        self.uploaded = None;
    }
    pub fn update(&mut self, ctx: &egui::Context, image: FrameImage) {
        match image {
            FrameImage::Texture(texture) => {
                self.uploaded = None;
                let view = texture.create_view(&Default::default());
                let device = &self.state.device;
                let mut registry = self.state.renderer.write();
                let filter = wgpu::FilterMode::Linear;
                match self.native {
                    Some(id) => {
                        registry.update_egui_texture_from_wgpu_texture(device, &view, filter, id)
                    }
                    None => {
                        self.native = Some(registry.register_native_texture(device, &view, filter))
                    }
                }
            }
            FrameImage::Pixels(image) => {
                if self.native.is_some() {
                    self.clear();
                }
                let filter = egui::TextureOptions::LINEAR;
                match &mut self.uploaded {
                    Some(texture) => texture.set(image, filter),
                    None => self.uploaded = Some(ctx.load_texture("starfold-scene", image, filter)),
                }
            }
        }
    }
    pub fn status(&self) -> &'static str {
        if self.native.is_some() {
            "GPU scene"
        } else {
            "CPU scene"
        }
    }
}

impl Drop for Display {
    fn drop(&mut self) {
        self.clear();
    }
}
