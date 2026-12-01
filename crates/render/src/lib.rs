//! Presentación y composición de los fondos.

mod quality;
mod viewport;
pub use viewport::Viewport;

use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use image::RgbaImage;
use winit::{dpi::PhysicalSize, window::Window};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameStatus {
    Presented,
    /// The window has a zero-sized client area.
    Suspended,
    /// The caller should schedule another redraw.
    Retry,
}

pub struct Renderer {
    surface: wgpu::Surface<'static>,
    window: Arc<Window>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    configured: bool,
    viewport: Option<Viewport>,
    pipeline: wgpu::RenderPipeline,
    texture: wgpu::Texture,
    source_size: (u32, u32),
    sampler: wgpu::Sampler,
    bind_group: wgpu::BindGroup,
    crop: wgpu::Buffer,
    max_texture_dimension: u32,
}

impl Renderer {
    pub async fn new(window: Arc<Window>, image: &RgbaImage) -> Result<Self> {
        Self::new_with_quality(window, image, 100).await
    }

    pub async fn new_with_quality(
        window: Arc<Window>,
        image: &RgbaImage,
        quality: u32,
    ) -> Result<Self> {
        let instance = wgpu::Instance::default();
        let surface = instance
            .create_surface(Arc::clone(&window))
            .context("Could not create a GPU surface for the wallpaper window")?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                compatible_surface: Some(&surface),
                power_preference: wgpu::PowerPreference::LowPower,
                ..Default::default()
            })
            .await
            .context("No compatible graphics adapter could present to the wallpaper window")?;
        let limits = wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits());
        let max_size = limits.max_texture_dimension_2d;
        let pixels = quality::texture_pixels(image, quality, max_size)?;
        let (device, queue) = adapter
            .request_device(
                &wgpu::DeviceDescriptor {
                    label: Some("wallpaper device"),
                    required_limits: limits,
                    ..Default::default()
                },
                None,
            )
            .await
            .context("Could not open the graphics device for the wallpaper")?;
        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .context("No compatible presentation configuration is available")?;
        config.format = surface
            .get_capabilities(&adapter)
            .formats
            .into_iter()
            .find(wgpu::TextureFormat::is_srgb)
            .context("No sRGB presentation format is available")?;
        config.width = size.width;
        config.height = size.height;

        let pipeline = create_pipeline(&device, config.format);
        let texture = create_frame_texture(&device, pixels.dimensions());
        write_frame(&queue, &texture, &pixels);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("wallpaper sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let crop = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("visible image fraction"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = bind_frame(&device, &pipeline, &texture, &sampler, &crop);
        Ok(Self {
            surface,
            window,
            device,
            queue,
            config,
            configured: false,
            viewport: None,
            pipeline,
            texture,
            source_size: image.dimensions(),
            sampler,
            bind_group,
            crop,
            max_texture_dimension: max_size,
        })
    }

    /// Uploads decoded RGBA pixels. The current image remains usable if its replacement is invalid.
    pub fn update_frame(&mut self, frame: &RgbaImage) -> Result<()> {
        self.update_frame_with_quality(frame, 100)
    }

    pub fn update_frame_with_quality(&mut self, frame: &RgbaImage, quality: u32) -> Result<()> {
        let pixels = quality::texture_pixels(frame, quality, self.max_texture_dimension)?;
        let current = (self.texture.width(), self.texture.height());
        let next = pixels.dimensions();
        if needs_new_texture(current, next, self.max_texture_dimension)? {
            self.texture = create_frame_texture(&self.device, next);
            self.bind_group = bind_frame(
                &self.device,
                &self.pipeline,
                &self.texture,
                &self.sampler,
                &self.crop,
            );
        }
        if self.source_size != frame.dimensions() {
            self.source_size = frame.dimensions();
            if self.configured {
                self.write_crop();
            }
        }
        write_frame(&self.queue, &self.texture, &pixels);
        Ok(())
    }

    /// Limita el dibujo a la región de esta pantalla en el escritorio virtual.
    pub fn set_viewport(&mut self, viewport: Option<Viewport>) {
        self.viewport = viewport;
        if self.configured {
            self.write_crop();
        }
    }

    fn write_crop(&self) {
        let image = self.source_size;
        let size = (self.config.width, self.config.height);
        let viewport = self.viewport.unwrap_or(Viewport {
            canvas: size,
            origin: (0, 0),
            extent: size,
        });
        self.queue.write_buffer(
            &self.crop,
            0,
            bytemuck::bytes_of(&viewport.transform(image)),
        );
    }

    pub fn resize(&mut self, size: PhysicalSize<u32>) {
        if (self.config.width, self.config.height) != (size.width, size.height) {
            self.config.width = size.width;
            self.config.height = size.height;
            self.configured = false;
        }
    }

    pub fn render(&mut self) -> Result<FrameStatus> {
        let (width, height) = (self.config.width, self.config.height);
        if width == 0 || height == 0 {
            return Ok(FrameStatus::Suspended);
        }
        if !self.configured {
            let limit = self.max_texture_dimension;
            ensure!(
                width.max(height) <= limit,
                "Window dimensions {width}×{height} exceed the GPU limit of {limit} pixels per side"
            );
            self.surface.configure(&self.device, &self.config);
            self.write_crop();
            self.configured = true;
        }
        let frame = match self.surface.get_current_texture() {
            Ok(frame) => frame,
            Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                self.resize(self.window.inner_size());
                self.configured = false;
                return Ok(FrameStatus::Retry);
            }
            Err(wgpu::SurfaceError::Timeout) => return Ok(FrameStatus::Retry),
            Err(error) => return Err(error).context("Could not acquire a wallpaper frame"),
        };
        let output = frame.texture.create_view(&Default::default());
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("draw wallpaper"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &output,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit([encoder.finish()]);
        self.window.pre_present_notify();
        frame.present();
        Ok(FrameStatus::Presented)
    }
}

fn create_frame_texture(device: &wgpu::Device, (width, height): (u32, u32)) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wallpaper image"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

fn bind_frame(
    device: &wgpu::Device,
    pipeline: &wgpu::RenderPipeline,
    texture: &wgpu::Texture,
    sampler: &wgpu::Sampler,
    crop: &wgpu::Buffer,
) -> wgpu::BindGroup {
    let view = texture.create_view(&Default::default());
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("wallpaper image bindings"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: crop.as_entire_binding(),
            },
        ],
    })
}

fn write_frame(queue: &wgpu::Queue, texture: &wgpu::Texture, image: &RgbaImage) {
    queue.write_texture(
        texture.as_image_copy(),
        image.as_raw(),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(image.width() * 4),
            rows_per_image: Some(image.height()),
        },
        texture.size(),
    );
}

fn create_pipeline(device: &wgpu::Device, format: wgpu::TextureFormat) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("wallpaper shader"),
        source: wgpu::ShaderSource::Wgsl(include_str!("wallpaper.wgsl").into()),
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("wallpaper pipeline"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(format.into())],
        }),
        multiview: None,
        cache: None,
    })
}

fn visible_fraction(image: (u32, u32), window: (u32, u32)) -> [f32; 2] {
    let image_aspect = image.0 as f32 / image.1 as f32;
    let window_aspect = window.0 as f32 / window.1 as f32;
    [
        (window_aspect / image_aspect).min(1.0),
        (image_aspect / window_aspect).min(1.0),
    ]
}

fn validate_frame_size((width, height): (u32, u32), limit: u32) -> Result<()> {
    ensure!(
        (1..=limit).contains(&width) && (1..=limit).contains(&height),
        "Image dimensions {width}×{height} exceed the supported range of 1..={limit} pixels per side"
    );
    Ok(())
}

fn needs_new_texture(current: (u32, u32), next: (u32, u32), limit: u32) -> Result<bool> {
    if current == next {
        return Ok(false);
    }
    validate_frame_size(next, limit)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::visible_fraction;

    #[test]
    fn wallpaper_shader_validates_without_a_gpu() -> anyhow::Result<()> {
        use naga::valid::{Capabilities, ValidationFlags, Validator};

        let source = include_str!("wallpaper.wgsl");
        let module = naga::front::wgsl::parse_str(source)
            .map_err(|error| anyhow::anyhow!(error.emit_to_string(source)))?;
        Validator::new(ValidationFlags::all(), Capabilities::empty()).validate(&module)?;
        Ok(())
    }

    #[test]
    fn cover_crops_only_the_axis_that_overflows() {
        assert_eq!(visible_fraction((400, 200), (100, 100)), [0.5, 1.0]);
        assert_eq!(visible_fraction((200, 400), (100, 100)), [1.0, 0.5]);
        assert_eq!(visible_fraction((200, 400), (400, 800)), [1.0, 1.0]);
    }

    #[test]
    fn animation_reuses_equal_frames_and_resizes_only_for_supported_dimensions()
    -> anyhow::Result<()> {
        let current = (8, 4);
        assert!(!super::needs_new_texture(current, (8, 4), 16)?);
        assert!(super::needs_new_texture(current, (4, 8), 16)?);
        assert!(super::needs_new_texture(current, (16, 1), 16)?);
        for invalid in [(0, 4), (8, 0), (17, 4), (8, 17)] {
            assert!(super::needs_new_texture(current, invalid, 16).is_err());
        }
        Ok(())
    }
}
