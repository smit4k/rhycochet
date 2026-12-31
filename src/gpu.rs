//! What draws everything, whether or not there is a window.

use anyhow::{Context, Result};

use crate::game::Game;
use crate::render::Renderer;

/// Copies all use the same GPU, and can be on other threads.
#[derive(Clone)]
pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    /// That of everything that is drawn to.
    pub format: wgpu::TextureFormat,
    /// The kinds of anti-aliasing that can be used, from the least samples to
    /// the most.
    pub sample_counts: Vec<u32>,
    pub name: String,
    /// Which interface is used to draw, and the version of the driver.
    pub driver: String,
}

impl Gpu {
    pub async fn new(adapter: &wgpu::Adapter, format: wgpu::TextureFormat) -> Result<Self> {
        // Without this, only 1 and 4 samples are allowed.
        let features = wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES;
        let features = adapter.features() & features;
        let descriptor = wgpu::DeviceDescriptor {
            required_features: features,
            ..Default::default()
        };
        let (device, queue) = adapter.request_device(&descriptor).await?;
        let sample_counts = if features.is_empty() {
            vec![1, 4]
        } else {
            let features = adapter.get_texture_format_features(format);
            features.flags.supported_sample_counts()
        };
        let info = adapter.get_info();
        let driver = [format!("{:?}", info.backend), info.driver_info];
        let driver = driver.into_iter().filter(|part| !part.is_empty());
        Ok(Self {
            device,
            queue,
            format,
            sample_counts,
            name: info.name,
            driver: driver.collect::<Vec<_>>().join(", "),
        })
    }

    /// For when there isn't a window to draw to.
    pub fn without_window() -> Result<Self> {
        pollster::block_on(async {
            let descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
            let adapter = wgpu::Instance::new(descriptor)
                .request_adapter(&wgpu::RequestAdapterOptions {
                    power_preference: wgpu::PowerPreference::HighPerformance,
                    ..Default::default()
                })
                .await
                .context("could not find a usable GPU")?;
            Self::new(&adapter, wgpu::TextureFormat::Rgba8Unorm).await
        })
    }

    /// Makes a renderer for windows and for pictures from `picture`. If the GPU
    /// can't do that many samples then it uses fewer.
    pub fn renderer(&self, game: &Game, samples: u32) -> Result<Renderer> {
        let mut usable = self.sample_counts.iter().copied();
        let samples = usable.rfind(|&count| count <= samples).unwrap_or(1);
        Renderer::new(&self.device, &self.queue, self.format, samples, game)
    }

    /// Makes something to draw to that can then be shown in the launcher, or
    /// copied from.
    pub fn picture(&self, width: u32, height: u32) -> wgpu::Texture {
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("picture"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            texture_binding_view_dimension: None,
            view_formats: &[],
        })
    }
}
