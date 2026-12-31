use anyhow::{Context, Result};
use bytemuck::Pod;
use glam::camera::rh::proj::directx::perspective;
use glam::{Mat4, Vec2, Vec3};
use image::RgbaImage;
use image::imageops::{self, FilterType};

use super::stage::{Draw, Frame, Image, TrailDot, Vertex, View};
use super::text::{ATLAS_SIZE, Typesetter};
use super::{Stage, glow};
use crate::game::{Game, Profile};
use crate::judge::Grade;

pub struct Renderer {
    typesetter: Typesetter,
    pipelines: Pipelines,
    /// The same, but for on top of the finished picture.
    over: Pipelines,
    projection: wgpu::Buffer,
    projection_bind_group: wgpu::BindGroup,
    images: Images,
    glyphs: wgpu::Texture,
    vertices: DynamicBuffer,
    dots: DynamicBuffer,
    /// For smooth edges. If this is 1 then nothing is multisampled.
    samples: u32,
    /// Remade whenever the size of the target changes.
    multisampled: Option<wgpu::Texture>,
    layers: Layers,
    drawn: Drawn,
}

/// How much there was to draw in a frame.
#[derive(Clone, Copy, Default)]
pub struct Drawn {
    pub calls: usize,
    /// Other than those of trails.
    pub vertices: usize,
    /// The parts of trails that glow.
    pub dots: usize,
}

/// For everything that can be in a frame.
struct Pipelines {
    textured: wgpu::RenderPipeline,
    plain: wgpu::RenderPipeline,
    dots: wgpu::RenderPipeline,
}

/// For adding cursors to each other, which is done like danser-go does.
struct Layers {
    /// Draws a cursor by itself.
    draw: Pipelines,
    /// Adds it to the others.
    add: wgpu::RenderPipeline,
    /// Puts them all on top of the picture.
    finish: wgpu::RenderPipeline,
    image_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    /// Only made if they are needed, and when the size of the target changes.
    textures: Option<LayerTextures>,
}

/// Trails are many faint dots on top of each other. With only 8 bits rounding
/// adds up, which makes their edges noisy.
const LAYER_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

struct LayerTextures {
    size: wgpu::Extent3d,
    /// One cursor, and all of them.
    views: [wgpu::TextureView; 2],
    bind_groups: [wgpu::BindGroup; 2],
}

impl Layers {
    fn textures(&mut self, device: &wgpu::Device, size: wgpu::Extent3d) -> &LayerTextures {
        let textures = match self.textures.take() {
            Some(textures) if textures.size == size => textures,
            _ => {
                let views = [(); 2].map(|()| {
                    let texture = device.create_texture(&wgpu::TextureDescriptor {
                        label: Some("cursors"),
                        size,
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: LAYER_FORMAT,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                            | wgpu::TextureUsages::TEXTURE_BINDING,
                        texture_binding_view_dimension: None,
                        view_formats: &[],
                    });
                    texture.create_view(&Default::default())
                });
                let bind = |view| bind_image(device, &self.image_layout, view, &self.sampler);
                let bind_groups = views.each_ref().map(bind);
                LayerTextures {
                    size,
                    views,
                    bind_groups,
                }
            }
        };
        self.textures.insert(textures)
    }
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
    /// In the same order as [`Grade::ALL`].
    grades: Vec<wgpu::BindGroup>,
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
            Image::Grade(grade) => self.grades.get(grade as usize),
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
            let view = texture.create_view(&Default::default());
            bind_image(device, &image_layout, &view, &sampler)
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
            grades: Grade::ALL
                .iter()
                .map(|grade| load(&format!("Textures/Game/ratings/score_{grade:?}.png")))
                .collect::<Result<_>>()?,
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
        let pipeline = |[vertex, fragment]: [&str; 2], format, samples, blend| {
            let entry_points = [vertex, fragment];
            create_pipeline(
                device,
                format,
                samples,
                &layout,
                &shader,
                entry_points,
                blend,
            )
        };
        const NORMAL: wgpu::BlendState = wgpu::BlendState::ALPHA_BLENDING;
        let pipelines = |format, samples| Pipelines {
            textured: pipeline(["vertex", "textured"], format, samples, NORMAL),
            plain: pipeline(["vertex", "plain"], format, samples, NORMAL),
            dots: pipeline(["dot", "textured"], format, samples, NORMAL),
        };
        let add = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::SrcAlpha,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let add = wgpu::BlendState {
            color: add,
            alpha: add,
        };
        let on_top = wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING;
        Ok(Self {
            typesetter: Typesetter::new(vec![Box::new(font)], Vec::new())
                .with_context(|| format!("could not use {}", profile.font))?,
            pipelines: pipelines(format, samples),
            over: pipelines(format, 1),
            layers: Layers {
                draw: pipelines(LAYER_FORMAT, 1),
                add: pipeline(["cover", "copy"], LAYER_FORMAT, 1, add),
                finish: pipeline(["cover", "copy"], format, 1, on_top),
                image_layout,
                sampler,
                textures: None,
            },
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
            dots: DynamicBuffer::new(device),
            samples,
            multisampled: None,
            drawn: Drawn::default(),
        })
    }

    /// How many samples each pixel has.
    pub fn samples(&self) -> u32 {
        self.samples
    }

    /// What was in the last frame.
    pub fn drawn(&self) -> Drawn {
        self.drawn
    }

    /// Draws one moment once `encoder` is submitted, which has to be before this
    /// is used again.
    pub fn draw(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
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
        self.dots.write::<TrailDot>(device, queue, &frame.dots);
        let projection = perspective(stage.vertical_fov(), view.width / view.height, 0.05, 1000.0);
        queue.write_buffer(&self.projection, 0, bytemuck::bytes_of(&projection));

        let size = target.size();
        let target = target.create_view(&Default::default());
        let multisampled = multisampled.create_view(&Default::default());
        let (view, resolve_target, store) = if self.samples > 1 {
            (&multisampled, Some(&target), wgpu::StoreOp::Discard)
        } else {
            (&target, None, wgpu::StoreOp::Store)
        };
        let [r, g, b] = stage.background_colour().as_dvec3().to_array();
        let background = wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a: 1.0 });
        let mut pass = begin_pass(encoder, view, resolve_target, background, store);
        self.draw_each(&mut pass, &self.pipelines, &frame.draws);
        drop(pass);
        let mut calls = frame.draws.len() + frame.over.len();
        if !frame.glowing.is_empty() {
            let area = |draws: &[Draw]| screen_area(draws, &frame, &projection, size);
            let areas = frame.glowing.iter().map(|draws| area(draws));
            let areas: Vec<_> = areas.collect();
            self.draw_glowing(device, encoder, &target, size, &frame.glowing, &areas);
            calls += frame.glowing.iter().map(Vec::len).sum::<usize>();
            // Each is then added to the others, unless it is off the screen,
            // and they are all put on top of the picture.
            let on_screen = areas.iter().filter(|[_, _, w, h]| *w > 0 && *h > 0);
            calls += on_screen.count() + 1;
        }
        if !frame.over.is_empty() {
            let store = wgpu::StoreOp::Store;
            let mut pass = begin_pass(encoder, &target, None, wgpu::LoadOp::Load, store);
            self.draw_each(&mut pass, &self.over, &frame.over);
        }
        self.drawn = Drawn {
            calls,
            vertices: frame.vertices.len(),
            dots: frame.dots.len(),
        };
    }

    fn draw_each(&self, pass: &mut wgpu::RenderPass, pipelines: &Pipelines, draws: &[Draw]) {
        pass.set_bind_group(0, &self.projection_bind_group, &[]);
        for draw in draws {
            let image = self.images.get(draw.image);
            // Plain colours don't use an image, but one has to be set.
            pass.set_bind_group(1, image.unwrap_or(&self.images.glyphs), &[]);
            if draw.image == Image::GlowTrail {
                pass.set_pipeline(&pipelines.dots);
                pass.set_vertex_buffer(0, self.dots.buffer.slice(..));
                pass.draw(0..6, draw.vertices.clone());
                continue;
            }
            pass.set_pipeline(match image {
                Some(_) => &pipelines.textured,
                None => &pipelines.plain,
            });
            pass.set_vertex_buffer(0, self.vertices.buffer.slice(..));
            pass.draw(draw.vertices.clone(), 0..1);
        }
    }

    /// Adds cursors to each other, and then puts them on top of `target`.
    /// `areas` are the parts of the screen that each is in.
    fn draw_glowing(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: wgpu::Extent3d,
        cursors: &[Vec<Draw>],
        areas: &[[u32; 4]],
    ) {
        let textures = self.layers.textures(device, size);
        let [one, all] = &textures.views;
        let [one_image, all_images] = textures.bind_groups.clone();
        let (one, all) = (one.clone(), all.clone());
        let clear = wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT);
        let store = wgpu::StoreOp::Store;
        let copy = |pass: &mut wgpu::RenderPass, pipeline, image| {
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &self.projection_bind_group, &[]);
            pass.set_bind_group(1, image, &[]);
            pass.draw(0..3, 0..1);
        };
        for (i, (draws, &[x, y, width, height])) in cursors.iter().zip(areas).enumerate() {
            let mut pass = begin_pass(encoder, &one, None, clear, store);
            self.draw_each(&mut pass, &self.layers.draw, draws);
            drop(pass);

            let load = if i == 0 { clear } else { wgpu::LoadOp::Load };
            let mut pass = begin_pass(encoder, &all, None, load, store);
            if width > 0 && height > 0 {
                pass.set_scissor_rect(x, y, width, height);
                copy(&mut pass, &self.layers.add, &one_image);
            }
        }
        let mut pass = begin_pass(encoder, target, None, wgpu::LoadOp::Load, store);
        copy(&mut pass, &self.layers.finish, &all_images);
    }
}

fn begin_pass<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
    resolve_target: Option<&wgpu::TextureView>,
    load: wgpu::LoadOp<wgpu::Color>,
    store: wgpu::StoreOp,
) -> wgpu::RenderPass<'a> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: None,
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target,
            ops: wgpu::Operations { load, store },
        })],
        ..Default::default()
    })
}

/// The part of the screen that something is in, as its left, top, width and
/// height in pixels. It has to be the same distance from the camera everywhere.
fn screen_area(draws: &[Draw], frame: &Frame, projection: &Mat4, size: wgpu::Extent3d) -> [u32; 4] {
    let (mut min, mut max) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
    let mut include = |position: [f32; 3], radius: f32| {
        let (position, radius) = (Vec3::from(position), Vec3::new(radius, radius, 0.0));
        (min, max) = (min.min(position - radius), max.max(position + radius));
    };
    for draw in draws {
        let range = draw.vertices.start as usize..draw.vertices.end as usize;
        if draw.image == Image::GlowTrail {
            for dot in &frame.dots[range] {
                include(dot.position, dot.radius);
            }
        } else {
            for vertex in &frame.vertices[range] {
                include(vertex.position, 0.0);
            }
        }
    }
    if !min.is_finite() {
        return [0; 4];
    }
    let size = Vec2::new(size.width as f32, size.height as f32);
    let [a, b] = [min, max].map(|corner| {
        let screen = projection.project_point3(corner).truncate();
        ((screen * Vec2::new(0.5, -0.5) + 0.5) * size).clamp(Vec2::ZERO, size)
    });
    let (start, end) = (a.min(b).floor(), a.max(b).ceil());
    [start.x, start.y, end.x - start.x, end.y - start.y].map(|v| v as u32)
}

fn bind_image(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    view: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

fn create_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    samples: u32,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    [vertex, fragment]: [&str; 2],
    blend: wgpu::BlendState,
) -> wgpu::RenderPipeline {
    let buffers = [Some(wgpu::VertexBufferLayout {
        array_stride: size_of::<Vertex>() as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Float32x2, 2 => Float32x4, 3 => Float32x3
        ],
    })];
    let dots = [Some(wgpu::VertexBufferLayout {
        array_stride: size_of::<TrailDot>() as u64,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32, 2 => Float32x4],
    })];
    let buffers = match vertex {
        "vertex" => &buffers[..],
        "dot" => &dots[..],
        // Covering everything doesn't need any.
        _ => &[],
    };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(fragment),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(vertex),
            compilation_options: Default::default(),
            buffers,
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
                blend: Some(blend),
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
pub fn upload_image(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    mut image: RgbaImage,
) -> wgpu::Texture {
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
