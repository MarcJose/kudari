// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Draws the frames of the core with `wgpu`, in the same pass as the controls of COSMIC. The
//! window fills the [`Sheets`], and the graphics card takes over what changed on them.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use cosmic::iced::wgpu::{self, util::DeviceExt};
use cosmic::iced::widget::shader::{Pipeline, Primitive, Program, Viewport};
use cosmic::iced::{Rectangle, mouse};
use kudari_core::atlas::Area;
use kudari_core::pane::Geometry;
use kudari_core::quads::{Corner, Layer, OWN_COLORS, Quads};
use kudari_core::sessions::TerminalId;
use kudari_core::surface::Drawn;

use crate::post::{self, Mail};

/// The words of a [`Corner`].
const WORDS: usize = size_of::<Corner>() / size_of::<u32>();
/// The sides of a texture that every graphics card has.
const TEXTURE: u32 = 8192;

/// Some lines of a layer.
#[derive(Default)]
struct Band {
    words: Vec<u32>,
    changed: bool,
}

/// Parts of a texture of `width` and `height`, with their pixels.
#[derive(Default)]
struct Image {
    width: u32,
    height: u32,
    fresh: Vec<(Area, Vec<u32>)>,
}

impl Image {
    /// All of a new texture.
    fn whole(area: Area, pixels: Vec<u32>) -> Self {
        let all = Area {
            left: 0,
            top: 0,
            ..area
        };
        Self {
            width: area.width,
            height: area.height,
            fresh: vec![(all, pixels)],
        }
    }
}

/// The frame of a terminal, and what of it the graphics card does not have yet.
#[derive(Default)]
struct Sheet {
    place: Geometry,
    corner: (f64, f64),
    bands: [Vec<Band>; 4],
    atlas: Image,
    badge: Option<(Image, Band)>,
}

impl Sheet {
    /// Takes over what the frame in `quads` changed. `whole` tells whether all of it was drawn.
    fn take(&mut self, quads: &mut Quads, whole: bool) {
        for (layer, bands) in Layer::ALL.into_iter().zip(&mut self.bands) {
            bands.resize_with(quads.bands(layer), Band::default);
            for (number, band) in bands.iter_mut().enumerate() {
                let Some(room) = quads.room(layer, number, band.words.len() / WORDS) else {
                    continue;
                };
                let anew = room * WORDS != band.words.len();
                if anew {
                    band.words.clear();
                    band.words.resize(room * WORDS, 0);
                }
                quads.write(layer, number, &mut band.words, anew);
                band.changed = true;
            }
        }
        let fresh = quads.atlas_mut().take_fresh();
        let atlas = quads.atlas();
        if self.atlas.width != atlas.side() {
            self.atlas = Image::whole(atlas.all(), atlas.pixels().to_vec());
        } else if let Some(area) = fresh.filter(|area| !area.is_empty()) {
            self.atlas.fresh.push((area, part(atlas.pixels(), atlas.side(), area)));
        }
        if whole {
            self.take_badge(quads);
        }
    }

    fn take_badge(&mut self, quads: &mut Quads) {
        let area = quads.badge_area();
        if area.is_empty() {
            self.badge = None;
        }
        if let Some(pixels) = quads.take_badge() {
            let band = Band {
                words: picture(area, self.place.pixel_ratio),
                changed: true,
            };
            self.badge = Some((Image::whole(area, pixels), band));
        }
    }
}

/// The pixels of an area in an image of `side` pixels a line.
fn part(pixels: &[u32], side: u32, area: Area) -> Vec<u32> {
    let (left, width) = (area.left as usize, area.width as usize);
    pixels
        .chunks_exact(side.max(1) as usize)
        .skip(area.top as usize)
        .take(area.height as usize)
        .filter_map(|line| line.get(left..left + width))
        .flatten()
        .copied()
        .collect()
}

/// The corners of a whole image over an area of the terminal, in pixels of the device.
fn picture(area: Area, ratio: f64) -> Vec<u32> {
    let side = |at: u32| (f64::from(at) / ratio) as f32;
    let (left, right) = (side(area.left), side(area.left + area.width));
    let (top, bottom) = (side(area.top), side(area.top + area.height));
    let kind = u32::from_ne_bytes([OWN_COLORS, 0, 0, 0]);
    let corner = |x: f32, y: f32, u: f32, v: f32| [x.to_bits(), y.to_bits(), u.to_bits(), v.to_bits(), u32::MAX, kind];
    [
        corner(left, top, 0.0, 0.0),
        corner(right, top, 1.0, 0.0),
        corner(left, bottom, 0.0, 1.0),
        corner(right, top, 1.0, 0.0),
        corner(right, bottom, 1.0, 1.0),
        corner(left, bottom, 0.0, 1.0),
    ]
    .concat()
}

/// The frames of all terminals.
#[derive(Default)]
struct Pile {
    sheets: BTreeMap<TerminalId, Sheet>,
    /// Those of the tab in front.
    shown: Vec<TerminalId>,
    /// Pixels of the device for each of the interface, once the window drew for the first time.
    ratio: Option<f64>,
    /// The [`Gpu`] that drew last, by its number.
    gpu: Option<u64>,
    /// What the graphics card has of the terminals, and the sheets do not have any more.
    panels: BTreeMap<TerminalId, Panel>,
    device: Option<wgpu::Device>,
}

/// What the window and the graphics card share.
#[derive(Clone, Default)]
pub struct Sheets(Arc<Mutex<Pile>>);

impl std::fmt::Debug for Sheets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Sheets")
    }
}

impl Sheets {
    /// The longest side of a texture that the atlas may take.
    pub const MOST: u32 = TEXTURE;

    fn open(&self) -> MutexGuard<'_, Pile> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn ratio(&self) -> Option<f64> {
        self.open().ratio
    }

    /// Begins new frames, with the terminals that still live.
    pub fn begin(&self, alive: &[TerminalId]) {
        let mut pile = self.open();
        pile.sheets.retain(|terminal, _| alive.contains(terminal));
        pile.shown.clear();
    }

    /// Frees all frames, once nobody has seen them for long.
    pub fn release(&self) {
        let mut pile = self.open();
        pile.sheets.clear();
        pile.shown.clear();
        pile.panels.clear();
        // The card lets go of what the last frame used only when it is asked again.
        if let Some(device) = &pile.device {
            let _ = device.poll(wgpu::PollType::Poll);
        }
    }

    pub fn take(&self, drawn: Drawn) {
        let mut pile = self.open();
        pile.shown.push(drawn.terminal);
        let sheet = pile.sheets.entry(drawn.terminal).or_default();
        (sheet.place, sheet.corner) = (drawn.place, drawn.corner);
        match drawn.sheet {
            Some(quads) => sheet.take(quads, drawn.whole),
            None => *sheet = Sheet::default(),
        }
    }
}

/// A buffer with corners, and how many.
struct Corners {
    buffer: wgpu::Buffer,
    count: u32,
}

struct Texture {
    width: u32,
    height: u32,
    pixels: wgpu::Texture,
    group: wgpu::BindGroup,
}

/// What a terminal has on the graphics card.
struct Panel {
    place: wgpu::Buffer,
    /// Where it may draw, in pixels of the device.
    part: [u32; 4],
    bands: [Vec<Option<Corners>>; 4],
    atlas: Option<Texture>,
    badge: Option<(Texture, Option<Corners>)>,
}

pub struct Gpu {
    number: u64,
    pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
}

impl Pipeline for Gpu {
    fn new(device: &wgpu::Device, _: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        static NUMBER: AtomicU64 = AtomicU64::new(0);
        let shader = device.create_shader_module(wgpu::include_wgsl!("glyph.wgsl"));
        let attributes = wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Unorm8x4, 3 => Unorm8x4];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("terminal"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("corner"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: size_of::<Corner>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &attributes,
                }],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("pixel"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self {
            number: NUMBER.fetch_add(1, Ordering::Relaxed),
            pipeline,
            sampler: device.create_sampler(&wgpu::SamplerDescriptor::default()),
        }
    }
}

fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_ne_bytes()).collect()
}

/// The card that takes over a frame, and the way to it.
struct Card<'a> {
    device: &'a wgpu::Device,
    queue: &'a wgpu::Queue,
    pipeline: &'a wgpu::RenderPipeline,
    sampler: &'a wgpu::Sampler,
}

impl Card<'_> {
    fn panel(&self) -> Panel {
        Panel {
            place: self.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: 16,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            part: [0; 4],
            bands: Default::default(),
            atlas: None,
            badge: None,
        }
    }

    fn corners(&self, corners: &mut Option<Corners>, band: &mut Band) {
        if !std::mem::take(&mut band.changed) {
            return;
        }
        let count = (band.words.len() / WORDS) as u32;
        match corners {
            _ if count == 0 => *corners = None,
            Some(corners) if corners.count == count => {
                self.queue.write_buffer(&corners.buffer, 0, &bytes(&band.words));
            }
            _ => {
                let buffer = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: None,
                    contents: &bytes(&band.words),
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                });
                *corners = Some(Corners { buffer, count });
            }
        }
    }

    fn texture(&self, place: &wgpu::Buffer, texture: &mut Option<Texture>, image: &mut Image) {
        let (width, height) = (image.width, image.height);
        if width == 0 || height == 0 {
            return;
        }
        let fits = |texture: &Texture| texture.width == width && texture.height == height;
        if !texture.as_ref().is_some_and(fits) {
            *texture = Some(self.empty(place, width, height));
        }
        let Some(texture) = texture else {
            return;
        };
        for (area, pixels) in image.fresh.drain(..) {
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture.pixels,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: area.left,
                        y: area.top,
                        z: 0,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                &bytes(&pixels),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(area.width * 4),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: area.width,
                    height: area.height,
                    depth_or_array_layers: 1,
                },
            );
        }
    }

    fn empty(&self, place: &wgpu::Buffer, width: u32, height: u32) -> Texture {
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Bgra8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let image = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let entry = |binding, resource| wgpu::BindGroupEntry { binding, resource };
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[
                entry(0, place.as_entire_binding()),
                entry(1, wgpu::BindingResource::TextureView(&image)),
                entry(2, wgpu::BindingResource::Sampler(self.sampler)),
            ],
        });
        Texture {
            width,
            height,
            pixels: texture,
            group,
        }
    }
}

/// Where a terminal with its corner at `corner` goes on a surface that begins at `left`, `top` of
/// the window and has `width` and `height`, all in pixels of the device: what turns its places
/// into those of the target, and the part of the window it has.
fn target(place: &Geometry, corner: (f64, f64), [left, top, width, height]: [f64; 4]) -> ([f32; 4], [u32; 4]) {
    let ratio = place.pixel_ratio;
    // On a whole pixel of the screen, as the glyphs were drawn for.
    let (x, y) = ((corner.0 * ratio).round(), (corner.1 * ratio).round());
    let factors = [
        2.0 * ratio / width,
        -2.0 * ratio / height,
        2.0 * x / width - 1.0,
        1.0 - 2.0 * y / height,
    ];
    // Nothing outside of the surface, which `wgpu` would refuse.
    let within = |at: f64, side: f64| at.clamp(0.0, side);
    let (right, bottom) = (
        within(x + (place.width * ratio).round(), width),
        within(y + (place.height * ratio).round(), height),
    );
    let (x, y) = (within(x, width), within(y, height));
    let part = [left + x, top + y, right - x, bottom - y];
    (factors.map(|factor| factor as f32), part.map(|side| side as u32))
}

/// The widget of the toolkit for own drawings gives the sheets to the graphics card.
impl<Message> Program<Message> for Sheets {
    type State = ();
    type Primitive = Self;

    fn draw(&self, (): &(), _: mouse::Cursor, _: Rectangle) -> Self {
        self.clone()
    }
}

impl Primitive for Sheets {
    type Pipeline = Gpu;

    fn prepare(&self, gpu: &mut Gpu, device: &wgpu::Device, queue: &wgpu::Queue, bounds: &Rectangle, view: &Viewport) {
        let mut pile = self.open();
        let ratio = view.scale_factor();
        let moved = pile.ratio.replace(ratio) != Some(ratio);
        let before = pile.gpu.replace(gpu.number);
        if before != Some(gpu.number) {
            pile.panels.clear();
            pile.device = Some(device.clone());
        }
        if moved || before.is_some_and(|before| before != gpu.number) {
            // What the sheets have does not fit. The next frame comes right away.
            pile.sheets.clear();
            pile.shown.clear();
            post::send(Mail::Lost);
            return;
        }
        let side = |length: f32| (f64::from(length) * ratio).round();
        let surface = [side(bounds.x), side(bounds.y), side(bounds.width), side(bounds.height)];
        let card = Card {
            device,
            queue,
            pipeline: &gpu.pipeline,
            sampler: &gpu.sampler,
        };
        let Pile {
            sheets, shown, panels, ..
        } = &mut *pile;
        panels.retain(|terminal, _| sheets.contains_key(terminal));
        for (terminal, sheet) in sheets.iter_mut().filter(|(terminal, _)| shown.contains(terminal)) {
            let panel = panels.entry(*terminal).or_insert_with(|| card.panel());
            let (factors, part) = target(&sheet.place, sheet.corner, surface);
            queue.write_buffer(&panel.place, 0, &bytes(&factors.map(f32::to_bits)));
            panel.part = part;
            for (bands, corners) in sheet.bands.iter_mut().zip(&mut panel.bands) {
                corners.resize_with(bands.len(), || None);
                for (band, corners) in bands.iter_mut().zip(corners) {
                    card.corners(corners, band);
                }
            }
            card.texture(&panel.place, &mut panel.atlas, &mut sheet.atlas);
            let Some((image, band)) = &mut sheet.badge else {
                panel.badge = None;
                continue;
            };
            let (texture, mut corners) = panel.badge.take().unzip();
            let mut texture = texture;
            card.texture(&panel.place, &mut texture, image);
            let mut own = corners.take().flatten();
            card.corners(&mut own, band);
            panel.badge = texture.map(|texture| (texture, own));
        }
    }

    fn draw(&self, gpu: &Gpu, pass: &mut wgpu::RenderPass<'_>) -> bool {
        let pile = self.open();
        pass.set_pipeline(&gpu.pipeline);
        for panel in pile.shown.iter().filter_map(|terminal| pile.panels.get(terminal)) {
            let [left, top, width, height] = panel.part;
            if width == 0 || height == 0 {
                continue;
            }
            pass.set_scissor_rect(left, top, width, height);
            for (layer, bands) in Layer::ALL.iter().zip(&panel.bands) {
                show(pass, panel.atlas.as_ref(), bands.iter().flatten());
                if *layer == Layer::Background
                    && let Some((texture, corners)) = &panel.badge
                {
                    show(pass, Some(texture), corners.iter());
                }
            }
        }
        true
    }
}

fn show<'a>(pass: &mut wgpu::RenderPass<'_>, texture: Option<&Texture>, bands: impl Iterator<Item = &'a Corners>) {
    let Some(texture) = texture else {
        return;
    };
    pass.set_bind_group(0, &texture.group, &[]);
    for corners in bands {
        pass.set_vertex_buffer(0, corners.buffer.slice(..));
        pass.draw(0..corners.count, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_terminal_goes_to_its_part_of_the_surface() {
        let place = Geometry {
            width: 100.0,
            height: 50.0,
            pixel_ratio: 2.0,
            ..Geometry::default()
        };
        // A surface of 400 x 200 pixels that begins 10 pixels down.
        let (factors, part) = target(&place, (50.0, 25.0), [0.0, 10.0, 400.0, 200.0]);
        assert_eq!(part, [100, 60, 200, 100]);
        // Its top left corner, and then the one right below.
        assert_eq!((factors[2], factors[3]), (-0.5, 0.5));
        assert_eq!(
            (100.0 * factors[0] + factors[2], 50.0 * factors[1] + factors[3]),
            (0.5, -0.5)
        );
        // What lies outside is cut off.
        let (_, part) = target(&place, (150.0, 90.0), [0.0, 10.0, 400.0, 200.0]);
        assert_eq!(part, [300, 190, 100, 20]);
        let (_, part) = target(&place, (900.0, 0.0), [0.0, 0.0, 400.0, 200.0]);
        assert_eq!(part[2], 0);
    }

    #[test]
    fn a_part_of_an_image_has_its_lines() {
        let pixels: Vec<u32> = (0..16).collect();
        let area = Area {
            left: 1,
            top: 2,
            width: 2,
            height: 2,
        };
        assert_eq!(part(&pixels, 4, area), [9, 10, 13, 14]);
    }

    #[test]
    fn a_badge_covers_its_area() {
        let area = Area {
            left: 20,
            top: 4,
            width: 10,
            height: 6,
        };
        let words = picture(area, 2.0);
        let corners: Vec<[f32; 4]> = words
            .chunks(WORDS)
            .map(|corner| [0, 1, 2, 3].map(|index| f32::from_bits(corner[index])))
            .collect();
        assert_eq!(corners[0], [10.0, 2.0, 0.0, 0.0]);
        assert_eq!(corners[4], [15.0, 5.0, 1.0, 1.0]);
        assert_eq!(corners.len(), 6);
    }
}
