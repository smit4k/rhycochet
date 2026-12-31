//! A small toolkit for the launcher. Everything is laid out and drawn again
//! each frame. Distances are in logical pixels, from the top left.

use std::collections::HashMap;
use std::time::Instant;

use anyhow::Result;
use bytemuck::{Pod, Zeroable};
use glam::{Vec2, Vec4};
use memmap2::Mmap;

use crate::render::renderer::{DynamicBuffer, create_texture, upload_glyphs, upload_image};
use crate::render::text::{ATLAS_SIZE, Alignment, FontData, Typesetter};

pub const REGULAR_FONT: &[u8] = include_bytes!("../assets/fonts/Geist-Regular.otf");

/// Colours are sRGB.
pub mod theme {
    use glam::Vec4;

    pub const BACKGROUND: Vec4 = rgb(0x0b0b0d);
    pub const PANEL: Vec4 = rgb(0x101013);
    pub const BORDER: Vec4 = rgb(0x1e1e22);
    pub const HOVER: Vec4 = white(0.04);
    /// Behind a few options to choose from, and the light behind the chosen one.
    pub const TRACK: Vec4 = rgb(0x070708);
    pub const SEGMENT: Vec4 = rgb(0x26262b);
    /// Buttons that aren't under the mouse.
    pub const RAISED: Vec4 = rgb(0x1a1a1e);
    pub const TEXT: Vec4 = rgb(0xececee);
    pub const MUTED: Vec4 = rgb(0x9a9aa3);
    pub const FAINT: Vec4 = rgb(0x676770);
    pub const RED: Vec4 = rgb(0xef6b6b);

    /// The game's colour for a difficulty from 1 to 5. They are from Sound Space
    /// Plus, which Rhythia came from, and red is known to be the same.
    pub const fn difficulty(level: u8) -> Vec4 {
        rgb(match level {
            1 => 0x00ff00,
            2 => 0xffb900,
            3 => 0xff0000,
            4 => 0xd76aff,
            5 => 0x36304f,
            _ => 0xffffff,
        })
    }

    const fn rgb(value: u32) -> Vec4 {
        let [_, r, g, b] = value.to_be_bytes();
        Vec4::new(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0)
    }

    const fn white(opacity: f32) -> Vec4 {
        Vec4::new(1.0, 1.0, 1.0, opacity)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Weight {
    Regular,
    Medium,
    SemiBold,
}

#[derive(Clone, Copy)]
pub enum Align {
    Left,
    Centre,
    Right,
}

#[derive(Clone, Copy)]
pub struct Style {
    pub size: f32,
    pub weight: Weight,
    pub colour: Vec4,
}

impl Style {
    pub const fn new(size: f32, weight: Weight, colour: Vec4) -> Self {
        Self {
            size,
            weight,
            colour,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub min: Vec2,
    pub max: Vec2,
}

impl Rect {
    pub const EVERYWHERE: Self = Self {
        min: Vec2::NEG_INFINITY,
        max: Vec2::INFINITY,
    };

    pub fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        let min = Vec2::new(x, y);
        Self {
            min,
            max: min + Vec2::new(width, height),
        }
    }

    pub fn size(&self) -> Vec2 {
        self.max - self.min
    }

    pub fn centre(&self) -> Vec2 {
        self.min.midpoint(self.max)
    }

    pub fn contains(&self, point: Vec2) -> bool {
        point.cmpge(self.min).all() && point.cmplt(self.max).all()
    }

    pub fn shrink(&self, amount: f32) -> Self {
        Self {
            min: self.min + amount,
            max: self.max - amount,
        }
    }
}

/// What the mouse is doing. Positions are in logical pixels.
#[derive(Clone, Copy, Default)]
pub struct Mouse {
    pub position: Option<Vec2>,
    /// Where the button was pressed, for as long as it is held.
    pub pressed_at: Option<Vec2>,
    /// Where the button was pressed and let go, in the frame after it is. The
    /// mouse could already be elsewhere by then.
    pub click: Option<[Vec2; 2]>,
    /// How far to scroll down in this frame.
    pub scroll: f32,
}

/// What the mouse is doing to something in particular.
#[derive(Clone, Copy, Default)]
pub struct Response {
    pub hovered: bool,
    pub pressed: bool,
    pub clicked: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Vertex {
    position: [f32; 2],
    uv: [f32; 2],
    colour: [f32; 4],
    shape: [f32; 4],
}

/// Something that moves, and which one of them it is if there are several.
pub type Id = (&'static str, usize);

struct Eased {
    value: f32,
    /// Whether it was needed in this frame.
    used: bool,
}

pub struct Ui {
    pub mouse: Mouse,
    /// Nothing outside of this is drawn, or can be clicked.
    pub clip: Rect,
    /// How visible everything that is drawn is.
    pub opacity: f32,
    /// Whether something that can be clicked is under the mouse.
    pub over_button: bool,
    /// When this frame began, and how long after the last one that was.
    began: Instant,
    seconds: f32,
    eased: HashMap<Id, Eased>,
    typesetter: Typesetter,
    scale: f32,
    vertices: Vec<Vertex>,
    /// Where the picture is, if there is one. It is drawn below all else.
    picture: Option<Rect>,
    /// Which vertex the logo starts from, if it is shown.
    logo_start: Option<u32>,

    pipeline: wgpu::RenderPipeline,
    image_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    screen_size: wgpu::Buffer,
    screen_bind_group: wgpu::BindGroup,
    glyphs: wgpu::Texture,
    glyphs_bind_group: wgpu::BindGroup,
    logo_bind_group: wgpu::BindGroup,
    buffer: DynamicBuffer,
}

impl Ui {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
    ) -> Result<Self> {
        let screen_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("screen size"),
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
            label: Some("ui image"),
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
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&screen_layout), Some(&image_layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::include_wgsl!("ui.wgsl"));
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("ui"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vertex"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<Vertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x2, 1 => Float32x2, 2 => Float32x4, 3 => Float32x4
                    ],
                })],
            },
            primitive: Default::default(),
            multisample: Default::default(),
            depth_stencil: None,
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fragment"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let screen_size = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("screen size"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let glyphs = create_texture(device, [ATLAS_SIZE; 2], 1);
        let logo = image::load_from_memory(include_bytes!("../assets/logo/rhycochet-64.png"))?;
        let logo = upload_image(device, queue, logo.into_rgba8());
        // In the order of `Weight`.
        let fonts: [&'static [u8]; 3] = [
            REGULAR_FONT,
            include_bytes!("../assets/fonts/Geist-Medium.otf"),
            include_bytes!("../assets/fonts/Geist-SemiBold.otf"),
        ];
        let fonts = fonts.map(|font| Box::new(font) as FontData).into();
        Ok(Self {
            mouse: Mouse::default(),
            clip: Rect::EVERYWHERE,
            opacity: 1.0,
            over_button: false,
            began: Instant::now(),
            seconds: 0.0,
            eased: HashMap::new(),
            typesetter: Typesetter::new(fonts, system_fonts())?,
            scale: 1.0,
            vertices: Vec::new(),
            picture: None,
            logo_start: None,
            screen_bind_group: device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("screen size"),
                layout: &screen_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: screen_size.as_entire_binding(),
                }],
            }),
            glyphs_bind_group: bind_image(device, &image_layout, &sampler, &glyphs),
            logo_bind_group: bind_image(device, &image_layout, &sampler, &logo),
            pipeline,
            image_layout,
            sampler,
            screen_size,
            glyphs,
            buffer: DynamicBuffer::new(device),
        })
    }

    /// Forgets what was drawn in the last frame. `scale` is how many pixels
    /// there are to a logical one.
    pub fn begin(&mut self, scale: f32) {
        if self.scale != scale {
            self.scale = scale;
            self.typesetter.clear();
        }
        self.vertices.clear();
        self.picture = None;
        self.logo_start = None;
        self.clip = Rect::EVERYWHERE;
        self.opacity = 1.0;
        self.over_button = false;
        self.seconds = self.began.elapsed().as_secs_f32();
        self.began = Instant::now();
        self.eased
            .retain(|_, eased| std::mem::take(&mut eased.used));
    }

    /// Follows `target` smoothly, starting from there if it wasn't needed in the
    /// last frame.
    pub fn ease(&mut self, id: Id, target: f32) -> f32 {
        self.ease_from(id, target, target)
    }

    /// The same, but it starts from somewhere else.
    pub fn ease_from(&mut self, id: Id, start: f32, target: f32) -> f32 {
        let eased = self.eased.entry(id).or_insert(Eased {
            value: start,
            used: true,
        });
        eased.used = true;
        approach(&mut eased.value, target, self.seconds);
        eased.value
    }

    /// Makes an area clickable.
    pub fn button(&mut self, area: Rect) -> Response {
        let clip = self.clip;
        let inside = |point: Option<Vec2>| {
            point.is_some_and(|point| area.contains(point) && clip.contains(point))
        };
        let hovered = inside(self.mouse.position);
        self.over_button |= hovered;
        Response {
            hovered: hovered && self.mouse.pressed_at.is_none(),
            pressed: hovered && inside(self.mouse.pressed_at),
            clicked: self
                .mouse
                .click
                .is_some_and(|ends| ends.into_iter().all(|end| inside(Some(end)))),
        }
    }

    pub fn fill(&mut self, area: Rect, radius: f32, colour: Vec4) {
        self.shape(area, radius, 0.0, colour);
    }

    pub fn outline(&mut self, area: Rect, radius: f32, colour: Vec4) {
        self.shape(area, radius, 1.0, colour);
    }

    fn shape(&mut self, area: Rect, radius: f32, border: f32, colour: Vec4) {
        // Edges are kept on whole pixels, so that they are sharp.
        let min = (area.min * self.scale).round();
        let max = (area.max * self.scale).round();
        let half = (max - min) / 2.0;
        if half.cmple(Vec2::ZERO).any() {
            return;
        }
        let radius = (radius * self.scale).min(half.min_element());
        let border = if border > 0.0 {
            (border * self.scale).round().max(1.0)
        } else {
            0.0
        };
        let shape = [half.x, half.y, radius, border];
        self.quad(min, max, [-half, half], colour, shape);
    }

    fn quad(&mut self, min: Vec2, max: Vec2, uv: [Vec2; 2], colour: Vec4, shape: [f32; 4]) {
        // Only the part of it that is inside is drawn.
        let [from, to] = [self.clip.min, self.clip.max].map(|v| (v * self.scale).round());
        let [from, to] = [from.max(min), to.min(max)];
        if from.cmpge(to).any() {
            return;
        }
        let uv_at = |point: Vec2| uv[0] + (uv[1] - uv[0]) * (point - min) / (max - min);
        let [a, b] = [from, to].map(uv_at);
        let (min, max) = (from, to);
        let colour = colour.with_w(colour.w * self.opacity);
        let corners = [
            (min, a),
            (Vec2::new(max.x, min.y), Vec2::new(b.x, a.y)),
            (max, b),
            (Vec2::new(min.x, max.y), Vec2::new(a.x, b.y)),
        ];
        self.vertices
            .extend([0, 1, 2, 0, 2, 3].map(|i: usize| Vertex {
                position: corners[i].0.into(),
                uv: corners[i].1.into(),
                colour: colour.into(),
                shape,
            }));
    }

    pub fn width(&mut self, text: &str, style: Style) -> f32 {
        let pixels = (style.size * self.scale).round();
        self.typesetter.width(text, style.weight as usize) * pixels / self.scale
    }

    /// Draws a line of text, with capital letters centred on `y`. If it is
    /// wider than `max_width` then its end is left out.
    pub fn text(&mut self, text: &str, x: f32, y: f32, align: Align, max_width: f32, style: Style) {
        const CAPITAL_HEIGHT: f32 = 0.71;
        let shortened = (self.width(text, style) > max_width).then(|| {
            let mut kept = text.to_owned();
            while kept.pop().is_some() {
                let shorter = format!("{}…", kept.trim_end());
                if self.width(&shorter, style) <= max_width {
                    return shorter;
                }
            }
            String::new()
        });
        let text = shortened.as_deref().unwrap_or(text);

        let pixels = (style.size * self.scale).round().max(1.0);
        let font = style.weight as usize;
        let (glyphs, width) = self
            .typesetter
            .lay_out(text, font, pixels as u32, Alignment::Pixels);
        let left = x * self.scale
            - match align {
                Align::Left => 0.0,
                Align::Centre => width * pixels / 2.0,
                Align::Right => width * pixels,
            };
        let baseline = y * self.scale + CAPITAL_HEIGHT / 2.0 * pixels;
        let start = Vec2::new(left, baseline).round();
        for glyph in glyphs {
            let size = glyph.size * pixels;
            let min =
                start + Vec2::new(glyph.position.x, -glyph.position.y) * pixels - Vec2::Y * size.y;
            self.quad(
                min.round(),
                min.round() + size,
                glyph.uv,
                style.colour,
                [0.0; 4],
            );
        }
    }

    /// Leaves room for a picture, returning the size in pixels it should have.
    pub fn picture(&mut self, area: Rect) -> [u32; 2] {
        self.picture = Some(area);
        let size = (area.max * self.scale).round() - (area.min * self.scale).round();
        size.max(Vec2::ONE).as_uvec2().into()
    }

    /// Can only be used once in a frame.
    pub fn logo(&mut self, area: Rect) {
        self.logo_start = Some(self.vertices.len() as u32);
        let [min, max] = [area.min, area.max].map(|corner| (corner * self.scale).round());
        self.quad(min, max, [Vec2::ZERO, Vec2::ONE], Vec4::ONE, [0.0; 4]);
    }

    /// Draws everything since `begin` once `encoder` is submitted. If room was
    /// left for a picture, that is where `picture` goes. Without a background, it
    /// goes on top of what is there already.
    pub fn draw(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::Texture,
        picture: Option<&wgpu::Texture>,
        background: Option<Vec4>,
    ) {
        self.clip = Rect::EVERYWHERE;
        self.opacity = 1.0;
        let everything_else = self.vertices.len() as u32;
        if let Some(area) = self.picture {
            let [min, max] = [area.min, area.max].map(|corner| (corner * self.scale).round());
            self.quad(min, max, [Vec2::ZERO, Vec2::ONE], Vec4::ONE, [0.0; 4]);
        }
        upload_glyphs(queue, &mut self.typesetter, &self.glyphs);
        self.buffer.write(device, queue, &self.vertices);
        let size = Vec2::new(target.width() as f32, target.height() as f32);
        queue.write_buffer(&self.screen_size, 0, bytemuck::bytes_of(&size));

        let load = background.map_or(wgpu::LoadOp::Load, |colour| {
            let [r, g, b, a] = colour.as_dvec4().to_array();
            wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a })
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("ui"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target.create_view(&Default::default()),
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.screen_bind_group, &[]);
        pass.set_vertex_buffer(0, self.buffer.buffer.slice(..));
        if let Some(picture) = picture {
            let picture = bind_image(device, &self.image_layout, &self.sampler, picture);
            pass.set_bind_group(1, &picture, &[]);
            pass.draw(everything_else..self.vertices.len() as u32, 0..1);
        }
        // The logo is a different image from everything around it.
        let logo = match self.logo_start {
            Some(start) => start..(start + 6).min(everything_else),
            None => 0..0,
        };
        pass.set_bind_group(1, &self.glyphs_bind_group, &[]);
        pass.draw(0..logo.start, 0..1);
        pass.set_bind_group(1, &self.logo_bind_group, &[]);
        pass.draw(logo.clone(), 0..1);
        pass.set_bind_group(1, &self.glyphs_bind_group, &[]);
        pass.draw(logo.end..everything_else, 0..1);
    }
}

/// Moves most of the way there in 50 ms.
fn approach(value: &mut f32, target: f32, seconds: f32) {
    *value += (target - *value) * (1.0 - (-seconds / 0.05).exp());
    if (*value - target).abs() < 0.01 {
        *value = target;
    }
}

/// Fonts that come with Windows, for scripts that ours doesn't have.
fn system_fonts() -> Vec<FontData> {
    let folder = std::env::var_os("WINDIR").unwrap_or_else(|| "C:/Windows".into());
    ["segoeui.ttf", "YuGothM.ttc", "malgun.ttf", "msyh.ttc"]
        .iter()
        .filter_map(|name| {
            let path = std::path::Path::new(&folder).join("Fonts").join(name);
            let file = std::fs::File::open(path).ok()?;
            // SAFETY: these fonts are part of Windows, and nothing changes them
            // while they are in use.
            let font = unsafe { Mmap::map(&file) }.ok()?;
            Some(Box::new(font) as FontData)
        })
        .collect()
}

fn bind_image(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    texture: &wgpu::Texture,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(
                    &texture.create_view(&Default::default()),
                ),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn animations_arrive() {
        let mut value = 0.0;
        approach(&mut value, 10.0, 0.05);
        assert!((6.0..7.0).contains(&value));
        for _ in 0..20 {
            approach(&mut value, 10.0, 0.05);
        }
        assert_eq!(value, 10.0);
    }
}
