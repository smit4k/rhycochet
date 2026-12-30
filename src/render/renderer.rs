use anyhow::{Context, Result};
use bytemuck::Pod;
use glam::Vec2;
use glam::camera::rh::proj::directx::perspective;
use image::RgbaImage;
use image::imageops::{self, FilterType};

use super::stage::{Image, Vertex, View};
use super::text::{ATLAS_SIZE, Typesetter};
use super::{Stage, glow};
use crate::game::{Game, Profile};

const GRADE_IMAGE: &str = "Textures/Game/ratings/score_SS.png";

pub struct Renderer {
    typesetter: Typesetter,
    textured: wgpu::RenderPipeline,
    plain: wgpu::RenderPipeline,
    projection: wgpu::Buffer,
    projection_bind_group: wgpu::BindGroup,
    images: Images,
    glyphs: wgpu::Texture,
    vertices: DynamicBuffer,
    /// For smooth edges. If this is 1 then nothing is multisampled.
    samples: u32,
    /// Remade whenever the size of the target changes.
    multisampled: Option<wgpu::Texture>,
}

struct Images {
    glyphs: wgpu::BindGroup,
    note: wgpu::BindGroup,
    border: wgpu::BindGroup,
    cursor: wgpu::BindGroup,
    trail: wgpu::BindGroup,
    glow_trail: wgpu::BindGroup,
    glow_cursor: wgpu::BindGroup,
    glow_cursor_top: wgpu::BindGroup,
    grade: wgpu::BindGroup,
    backgrounds: Vec<wgpu::BindGroup>,
    background_sizes: Vec<Vec2>,
}

impl Images {
    fn get(&self, image: Image) -> Option<&wgpu::BindGroup> {
        match image {
            Image::None => None,
            Image::Glyphs => Some(&self.glyphs),
            Image::Note => Some(&self.note),
            Image::Border => Some(&self.border),
            Image::Cursor => Some(&self.cursor),
            Image::Trail => Some(&self.trail),
            Image::GlowTrail => Some(&self.glow_trail),
            Image::GlowCursor => Some(&self.glow_cursor),
            Image::GlowCursorTop => Some(&self.glow_cursor_top),
            Image::Grade => Some(&self.grade),
            Image::Background(i) => self.backgrounds.get(i),
        }
    }
}

impl Renderer {
    /// `format` is that of the textures to be drawn to. It must not be an sRGB
    /// one, as colours are output as sRGB already. `samples` is how many each
    /// pixel has, which the GPU has to support for that format.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        samples: u32,
        game: &Game,
    ) -> Result<Self> {
        let projection_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("projection"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let image_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("image"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let projection = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("projection"),
            size: size_of::<[[f32; 4]; 4]>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let glyphs = create_texture(device, [ATLAS_SIZE; 2], 1);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            // The game's textures repeat, so opposite edges bleed into each other.
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let bind = |texture: &wgpu::Texture| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &image_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(
                            &texture.create_view(&Default::default()),
                        ),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&sampler),
                    },
                ],
            })
        };
        let upload = |image| bind(&upload_image(device, queue, image));
        let load = |name: &str| -> Result<_> { Ok(upload(load_image(device, game, name)?)) };

        let profile: &Profile = &game.profile;
        let mut backgrounds = Vec::new();
        let mut background_sizes = Vec::new();
        for background in &profile.background_images {
            let image = load_image(device, game, &background.path)?;
            background_sizes.push(Vec2::new(image.width() as f32, image.height() as f32));
            backgrounds.push(upload(image));
        }
        let cursor = load(&profile.cursor.skin)?;
        let images = Images {
            glyphs: bind(&glyphs),
            note: load(&profile.note_skin)?,
            border: load(&profile.border_skin)?,
            trail: match &profile.trail {
                Some(trail) => load(&trail.skin)?,
                None => cursor.clone(),
            },
            cursor,
            glow_trail: upload(glow::trail_image()),
            glow_cursor: upload(glow::cursor_image()),
            glow_cursor_top: upload(glow::cursor_top_image()),
            grade: load(GRADE_IMAGE)?,
            backgrounds,
            background_sizes,
        };
        let font = profile.read(&game.files, &profile.font)?;

        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&projection_layout), Some(&image_layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::include_wgsl!("shader.wgsl"));
        let pipeline =
            |fragment| create_pipeline(device, format, samples, &layout, &shader, fragment);
        Ok(Self {
            typesetter: Typesetter::new(vec![Box::new(font)], Vec::new())
                .with_context(|| format!("could not use {}", profile.font))?,
            textured: pipeline("textured"),
            plain: pipeline("plain"),
            projection_bind_group: device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("projection"),
                layout: &projection_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: projection.as_entire_binding(),
                }],
            }),
            projection,
            images,
            glyphs,
            vertices: DynamicBuffer::new(device),
            samples,
            multisampled: None,
        })
    }

    /// Draws one moment.
    pub fn draw(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target: &wgpu::Texture,
        stage: &Stage,
        time_ms: f64,
    ) {
        let multisampled = match self.multisampled.take() {
            Some(texture) if texture.size() == target.size() => texture,
            _ => {
                // Text is drawn at the size it appears, which has changed.
                self.typesetter.clear();
                device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("multisampled"),
                    size: target.size(),
                    mip_level_count: 1,
                    sample_count: self.samples,
                    dimension: wgpu::TextureDimension::D2,
                    format: target.format(),
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    texture_binding_view_dimension: None,
                    view_formats: &[],
                })
            }
        };
        let multisampled = &*self.multisampled.insert(multisampled);

        let view = View {
            width: target.width() as f32,
            height: target.height() as f32,
        };
        let sizes = &self.images.background_sizes;
        let frame = stage.frame(&mut self.typesetter, view, sizes, time_ms);
        upload_glyphs(queue, &mut self.typesetter, &self.glyphs);
        self.vertices.write(device, queue, &frame.vertices);
        let projection = perspective(stage.vertical_fov(), view.width / view.height, 0.05, 1000.0);
        queue.write_buffer(&self.projection, 0, bytemuck::bytes_of(&projection));

        let target = target.create_view(&Default::default());
        let multisampled = multisampled.create_view(&Default::default());
        let (view, resolve_target, store) = if self.samples > 1 {
            (&multisampled, Some(&target), wgpu::StoreOp::Discard)
        } else {
            (&target, None, wgpu::StoreOp::Store)
        };
        let [r, g, b] = stage.background_colour().as_dvec3().to_array();
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: None,
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a: 1.0 }),
                    store,
                },
            })],
            ..Default::default()
        });
        pass.set_bind_group(0, &self.projection_bind_group, &[]);
        pass.set_vertex_buffer(0, self.vertices.buffer.slice(..));
        for draw in frame.draws {
            let image = self.images.get(draw.image);
            pass.set_pipeline(if image.is_some() {
                &self.textured
            } else {
                &self.plain
            });
            // Plain colours don't use an image, but one has to be set.
            pass.set_bind_group(1, image.unwrap_or(&self.images.glyphs), &[]);
            pass.draw(draw.vertices, 0..1);
        }
        drop(pass);
        queue.submit([encoder.finish()]);
    }
}

fn create_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    samples: u32,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    fragment: &str,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(fragment),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vertex"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<Vertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![
                    0 => Float32x3, 1 => Float32x2, 2 => Float32x4, 3 => Float32x3
                ],
            })],
        },
        primitive: Default::default(),
        multisample: wgpu::MultisampleState {
            count: samples,
            ..Default::default()
        },
        depth_stencil: None,
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(fragment),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// Copies any new glyphs into the texture for them.
pub fn upload_glyphs(queue: &wgpu::Queue, typesetter: &mut Typesetter, texture: &wgpu::Texture) {
    for upload in typesetter.take_uploads() {
        // Glyphs are white, with only their opacity varying.
        let pixels: Vec<_> = upload.alpha.iter().map(|&a| [255, 255, 255, a]).collect();
        let pixels = pixels.as_flattened();
        write_pixels(queue, texture, 0, upload.origin, upload.size, pixels);
    }
}

/// A vertex buffer that is rewritten every frame, and grows as needed.
pub struct DynamicBuffer {
    pub buffer: wgpu::Buffer,
}

impl DynamicBuffer {
    pub fn new(device: &wgpu::Device) -> Self {
        Self {
            buffer: Self::create(device, 1 << 16),
        }
    }

    fn create(device: &wgpu::Device, size: u64) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    pub fn write<T: Pod>(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, contents: &[T]) {
        let bytes: &[u8] = bytemuck::cast_slice(contents);
        let size = bytes.len() as u64;
        if size > self.buffer.size() {
            self.buffer = Self::create(device, size.next_power_of_two());
        }
        queue.write_buffer(&self.buffer, 0, bytes);
    }
}

fn load_image(device: &wgpu::Device, game: &Game, name: &str) -> Result<RgbaImage> {
    let bytes = game.profile.read(&game.files, name)?;
    let image =
        image::load_from_memory(&bytes).with_context(|| format!("could not use image {name}"))?;
    let limit = device.limits().max_texture_dimension_2d;
    Ok(if image.width().max(image.height()) > limit {
        image
            .resize(limit, limit, FilterType::Triangle)
            .into_rgba8()
    } else {
        image.into_rgba8()
    })
}

pub fn create_texture(
    device: &wgpu::Device,
    [width, height]: [u32; 2],
    mip_level_count: u32,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        texture_binding_view_dimension: None,
        view_formats: &[],
    })
}

/// Also makes smaller copies, for when it is drawn at a smaller size.
fn upload_image(device: &wgpu::Device, queue: &wgpu::Queue, mut image: RgbaImage) -> wgpu::Texture {
    let (width, height) = image.dimensions();
    let levels = width.max(height).ilog2() + 1;
    let texture = create_texture(device, [width, height], levels);
    for level in 0..levels {
        let size = [width, height].map(|v| (v >> level).max(1));
        if level > 0 {
            image = imageops::resize(&image, size[0], size[1], FilterType::Triangle);
        }
        write_pixels(queue, &texture, level, [0, 0], size, &image);
    }
    texture
}

pub fn write_pixels(
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    mip_level: u32,
    [x, y]: [u32; 2],
    [width, height]: [u32; 2],
    rgba: &[u8],
) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            mip_level,
            origin: wgpu::Origin3d { x, y, z: 0 },
            ..texture.as_image_copy()
        },
        rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width * 4),
            rows_per_image: None,
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
}
