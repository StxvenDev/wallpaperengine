//! Presentación y composición de los fondos.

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
    pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    crop: wgpu::Buffer,
    image_size: (u32, u32),
}

impl Renderer {
    pub async fn new(window: Arc<Window>, image: &RgbaImage) -> Result<Self> {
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
        let image_size = image.dimensions();
        let max_size = limits.max_texture_dimension_2d;
        ensure!(
            (1..=max_size).contains(&image_size.0) && (1..=max_size).contains(&image_size.1),
            "Image dimensions {}×{} exceed the supported range of 1..={max_size} pixels per side",
            image_size.0,
            image_size.1
        );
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
        let texture = upload_image(&device, &queue, image);
        let view = texture.create_view(&Default::default());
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
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("wallpaper image bindings"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: crop.as_entire_binding(),
                },
            ],
        });
        Ok(Self {
            surface,
            window,
            device,
            queue,
            config,
            configured: false,
            pipeline,
            bind_group,
            crop,
            image_size,
        })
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
            let limit = self.device.limits().max_texture_dimension_2d;
            ensure!(
                width.max(height) <= limit,
                "Window dimensions {width}×{height} exceed the GPU limit of {limit} pixels per side"
            );
            self.surface.configure(&self.device, &self.config);
            let crop = visible_fraction(self.image_size, (width, height));
            self.queue
                .write_buffer(&self.crop, 0, bytemuck::bytes_of(&crop));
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

fn upload_image(device: &wgpu::Device, queue: &wgpu::Queue, image: &RgbaImage) -> wgpu::Texture {
    let size = wgpu::Extent3d {
        width: image.width(),
        height: image.height(),
        depth_or_array_layers: 1,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("wallpaper image"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        texture.as_image_copy(),
        image.as_raw(),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(image.width() * 4),
            rows_per_image: Some(image.height()),
        },
        size,
    );
    texture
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
}
