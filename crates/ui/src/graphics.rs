use anyhow::{Context, Result};
use egui_wgpu::{Renderer, ScreenDescriptor, wgpu};
use std::sync::Arc;
use winit::{dpi::PhysicalSize, window::Window};

pub(super) struct Graphics {
    surface: wgpu::Surface<'static>,
    gpu: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    ready: bool,
    painter: Renderer,
}

impl Graphics {
    pub async fn new(window: Arc<Window>) -> Result<Self> {
        let instance = wgpu::Instance::default();
        let size = window.inner_size();
        let surface = instance
            .create_surface(window)
            .context("No se pudo crear la superficie de ajustes")?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                compatible_surface: Some(&surface),
                power_preference: wgpu::PowerPreference::LowPower,
                ..Default::default()
            })
            .await
            .context("No se encontró un adaptador gráfico compatible con los ajustes")?;
        let (gpu, queue) = adapter
            .request_device(
                &wgpu::DeviceDescriptor {
                    label: Some("Settings"),
                    required_limits: wgpu::Limits::downlevel_defaults()
                        .using_resolution(adapter.limits()),
                    ..Default::default()
                },
                None,
            )
            .await
            .context("No se pudo abrir el dispositivo gráfico de ajustes")?;
        let mut config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .context("La ventana de ajustes carece de una configuración compatible")?;
        config.format =
            egui_wgpu::preferred_framebuffer_format(&surface.get_capabilities(&adapter).formats)?;
        let painter = Renderer::new(&gpu, config.format, None, 1, true);
        Ok(Self {
            surface,
            gpu,
            queue,
            config,
            ready: false,
            painter,
        })
    }

    pub fn texture_limit(&self) -> usize {
        self.gpu.limits().max_texture_dimension_2d as usize
    }

    pub fn invalidate(&mut self) {
        self.ready = false;
    }

    pub fn acquire(
        &mut self,
        size: PhysicalSize<u32>,
    ) -> Result<wgpu::SurfaceTexture, wgpu::SurfaceError> {
        if !self.ready || (self.config.width, self.config.height) != (size.width, size.height) {
            self.config.width = size.width;
            self.config.height = size.height;
            self.surface.configure(&self.gpu, &self.config);
            self.ready = true;
        }
        self.surface.get_current_texture()
    }

    pub fn paint(
        &mut self,
        window: &Window,
        frame: wgpu::SurfaceTexture,
        shapes: &[egui::ClippedPrimitive],
        textures: egui::TexturesDelta,
        pixels_per_point: f32,
    ) {
        let screen = ScreenDescriptor {
            size_in_pixels: [self.config.width, self.config.height],
            pixels_per_point,
        };
        for (id, delta) in &textures.set {
            self.painter
                .update_texture(&self.gpu, &self.queue, *id, delta);
        }
        let view = frame.texture.create_view(&Default::default());
        let mut encoder = self.gpu.create_command_encoder(&Default::default());
        let commands =
            self.painter
                .update_buffers(&self.gpu, &self.queue, &mut encoder, shapes, &screen);
        {
            let mut pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("Settings UI"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                })
                .forget_lifetime();
            self.painter.render(&mut pass, shapes, &screen);
        }
        self.queue
            .submit(commands.into_iter().chain([encoder.finish()]));
        window.pre_present_notify();
        frame.present();
        for id in &textures.free {
            self.painter.free_texture(id);
        }
    }
}
