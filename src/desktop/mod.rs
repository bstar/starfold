//! Local desktop frontend. A single controller and renderer share this process.
//! STAR/PORT attaches separately to the graphical server for remote sessions.
mod events;
mod movie;
mod presentation;

use crate::ui::app::App;
use anyhow::{Context, Result};
use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2, Rect, Vec2};
use events::{button_index, key_code, modifier_bits, pointer};
use starcore::crossterm::event::KeyModifiers;
use starcore::terminal_graphics::{
    capabilities::{Capabilities, ImageTransport, PixelGeometry, PointerPrecision},
    media::Frontend,
    protocol::{ClientMessage, Component, Input, Scene, ServerMessage, Viewport},
    session::Controller,
};
use std::time::{Duration, Instant};

pub fn run(mut app: App, play: Option<String>) -> Result<()> {
    app.attached();
    app.capabilities(capabilities());
    if let Some(path) = play {
        app.input(Input::Play { path });
    }
    let picker = crate::picker_output().is_some();
    let options = eframe::NativeOptions {
        // egui otherwise consumes Ctrl+V even for a file-only MIME offer.
        clipboard_shortcuts: false,
        viewport: egui::ViewportBuilder::default()
            .with_app_id("starfold")
            .with_inner_size(if picker { [850., 560.] } else { [1200., 800.] })
            .with_min_inner_size(if picker { [420., 280.] } else { [600., 420.] }),
        ..Default::default()
    };
    eframe::run_native(
        "STAR/FOLD",
        options,
        Box::new(move |cc| {
            let state = cc
                .wgpu_render_state
                .as_ref()
                .context("Missing native graphics device")?;
            let (tx, rx) = crossbeam_channel::bounded(256);
            Ok(Box::new(Window {
                app,
                painter: presentation::Painter::new(state),
                display: presentation::Display::new(state.clone()),
                viewport: None,
                movie: movie::Movie::new(state.clone()),
                player: Frontend::new(true),
                tx,
                rx,
                painted: Instant::now(),
                last_input: None,
                held: None,
                error: None,
            }))
        }),
    )
    .map_err(|e| anyhow::anyhow!("Could not open STAR/FOLD desktop window: {e}"))
}

struct Window {
    app: App,
    painter: presentation::Painter,
    display: presentation::Display,
    viewport: Option<Viewport>,
    movie: movie::Movie,
    player: Frontend,
    tx: crossbeam_channel::Sender<ClientMessage>,
    rx: crossbeam_channel::Receiver<ClientMessage>,
    painted: Instant,
    last_input: Option<u64>,
    held: Option<u8>,
    error: Option<String>,
}

impl Window {
    fn input(&mut self, ui: &egui::Ui, rect: Rect, v: Viewport) -> bool {
        let frame = ui.ctx().cumulative_frame_nr();
        if self.last_input == Some(frame) {
            return false;
        }
        self.last_input = Some(frame);
        let (events, mut mods, hover) =
            ui.input(|i| (i.events.clone(), i.modifiers, i.pointer.hover_pos()));
        let mut events = events.iter().peekable();
        let mut changed = false;
        while let Some(event) = events.next() {
            let input = match event {
                Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    mods = *modifiers;
                    if !mods.alt
                        && !mods.shift
                        && (mods.ctrl || mods.mac_cmd)
                        && matches!(key, Key::C | Key::X | Key::V)
                    {
                        if *key == Key::V {
                            self.app.desktop_paste();
                        } else {
                            self.app.input(Input::Key {
                                code: if *key == Key::C { "char:c" } else { "char:x" }.into(),
                                modifiers: KeyModifiers::CONTROL.bits(),
                            });
                        }
                        changed = true;
                        continue;
                    }
                    let Some(code) =
                        key_code(*key, mods, matches!(events.peek(), Some(Event::Text(_))))
                    else {
                        continue;
                    };
                    Input::Key {
                        code,
                        modifiers: modifier_bits(mods),
                    }
                }
                Event::ModifiersChanged(next) => {
                    mods = *next;
                    continue;
                }
                Event::Text(text) if !mods.ctrl && !mods.mac_cmd => {
                    if text.chars().count() == 1 {
                        Input::Key {
                            code: format!("char:{text}"),
                            modifiers: modifier_bits(mods),
                        }
                    } else {
                        Input::Paste { text: text.clone() }
                    }
                }
                Event::Paste(text) | Event::Ime(egui::ImeEvent::Commit(text)) => {
                    Input::Paste { text: text.clone() }
                }
                Event::Copy | Event::Cut => Input::Key {
                    code: if matches!(event, Event::Copy) {
                        "char:c"
                    } else {
                        "char:x"
                    }
                    .into(),
                    modifiers: KeyModifiers::CONTROL.bits(),
                },
                Event::PointerButton {
                    button,
                    pos,
                    pressed,
                    modifiers,
                    ..
                } => {
                    let Some(b) = button_index(*button) else {
                        continue;
                    };
                    self.held = pressed.then_some(b);
                    pointer(
                        if *pressed { "down" } else { "up" },
                        b,
                        *pos,
                        rect,
                        v,
                        *modifiers,
                    )
                }
                Event::PointerMoved(pos) => pointer(
                    if self.held.is_some() { "drag" } else { "move" },
                    self.held.unwrap_or(0),
                    *pos,
                    rect,
                    v,
                    mods,
                ),
                Event::MouseWheel {
                    delta, modifiers, ..
                } => {
                    let Some(pos) = hover else { continue };
                    let action = if delta.y.abs() >= delta.x.abs() {
                        if delta.y > 0. {
                            "scroll_up"
                        } else {
                            "scroll_down"
                        }
                    } else if delta.x > 0. {
                        "scroll_left"
                    } else {
                        "scroll_right"
                    };
                    pointer(action, 0, pos, rect, v, *modifiers)
                }
                Event::WindowFocused(false) | Event::PointerGone => {
                    self.held = None;
                    Input::CancelPointer
                }
                _ => continue,
            };
            self.app.input(input);
            changed = true;
        }
        changed
    }
    fn present(&mut self, ui: &mut egui::Ui) -> Result<()> {
        let area = ui.max_rect();
        if !area.is_positive() {
            return Ok(());
        }
        let ctx = ui.ctx();
        if ui.input(|i| i.viewport().close_requested()) && !self.app.closed() {
            self.app.request_window_close();
            if !self.app.closed() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
        }
        let physical = area.size() * ctx.pixels_per_point();
        let scale = (8192. / physical.max_elem())
            .min((32_000_000. / (physical.x * physical.y)).sqrt())
            .min(1.);
        // Preserve native panel allocation even in a small compositor tile.
        // Input uses the inverse mapping in events::pointer.
        let mut v = Viewport {
            width: (physical.x * scale).max(1.) as u32,
            height: (physical.y * scale).max(1.) as u32,
            columns: (area.width() / 10.).clamp(68., 400.) as u16,
            rows: (area.height() / 20.).clamp(36., 300.) as u16,
            generation: self.viewport.map_or(1, |old| old.generation),
        };
        let resized = self.viewport != Some(v);
        if resized {
            v.generation += 1;
            self.app.input(Input::CancelPointer);
        }
        let input = self.input(ui, area, v);
        while let Ok(msg) = self.rx.try_recv() {
            if let ClientMessage::Media { message } = msg {
                self.app.media(message)
            }
        }
        Controller::tick(&mut self.app);
        if self.app.closed() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return Ok(());
        }
        for msg in self
            .app
            .effects()
            .into_iter()
            .chain(self.app.media_chunks())
        {
            match msg {
                ServerMessage::Clipboard { text } => ctx.copy_text(text),
                ServerMessage::Fullscreen { enabled } => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(enabled))
                }
                ServerMessage::Media { message } => self.player.receive(message, &self.tx)?,
                _ => {}
            }
        }
        let dirty = self.app.take_repaint();
        // The movie texture advances independently of the file browser.
        // Keep explicit invalidations immediate and refresh idle transport
        // chrome at the playback status cadence.
        let interval = self.app.frame_interval();
        let interval = if self.movie.layer.is_some()
            && self.player.video_playing()
            && interval == Duration::from_millis(33)
        {
            Duration::from_millis(250)
        } else {
            interval
        };
        if resized || input || dirty || self.painted.elapsed() >= interval {
            let scene = self.app.scene(v);
            // A track change or seek replaces the decoder. Give every
            // generation the actual pane size before HDR conversion.
            self.player.fit_video(&scene, v);
            self.movie.layer = movie::layer(&scene);
            let image = self.painter.draw(&scene)?;
            self.display.update(ctx, image);
            self.viewport = Some(v);
            self.painted = Instant::now();
        }
        // The picker is painted as a texture, so egui cannot infer its
        // interactive regions. Use the same pixel mapping as button events.
        if let Some(pos) = ui
            .input(|i| i.pointer.hover_pos())
            .filter(|p| area.contains(*p))
        {
            if let Some(cursor) = self.app.picker_cursor(events::pixel(pos, area, v)) {
                use starcore::native_surface::Cursor;
                ctx.set_cursor_icon(match cursor {
                    Cursor::Pointer => egui::CursorIcon::PointingHand,
                    Cursor::Text => egui::CursorIcon::Text,
                    _ => egui::CursorIcon::Default,
                });
            }
        }
        let decoded = self.player.tick(&self.tx);
        if let Some(texture) = self.display.id() {
            ui.painter().image(
                texture,
                area,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1., 1.)),
                egui::Color32::WHITE,
            );
            self.movie.paint(ui.painter(), area, v, decoded, texture);
        }
        if self.player.video_playing() {
            // Vsync paces presentation. A timer here can miss the next refresh.
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(Duration::from_millis(33));
        }
        Ok(())
    }
}
impl eframe::App for Window {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        if let Some(error) = &self.error {
            ui.label(error);
            return;
        }
        if let Err(error) = self.present(ui) {
            tracing::error!("Desktop rendering failed: {error:#}");
            self.error = Some(format!("{error:#}"));
            ui.ctx().request_repaint();
        }
    }
    fn on_exit(&mut self) {
        self.player.reset();
        self.app.shutdown();
    }
}
pub fn capabilities() -> Capabilities {
    Capabilities {
        terminal_typography: None,
        terminal_background: None,
        local_frames: false,
        file_exports: false,
        open_urls_v1: false,
        canvas_focus_v1: false,
        clipboard_v1: false,
        pointer_hiding: false,
        streamed_frames: false,
        lossless_frames: false,
        canvas_drag_v1: false,
        native_terminal_cells: false,
        native_font_millipoints: None,
        canvas_video: false,
        canvas_video_high_quality: false,
        canvas_video_pipelined: false,
        key_event_types: false,
        relative_pointer: false,
        cell_presentation: Some(false),
        presentation_switch: false,
        original_media: false,
        video_player: true,
        audio_relay: false,
        audio_pcm_v2: false,
        audio_cache_v1: false,
        video: true,
        local_media: true,
        image_transport: ImageTransport::None,
        pixel_geometry: PixelGeometry::Measured,
        pointer_precision: PointerPrecision::Cells,
        pixel_mouse: true,
        keyboard: true,
        paste: true,
        presentation_ack: true,
        native_surfaces: true,
        physical_text: true,
        native_skins: true,
        native_paths: true,
        native_gradients: true,
        surface_hover: false,
        pixel_layout: true,
        animated_images: false,
        list_page_v1: true,
    }
}
