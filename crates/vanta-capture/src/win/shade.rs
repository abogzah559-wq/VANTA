//! What the video processor does not do, or not well (`05` C2): making a
//! picture smaller with the numbers of [`crate::resize`], and the light of
//! an HDR screen ([`crate::light`]). Small programs for the graphics card,
//! each drawing one picture into another, compiled when first needed.

use super::{fail, texture};
use crate::light::{between, Light, Roll, BT2020, BT709};
use crate::resize::Taps;
use crate::source::Area;
use std::cell::OnceCell;
use windows::core::{s, Result, PCSTR};
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCompile, D3DCOMPILE_OPTIMIZATION_LEVEL3};
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;

const SOURCE: &str = "
Texture2D<float4> picture : register(t0);
Buffer<float> shares : register(t1);
cbuffer Place : register(b0) {
    int2 from; int2 size;   // the part of the picture meant
    int2 at;                // where it is drawn
    int each;               // old pixels for each new one
    int coded;              // an ordinary picture, not light
};
cbuffer Light : register(b1) {
    float4 wide[3];         // BT.709 to BT.2020
    float4 narrow[3];       // and back
    float unit; float white;
    float peak; float knee; float top; float3 spare;
};

float4 corner(uint i : SV_VertexID) : SV_Position {
    return float4(i == 2 ? 3 : -1, i == 1 ? 3 : -1, 0, 1);
}

int2 place(float4 pos) { return int2(pos.xy) - at; }

float3 pixel(int2 p) {
    return picture.Load(int3(from + clamp(p, 0, size - 1), 0)).rgb;
}

float4 across(float4 pos : SV_Position) : SV_Target {
    int2 p = place(pos);
    int row = p.x * (each + 1);
    int first = (int)shares[row];
    float3 sum = 0;
    [loop] for (int i = 0; i < each; i++)
        sum += pixel(int2(first + i, p.y)) * shares[row + 1 + i];
    return float4(sum, 1);
}

float4 down(float4 pos : SV_Position) : SV_Target {
    int2 p = place(pos);
    int row = p.y * (each + 1);
    int first = (int)shares[row];
    float3 sum = 0;
    [loop] for (int i = 0; i < each; i++)
        sum += pixel(int2(p.x, first + i)) * shares[row + 1 + i];
    return float4(sum, 1);
}

static const float M1 = 2610.0 / 16384.0;
static const float M2 = 2523.0 / 4096.0 * 128.0;
static const float C1 = 3424.0 / 4096.0;
static const float C2 = 2413.0 / 4096.0 * 32.0;
static const float C3 = 2392.0 / 4096.0 * 32.0;

float3 pq(float3 nits) {
    float3 y = pow(saturate(nits / 10000.0), M1);
    return pow((C1 + C2 * y) / (1 + C3 * y), M2);
}

float nits(float code) {
    float e = pow(saturate(code), 1 / M2);
    return pow(max(e - C1, 0) / (C2 - C3 * e), 1 / M1) * 10000.0;
}

float3 turn(float4 m[3], float3 c) {
    return float3(dot(m[0].xyz, c), dot(m[1].xyz, c), dot(m[2].xyz, c));
}

// The light of a pixel, nits, in BT.2020's colours.
float3 light(int2 p) {
    float3 c = pixel(p);
    if (coded)
        c = c <= 0.04045 ? c / 12.92 : pow(abs(c + 0.055) / 1.055, 2.4);
    return max(turn(wide, c * unit), 0);
}

float4 plain(float4 pos : SV_Position) : SV_Target {
    float3 c = light(place(pos));
    float most = max(c.r, max(c.g, c.b));
    float e = min(pq(most.xxx).x / peak, 1);
    if (e > knee) {
        float t = (e - knee) / (1 - knee);
        float t2 = t * t, t3 = t2 * t;
        e = (2 * t3 - 3 * t2 + 1) * knee + (t3 - 2 * t2 + t) * (1 - knee)
            + (3 * t2 - 2 * t3) * top;
        c *= nits(e * peak) / most;
    }
    c = saturate(turn(narrow, c) / white);
    return float4(c <= 0.0031308 ? c * 12.92 : 1.055 * pow(abs(c), 1 / 2.4) - 0.055, 1);
}

float4 deep(float4 pos : SV_Position) : SV_Target {
    return float4(pq(light(place(pos))), 1);
}

static const float3 LUMA = float3(0.2627, 0.6780, 0.0593);

// Ten bits, at the top of sixteen.
float2 ten(float2 code) { return floor(code + 0.5) * 64 / 65535; }

float4 luma(float4 pos : SV_Position) : SV_Target {
    float y = dot(pixel(place(pos)), LUMA);
    return ten(64 + 876 * y).xxxx;
}

// Between two lines, and on the first of two columns.
float3 four(int2 p) {
    float3 c = 0;
    [unroll] for (int y = 0; y < 2; y++)
        c += pixel(p + int2(-1, y)) + 2 * pixel(p + int2(0, y)) + pixel(p + int2(1, y));
    return c / 8;
}

float4 chroma(float4 pos : SV_Position) : SV_Target {
    float3 c = four(place(pos) * 2);
    float l = dot(c, LUMA);
    return ten(512 + 896 * float2((c.b - l) / 1.8814, (c.r - l) / 1.4746)).xyxy;
}

// An ordinary video's: BT.709, eight bits.
static const float3 LUMA_709 = float3(0.2126, 0.7152, 0.0722);

float4 luma_eight(float4 pos : SV_Position) : SV_Target {
    float y = dot(pixel(place(pos)), LUMA_709);
    return ((16 + 219 * y) / 255).xxxx;
}

float4 chroma_eight(float4 pos : SV_Position) : SV_Target {
    float3 c = four(place(pos) * 2);
    float l = dot(c, LUMA_709);
    return ((128 + 224 * float2((c.b - l) / 1.8556, (c.r - l) / 1.5748)) / 255).xyxy;
}
";

/// The programs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pass {
    /// Another width, and another height.
    Across,
    Down,
    /// An HDR screen's light as an ordinary picture, and as an HDR video's.
    Plain,
    Deep,
    /// An HDR video's two halves.
    Luma,
    Chroma,
    /// An ordinary video's, where no video processor makes them.
    LumaEight,
    ChromaEight,
}

const PASSES: usize = 8;

impl Pass {
    fn entry(self) -> PCSTR {
        match self {
            Self::Across => s!("across"),
            Self::Down => s!("down"),
            Self::Plain => s!("plain"),
            Self::Deep => s!("deep"),
            Self::Luma => s!("luma"),
            Self::Chroma => s!("chroma"),
            Self::LumaEight => s!("luma_eight"),
            Self::ChromaEight => s!("chroma_eight"),
        }
    }
}

/// A picture that is drawn into and then read.
pub struct Canvas {
    pub size: (u32, u32),
    pub format: DXGI_FORMAT,
    pub texture: ID3D11Texture2D,
    pub view: ID3D11ShaderResourceView,
    target: ID3D11RenderTargetView,
}

impl Canvas {
    pub fn new(device: &ID3D11Device, size: (u32, u32), format: DXGI_FORMAT) -> Result<Self> {
        let bind = D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0;
        let texture = texture(device, size.0, size.1, format, bind as u32)?;
        let mut view = None;
        // SAFETY: a live texture made for it, a valid out pointer.
        unsafe { device.CreateShaderResourceView(&texture, None, Some(&mut view))? };
        Ok(Self {
            size,
            format,
            target: target(device, &texture, format)?,
            texture,
            view: view.ok_or_else(|| fail("no view"))?,
        })
    }
}

/// A texture, or one plane of it by the plane's format, to draw into.
pub fn target(
    device: &ID3D11Device,
    texture: &ID3D11Texture2D,
    format: DXGI_FORMAT,
) -> Result<ID3D11RenderTargetView> {
    let desc = D3D11_RENDER_TARGET_VIEW_DESC {
        Format: format,
        ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D,
        Anonymous: D3D11_RENDER_TARGET_VIEW_DESC_0 {
            Texture2D: D3D11_TEX2D_RTV { MipSlice: 0 },
        },
    };
    let mut t = None;
    // SAFETY: a live texture and a valid description and out pointer.
    unsafe { device.CreateRenderTargetView(texture, Some(&desc), Some(&mut t))? };
    t.ok_or_else(|| fail("no target"))
}

/// What each new pixel of a line takes, where the graphics card reads it.
pub struct Shares {
    pub from: u32,
    pub to: u32,
    each: usize,
    view: ID3D11ShaderResourceView,
}

impl Shares {
    pub fn new(device: &ID3D11Device, from: u32, to: u32) -> Result<Self> {
        let taps = Taps::new(from, to);
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: (taps.rows.len() * 4) as u32,
            Usage: D3D11_USAGE_IMMUTABLE,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            ..Default::default()
        };
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: taps.rows.as_ptr().cast(),
            ..Default::default()
        };
        let what = D3D11_SHADER_RESOURCE_VIEW_DESC {
            Format: DXGI_FORMAT_R32_FLOAT,
            ViewDimension: D3D_SRV_DIMENSION_BUFFER,
            Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                Buffer: D3D11_BUFFER_SRV {
                    Anonymous1: D3D11_BUFFER_SRV_0 { FirstElement: 0 },
                    Anonymous2: D3D11_BUFFER_SRV_1 {
                        NumElements: taps.rows.len() as u32,
                    },
                },
            },
        };
        let (mut buffer, mut view) = (None, None);
        // SAFETY: the numbers live through the call that copies them; valid
        // descriptions and out pointers.
        unsafe {
            device.CreateBuffer(&desc, Some(&data), Some(&mut buffer))?;
            let buffer = buffer.ok_or_else(|| fail("no buffer"))?;
            device.CreateShaderResourceView(&buffer, Some(&what), Some(&mut view))?;
        }
        Ok(Self {
            from,
            to,
            each: taps.each,
            view: view.ok_or_else(|| fail("no view"))?,
        })
    }
}

/// `Place` in the programs.
#[repr(C)]
struct Place {
    from: [i32; 2],
    size: [i32; 2],
    at: [i32; 2],
    each: i32,
    coded: i32,
}

/// What is drawn: the part of a picture, and whether its numbers are those
/// of an ordinary picture (else light).
#[derive(Clone, Copy)]
pub struct From<'a> {
    pub view: &'a ID3D11ShaderResourceView,
    pub area: Area,
    pub coded: bool,
}

pub struct Shades {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    corner: ID3D11VertexShader,
    passes: [OnceCell<ID3D11PixelShader>; PASSES],
    place: ID3D11Buffer,
    light: ID3D11Buffer,
    /// What `light` says now.
    told: Option<Light>,
}

/// A program for the graphics card.
pub(super) fn compiled(source: &str, entry: PCSTR, kind: PCSTR) -> Result<Vec<u8>> {
    let (mut code, mut errors) = (None, None);
    // SAFETY: the source is passed with its length; valid out pointers; the
    // code is copied while its blob lives.
    unsafe {
        let done = D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            PCSTR::null(),
            None,
            None,
            entry,
            kind,
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut code,
            Some(&mut errors),
        );
        let bytes = |b: ID3DBlob| {
            let from = b.GetBufferPointer().cast::<u8>();
            std::slice::from_raw_parts(from, b.GetBufferSize()).to_vec()
        };
        done.map_err(|e| match errors.map(bytes) {
            Some(why) => fail(String::from_utf8_lossy(&why).trim_end_matches(['\n', '\0'])),
            None => e,
        })?;
        code.map(bytes).ok_or_else(|| fail("no shader"))
    }
}

pub(super) fn constants(device: &ID3D11Device, bytes: usize) -> Result<ID3D11Buffer> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: bytes as u32,
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
        ..Default::default()
    };
    let mut b = None;
    // SAFETY: a valid description and out pointer.
    unsafe { device.CreateBuffer(&desc, None, Some(&mut b))? };
    b.ok_or_else(|| fail("no buffer"))
}

/// The numbers of `Light` in the programs.
fn numbers(light: &Light) -> [f32; 32] {
    let mut n = [0.0; 32];
    for (i, m) in [between(&BT709, &BT2020), between(&BT2020, &BT709)]
        .iter()
        .enumerate()
    {
        for (r, row) in m.iter().enumerate() {
            for (c, v) in row.iter().enumerate() {
                n[i * 12 + r * 4 + c] = *v as f32;
            }
        }
    }
    let roll = Roll::new(light.peak, light.white);
    for (i, v) in [light.unit, light.white, roll.peak, roll.knee, roll.top]
        .into_iter()
        .enumerate()
    {
        n[24 + i] = v as f32;
    }
    n
}

impl Shades {
    pub fn new(device: &ID3D11Device, ctx: &ID3D11DeviceContext) -> Result<Self> {
        let mut corner = None;
        let code = compiled(SOURCE, s!("corner"), s!("vs_5_0"))?;
        // SAFETY: compiled code and a valid out pointer.
        unsafe { device.CreateVertexShader(&code, None, Some(&mut corner))? };
        Ok(Self {
            corner: corner.ok_or_else(|| fail("no shader"))?,
            passes: Default::default(),
            place: constants(device, size_of::<Place>())?,
            light: constants(device, 32 * 4)?,
            told: None,
            device: device.clone(),
            ctx: ctx.clone(),
        })
    }

    fn pass(&self, pass: Pass) -> Result<&ID3D11PixelShader> {
        let slot = &self.passes[pass as usize];
        if let Some(p) = slot.get() {
            return Ok(p);
        }
        let code = compiled(SOURCE, pass.entry(), s!("ps_5_0"))?;
        let mut p = None;
        // SAFETY: compiled code and a valid out pointer.
        unsafe { self.device.CreatePixelShader(&code, None, Some(&mut p))? };
        let p = p.ok_or_else(|| fail("no shader"))?;
        Ok(slot.get_or_init(|| p))
    }

    /// The light the pictures from now on are in.
    pub fn lit(&mut self, light: &Light) {
        if self.told != Some(*light) {
            let n = numbers(light);
            // SAFETY: as many bytes as the buffer has.
            unsafe {
                self.ctx
                    .UpdateSubresource(&self.light, 0, None, n.as_ptr().cast(), 0, 0);
            }
            self.told = Some(*light);
        }
    }

    /// Draws `from` at `to` of the target.
    pub fn draw(
        &self,
        pass: Pass,
        from: From,
        shares: Option<&Shares>,
        target: &ID3D11RenderTargetView,
        to: Area,
    ) -> Result<()> {
        let shader = self.pass(pass)?;
        let place = Place {
            from: [from.area.x, from.area.y],
            size: [from.area.w as i32, from.area.h as i32],
            at: [to.x, to.y],
            each: shares.map_or(0, |s| s.each as i32),
            coded: from.coded.into(),
        };
        let view = D3D11_VIEWPORT {
            TopLeftX: to.x as f32,
            TopLeftY: to.y as f32,
            Width: to.w as f32,
            Height: to.h as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        let c = &self.ctx;
        // SAFETY: resources of one device; what is bound is unbound before
        // the picture goes back to Windows and the target is read.
        unsafe {
            c.UpdateSubresource(
                &self.place,
                0,
                None,
                std::ptr::from_ref(&place).cast(),
                0,
                0,
            );
            c.IASetInputLayout(None);
            c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            c.VSSetShader(&self.corner, None);
            c.PSSetShader(shader, None);
            c.PSSetConstantBuffers(
                0,
                Some(&[Some(self.place.clone()), Some(self.light.clone())]),
            );
            c.PSSetShaderResources(
                0,
                Some(&[Some(from.view.clone()), shares.map(|s| s.view.clone())]),
            );
            c.RSSetViewports(Some(&[view]));
            c.OMSetRenderTargets(Some(&[Some(target.clone())]), None);
            c.Draw(3, 0);
            c.OMSetRenderTargets(Some(&[None]), None);
            c.PSSetShaderResources(0, Some(&[None, None]));
        }
        Ok(())
    }

    /// Draws the whole of a canvas.
    pub fn onto(&self, pass: Pass, from: From, shares: Option<&Shares>, to: &Canvas) -> Result<()> {
        let whole = Area::whole(to.size.0, to.size.1);
        self.draw(pass, from, shares, &to.target, whole)
    }

    pub fn clear(&self, target: &ID3D11RenderTargetView, colour: [f32; 4]) {
        // SAFETY: a live target.
        unsafe { self.ctx.ClearRenderTargetView(target, &colour) };
    }
}
