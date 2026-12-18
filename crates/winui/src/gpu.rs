// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Draws the terminals with Direct3D into the surface of the window, from what the core built of
//! their frames. Only what changed goes to the graphics card.

use kudari_core::atlas::Area;
use kudari_core::pane::Geometry;
use kudari_core::quads::{Corner, Layer, OWN_COLORS, Quads};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct2D::{ID2D1Bitmap1, ID2D1DeviceContext};
use windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_SHADER_RESOURCE, D3D11_BIND_VERTEX_BUFFER, D3D11_BLEND_DESC,
    D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_ONE, D3D11_BLEND_OP_ADD, D3D11_BOX, D3D11_BUFFER_DESC,
    D3D11_COLOR_WRITE_ENABLE_ALL, D3D11_COMPARISON_NEVER, D3D11_CULL_NONE, D3D11_FILL_SOLID,
    D3D11_FILTER_MIN_MAG_MIP_POINT, D3D11_INPUT_ELEMENT_DESC, D3D11_INPUT_PER_VERTEX_DATA, D3D11_RASTERIZER_DESC,
    D3D11_RENDER_TARGET_BLEND_DESC, D3D11_SAMPLER_DESC, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE_ADDRESS_CLAMP,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_VIEWPORT, ID3D11BlendState, ID3D11Buffer, ID3D11Device,
    ID3D11DeviceContext, ID3D11InputLayout, ID3D11PixelShader, ID3D11RasterizerState, ID3D11RenderTargetView,
    ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R32G32_FLOAT, DXGI_SAMPLE_DESC,
};
use windows::core::{Error, Interface, PCSTR, Result, s};
use windows_canvas::DrawContext;
use windows_text::RenderingParams;

/// The largest side of a texture that every card for Direct3D 11 takes.
pub const MOST: u32 = 16_384;

const STRIDE: u32 = size_of::<Corner>() as u32;

static CORNER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/corner.cso"));
static PIXEL: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/pixel.cso"));

/// What the shaders take for a terminal; the same as `Frame` in `glyph.hlsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
struct Constants {
    place: [f32; 4],
    gamma: [f32; 4],
    contrast: [f32; 4],
}

/// What all terminals share on the graphics card.
pub struct Gpu {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    corner: ID3D11VertexShader,
    pixel: ID3D11PixelShader,
    layout: ID3D11InputLayout,
    blend: ID3D11BlendState,
    raster: ID3D11RasterizerState,
    sampler: ID3D11SamplerState,
    constants: ID3D11Buffer,
    text: RenderingParams,
}

/// Direct3D gives what it made through a place for it, which stays empty only with an error.
fn made<T>(make: impl FnOnce(*mut Option<T>) -> Result<()>) -> Result<T> {
    let mut place = None;
    make(&raw mut place)?;
    place.ok_or_else(Error::empty)
}

impl Gpu {
    pub fn new(context: &DrawContext) -> Result<Self> {
        let device: ID3D11Device = context.device().d3d_device().cast()?;
        let element = |name: PCSTR, format: DXGI_FORMAT, offset: u32| D3D11_INPUT_ELEMENT_DESC {
            SemanticName: name,
            Format: format,
            AlignedByteOffset: offset,
            InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
            ..Default::default()
        };
        // As a `Corner` of the core has its words.
        let elements = [
            element(s!("POSITION"), DXGI_FORMAT_R32G32_FLOAT, 0),
            element(s!("TEXCOORD"), DXGI_FORMAT_R32G32_FLOAT, 8),
            element(s!("COLOR"), DXGI_FORMAT_R8G8B8A8_UNORM, 16),
            element(s!("KIND"), DXGI_FORMAT_R8G8B8A8_UNORM, 20),
        ];
        // The colors have their alpha multiplied in.
        let over = D3D11_RENDER_TARGET_BLEND_DESC {
            BlendEnable: true.into(),
            SrcBlend: D3D11_BLEND_ONE,
            DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOp: D3D11_BLEND_OP_ADD,
            SrcBlendAlpha: D3D11_BLEND_ONE,
            DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
            BlendOpAlpha: D3D11_BLEND_OP_ADD,
            RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
        };
        let blend = D3D11_BLEND_DESC {
            RenderTarget: [over; 8],
            ..Default::default()
        };
        let raster = D3D11_RASTERIZER_DESC {
            FillMode: D3D11_FILL_SOLID,
            CullMode: D3D11_CULL_NONE,
            DepthClipEnable: true.into(),
            ScissorEnable: true.into(),
            ..Default::default()
        };
        let sampler = D3D11_SAMPLER_DESC {
            Filter: D3D11_FILTER_MIN_MAG_MIP_POINT,
            AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
            ComparisonFunc: D3D11_COMPARISON_NEVER,
            ..Default::default()
        };
        let constants = D3D11_BUFFER_DESC {
            ByteWidth: size_of::<Constants>() as u32,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            ..Default::default()
        };
        // SAFETY: the descriptions outlive the calls, and the shaders come with their lengths.
        unsafe {
            Ok(Self {
                context: device.GetImmediateContext()?,
                corner: made(|place| device.CreateVertexShader(CORNER, None, Some(place)))?,
                pixel: made(|place| device.CreatePixelShader(PIXEL, None, Some(place)))?,
                layout: made(|place| device.CreateInputLayout(&elements, CORNER, Some(place)))?,
                blend: made(|place| device.CreateBlendState(&raw const blend, Some(place)))?,
                raster: made(|place| device.CreateRasterizerState(&raw const raster, Some(place)))?,
                sampler: made(|place| device.CreateSamplerState(&raw const sampler, Some(place)))?,
                constants: made(|place| device.CreateBuffer(&raw const constants, None, Some(place)))?,
                text: RenderingParams::system(),
                device,
            })
        }
    }

    /// The settings of Windows for text changed.
    pub fn text_changed(&mut self) {
        self.text = RenderingParams::system();
    }

    /// Begins to draw into the surface of `context`, over what is there.
    pub fn begin<'a>(&'a self, context: &DrawContext) -> Result<Frame<'a>> {
        let drawing = context.as_interface::<ID2D1DeviceContext>();
        // SAFETY: the target is the surface of the canvas, and lives longer than the frame. Direct2D
        // draws what it has before, so that it stays below.
        let (target, width, height) = unsafe {
            drawing.Flush(None, None)?;
            let surface = drawing.GetTarget()?.cast::<ID2D1Bitmap1>()?.GetSurface()?;
            let texture: ID3D11Texture2D = surface.cast()?;
            let mut sides = D3D11_TEXTURE2D_DESC::default();
            texture.GetDesc(&raw mut sides);
            let target: ID3D11RenderTargetView =
                made(|place| self.device.CreateRenderTargetView(&texture, None, Some(place)))?;
            (target, sides.Width, sides.Height)
        };
        let viewport = D3D11_VIEWPORT {
            Width: width as f32,
            Height: height as f32,
            MaxDepth: 1.0,
            ..Default::default()
        };
        // SAFETY: what the context gets is held by it, or copied. All of it is set, as Direct2D
        // draws with the same context.
        unsafe {
            let context = &self.context;
            context.OMSetRenderTargets(Some(&[Some(target)]), None);
            context.OMSetBlendState(&self.blend, None, u32::MAX);
            context.OMSetDepthStencilState(None, 0);
            context.RSSetState(&self.raster);
            context.RSSetViewports(Some(&[viewport]));
            context.IASetInputLayout(&self.layout);
            context.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.VSSetShader(&self.corner, None);
            context.VSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            context.GSSetShader(None, None);
            context.HSSetShader(None, None);
            context.DSSetShader(None, None);
            context.PSSetShader(&self.pixel, None);
            context.PSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            context.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
        }
        Ok(Frame {
            gpu: self,
            width: width as f32,
            height: height as f32,
        })
    }

    fn buffer(&self, words: &[u32]) -> Result<ID3D11Buffer> {
        let sizes = D3D11_BUFFER_DESC {
            ByteWidth: size_of_val(words) as u32,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_VERTEX_BUFFER.0 as u32,
            ..Default::default()
        };
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: words.as_ptr().cast(),
            ..Default::default()
        };
        // SAFETY: the card copies the words, as many as the size tells, before the call returns.
        unsafe {
            made(|place| {
                self.device
                    .CreateBuffer(&raw const sizes, Some(&raw const data), Some(place))
            })
        }
    }
}

/// A frame of the window. It takes the surface away from Direct3D in the end: the canvas makes the
/// surface anew with another size, and nothing may hold it then.
pub struct Frame<'a> {
    gpu: &'a Gpu,
    width: f32,
    height: f32,
}

impl Drop for Frame<'_> {
    fn drop(&mut self) {
        // SAFETY: the context lives as long as the `Gpu`.
        unsafe { self.gpu.context.OMSetRenderTargets(None, None) };
    }
}

impl Frame<'_> {
    /// Draws a terminal with its corner at `corner`, in pixels of the interface.
    pub fn draw(&self, buffers: &Buffers, place: &Geometry, corner: (f64, f64)) {
        let ratio = place.pixel_ratio;
        // On a whole pixel of the screen, as the glyphs were drawn for.
        let (left, top) = ((corner.0 * ratio).round() as f32, (corner.1 * ratio).round() as f32);
        let ratio = ratio as f32;
        let constants = Constants {
            place: [
                2.0 * ratio / self.width,
                -2.0 * ratio / self.height,
                2.0 * left / self.width - 1.0,
                1.0 - 2.0 * top / self.height,
            ],
            gamma: self.gpu.text.gamma_ratios(),
            contrast: [self.gpu.text.grayscale_enhanced_contrast, 0.0, 0.0, 0.0],
        };
        let part = RECT {
            left: left as i32,
            top: top as i32,
            right: (left + (place.width as f32 * ratio).round()) as i32,
            bottom: (top + (place.height as f32 * ratio).round()) as i32,
        };
        // SAFETY: the constants have the size of their buffer, and are copied.
        unsafe {
            let context = &self.gpu.context;
            context.UpdateSubresource(&self.gpu.constants, 0, None, (&raw const constants).cast(), 0, 0);
            context.RSSetScissorRects(Some(&[part]));
        }
        for (layer, bands) in Layer::ALL.iter().zip(&buffers.bands) {
            if let Some(atlas) = &buffers.atlas {
                self.show(atlas, bands);
            }
            if *layer == Layer::Background
                && let Some((badge, band)) = &buffers.badge
            {
                self.show(badge, std::slice::from_ref(band));
            }
        }
    }

    fn show(&self, image: &Image, bands: &[Band]) {
        // SAFETY: the buffers hold as many corners as drawn, and the pointers are to local
        // variables that outlive the calls.
        unsafe {
            let context = &self.gpu.context;
            context.PSSetShaderResources(0, Some(&[Some(image.view.clone())]));
            for band in bands {
                if band.buffer.is_none() {
                    continue;
                }
                let (stride, offset) = (STRIDE, 0);
                context.IASetVertexBuffers(
                    0,
                    1,
                    Some(&raw const band.buffer),
                    Some(&raw const stride),
                    Some(&raw const offset),
                );
                context.Draw((band.words.len() / 6) as u32, 0);
            }
        }
    }
}

/// An image on the graphics card.
struct Image {
    width: u32,
    height: u32,
    texture: ID3D11Texture2D,
    view: ID3D11ShaderResourceView,
}

impl Image {
    fn new(gpu: &Gpu, width: u32, height: u32) -> Result<Self> {
        let sizes = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            ..Default::default()
        };
        // SAFETY: the description outlives the call.
        unsafe {
            let texture = made(|place| gpu.device.CreateTexture2D(&raw const sizes, None, Some(place)))?;
            let view = made(|place| gpu.device.CreateShaderResourceView(&texture, None, Some(place)))?;
            Ok(Self {
                width,
                height,
                texture,
                view,
            })
        }
    }

    /// Takes `area` of `pixels`, which are all of the image.
    fn take(&self, gpu: &Gpu, pixels: &[u32], area: Area) {
        let place = D3D11_BOX {
            left: area.left,
            top: area.top,
            front: 0,
            right: area.left + area.width,
            bottom: area.top + area.height,
            back: 1,
        };
        let inside = place.right <= self.width && place.bottom <= self.height;
        let all = self.width as usize * self.height as usize;
        let Some(part) = pixels
            .get((area.top * self.width + area.left) as usize..)
            .filter(|_| inside && !area.is_empty() && pixels.len() == all)
        else {
            return;
        };
        // SAFETY: the box is inside the texture, and its lines are inside `pixels`.
        unsafe {
            gpu.context.UpdateSubresource(
                &self.texture,
                0,
                Some(&raw const place),
                part.as_ptr().cast(),
                self.width * 4,
                0,
            );
        }
    }
}

/// Some lines of a layer.
#[derive(Default)]
struct Band {
    words: Vec<u32>,
    buffer: Option<ID3D11Buffer>,
}

/// What a terminal has on the graphics card.
#[derive(Default)]
pub struct Buffers {
    bands: [Vec<Band>; 4],
    atlas: Option<Image>,
    badge: Option<(Image, Band)>,
}

impl Buffers {
    /// Takes over what the frame in `quads` changed. `whole` tells whether all of it was drawn.
    pub fn take(&mut self, gpu: &Gpu, quads: &mut Quads, whole: bool, ratio: f64) -> Result<()> {
        for (layer, bands) in Layer::ALL.into_iter().zip(&mut self.bands) {
            bands.resize_with(quads.bands(layer), Band::default);
            for (number, band) in bands.iter_mut().enumerate() {
                let Some(room) = quads.room(layer, number, band.words.len() / 6) else {
                    continue;
                };
                let anew = room * 6 != band.words.len();
                if anew {
                    band.words.clear();
                    band.words.resize(room * 6, 0);
                }
                quads.write(layer, number, &mut band.words, anew);
                match &band.buffer {
                    _ if room == 0 => band.buffer = None,
                    Some(buffer) if !anew => {
                        // SAFETY: the buffer was made for as many words, which are copied.
                        unsafe {
                            gpu.context
                                .UpdateSubresource(buffer, 0, None, band.words.as_ptr().cast(), 0, 0);
                        }
                    }
                    _ => band.buffer = Some(gpu.buffer(&band.words)?),
                }
            }
        }
        let fresh = quads.atlas_mut().take_fresh();
        let atlas = quads.atlas();
        let side = atlas.side();
        match &self.atlas {
            Some(image) if image.width == side => {
                if let Some(fresh) = fresh {
                    image.take(gpu, atlas.pixels(), fresh);
                }
            }
            _ => {
                let image = Image::new(gpu, side, side)?;
                image.take(gpu, atlas.pixels(), atlas.all());
                self.atlas = Some(image);
            }
        }
        if whole {
            self.take_badge(gpu, quads, ratio)?;
        }
        Ok(())
    }

    fn take_badge(&mut self, gpu: &Gpu, quads: &mut Quads, ratio: f64) -> Result<()> {
        let area = quads.badge_area();
        if area.is_empty() {
            self.badge = None;
        }
        let Some(pixels) = quads.take_badge() else {
            return Ok(());
        };
        let image = Image::new(gpu, area.width, area.height)?;
        let all = Area {
            left: 0,
            top: 0,
            ..area
        };
        image.take(gpu, &pixels, all);
        let side = |at: u32| (f64::from(at) / ratio) as f32;
        let (left, right) = (side(area.left), side(area.left + area.width));
        let (top, bottom) = (side(area.top), side(area.top + area.height));
        let corner = |x: f32, y: f32, u: f32, v: f32| {
            let kind = u32::from_ne_bytes([OWN_COLORS, 0, 0, 0]);
            [x.to_bits(), y.to_bits(), u.to_bits(), v.to_bits(), u32::MAX, kind]
        };
        let corners = [
            corner(left, top, 0.0, 0.0),
            corner(right, top, 1.0, 0.0),
            corner(left, bottom, 0.0, 1.0),
            corner(right, top, 1.0, 0.0),
            corner(right, bottom, 1.0, 1.0),
            corner(left, bottom, 0.0, 1.0),
        ];
        let words = corners.concat();
        let buffer = Some(gpu.buffer(&words)?);
        self.badge = Some((image, Band { words, buffer }));
        Ok(())
    }
}
