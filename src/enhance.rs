//! Small programs for the graphics card that a captured picture goes through:
//! sharpening, and turning HDR into ordinary colours. And one for the player,
//! that makes pictures smaller.

use windows::core::{s, PCSTR};
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCompile, D3DCOMPILE_OPTIMIZATION_LEVEL3};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Buffer, ID3D11ComputeShader, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, ID3D11UnorderedAccessView,
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BIND_UNORDERED_ACCESS,
    D3D11_BUFFER_DESC, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_IMMUTABLE,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC};

/// What all programs get: the size of the picture they make and one number.
const HEAD: &str = r#"
cbuffer Params : register(b0) { uint2 Size; float Amount; float Unused; };
Texture2D<float4> Src : register(t0);
RWTexture2D<unorm float4> Dst : register(u0);
"#;

/// Contrast adaptive sharpening: edges that are sharp already are left alone.
const SHARPEN: &str = r#"
float luma(float3 c) { return dot(c, float3(0.2126f, 0.7152f, 0.0722f)); }

float3 at(int2 p) { return Src.Load(int3(clamp(p, int2(0, 0), int2(Size) - 1), 0)).rgb; }

[numthreads(16, 16, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    if (id.x >= Size.x || id.y >= Size.y) return;
    int2 p = int2(id.xy);
    float4 here = Src.Load(int3(p, 0));
    float3 n = at(p + int2(0, -1)), s = at(p + int2(0, 1)), w = at(p + int2(-1, 0)), e = at(p + int2(1, 0));
    float lc = luma(here.rgb), ln = luma(n), ls = luma(s), lw = luma(w), le = luma(e);
    float darkest = min(lc, min(min(ln, ls), min(lw, le)));
    float brightest = max(lc, max(max(ln, ls), max(lw, le)));
    float amp = sqrt(saturate(min(darkest, 1.0f - brightest) / max(brightest, 1e-5f)));
    float weight = amp * -1.0f / lerp(8.0f, 5.0f, saturate(Amount));
    float3 sharp = saturate((here.rgb + (n + s + w + e) * weight) / (1.0f + 4.0f * weight));
    Dst[id.xy] = float4(sharp, here.a);
}
"#;

/// Linear HDR light (1.0 = 80 nits) to sRGB, with the bright end rolled off as
/// film does (ACES). `Amount` brings ordinary white to where it belongs.
const TONE_MAP: &str = r#"
float3 film(float3 x) { return saturate((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14)); }

float3 to_srgb(float3 c)
{
    c = saturate(c);
    return c <= 0.0031308 ? c * 12.92 : 1.055 * pow(c, 1.0 / 2.4) - 0.055;
}

[numthreads(16, 16, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    if (id.x >= Size.x || id.y >= Size.y) return;
    float3 light = max(Src.Load(int3(id.xy, 0)).rgb, 0.0);
    Dst[id.xy] = float4(to_srgb(film(light * Amount * 0.92)), 1.0);
}
"#;

/// A smaller picture, neither soft nor sharpened (bicubic over every pixel that
/// counts). The video processor shrinks brightness and colour apart from
/// each other, which gives thin lines the wrong colour.
const SHRINK: &str = r#"
float weight(float x)
{
    x = abs(x);
    if (x < 1.0) return (1.25 * x - 2.25) * x * x + 1.0;
    return x < 2.0 ? ((-0.75 * x + 3.75) * x - 6.0) * x + 3.0 : 0.0;
}

[numthreads(16, 16, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    if (id.x >= Size.x || id.y >= Size.y) return;
    uint2 from;
    Src.GetDimensions(from.x, from.y);
    float2 step = float2(from) / float2(Size);
    float2 wide = max(step, 1.0);
    float2 mid = (float2(id.xy) + 0.5) * step - 0.5;
    int2 a = int2(ceil(mid - 2.0 * wide)), b = int2(floor(mid + 2.0 * wide));
    float3 sum = 0.0;
    float all = 0.0;
    for (int y = a.y; y <= b.y; y++)
    {
        float wy = weight((y - mid.y) / wide.y);
        for (int x = a.x; x <= b.x; x++)
        {
            float w = wy * weight((x - mid.x) / wide.x);
            sum += w * Src.Load(int3(clamp(int2(x, y), int2(0, 0), int2(from) - 1), 0)).rgb;
            all += w;
        }
    }
    Dst[id.xy] = float4(saturate(sum / all), 1.0);
}
"#;

#[repr(C)]
struct Params {
    size: [u32; 2],
    amount: f32,
    unused: f32,
}

/// One of the programs, ready for pictures of one size.
pub struct GpuEffect {
    size: (u32, u32),
    program: ID3D11ComputeShader,
    params: ID3D11Buffer,
    out: ID3D11Texture2D,
    out_view: ID3D11UnorderedAccessView,
}

impl GpuEffect {
    /// `strength` from 0 to 1; `None` at 0, when there is nothing to do.
    pub fn sharpen(device: &ID3D11Device, size: (u32, u32), strength: f32) -> Option<Self> {
        if strength > 0.0 { Self::new(device, SHARPEN, size, strength, DXGI_FORMAT_B8G8R8A8_UNORM) } else { None }
    }

    pub fn tone_map(device: &ID3D11Device, size: (u32, u32)) -> Option<Self> {
        // Ordinary white is 200 nits.
        Self::new(device, TONE_MAP, size, 1.0 / 2.5, DXGI_FORMAT_B8G8R8A8_UNORM)
    }

    /// Takes pictures of any size and makes them this large, as R8G8B8A8.
    pub fn shrink(device: &ID3D11Device, to: (u32, u32)) -> Option<Self> {
        Self::new(device, SHRINK, to, 0.0, DXGI_FORMAT_R8G8B8A8_UNORM)
    }

    fn new(device: &ID3D11Device, code: &str, size: (u32, u32), amount: f32, format: DXGI_FORMAT) -> Option<Self> {
        if size.0 < 2 || size.1 < 2 {
            return None;
        }
        let params = Params { size: [size.0, size.1], amount, unused: 0.0 };
        // SAFETY: COM calls with checked results; `params` is copied.
        unsafe {
            let mut program = None;
            device.CreateComputeShader(&compile(code)?, None, Some(&mut program)).ok()?;

            let what = D3D11_BUFFER_DESC {
                ByteWidth: std::mem::size_of::<Params>() as u32,
                Usage: D3D11_USAGE_IMMUTABLE,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                ..Default::default()
            };
            let data = D3D11_SUBRESOURCE_DATA { pSysMem: std::ptr::from_ref(&params).cast(), ..Default::default() };
            let mut buffer = None;
            device.CreateBuffer(&what, Some(&data), Some(&mut buffer)).ok()?;

            let uses = D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_UNORDERED_ACCESS.0 | D3D11_BIND_RENDER_TARGET.0;
            let what = D3D11_TEXTURE2D_DESC {
                Width: size.0,
                Height: size.1,
                MipLevels: 1,
                ArraySize: 1,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: uses as u32,
                ..Default::default()
            };
            let (mut out, mut view) = (None, None);
            device.CreateTexture2D(&what, None, Some(&mut out)).ok()?;
            let out: ID3D11Texture2D = out?;
            device.CreateUnorderedAccessView(&out, None, Some(&mut view)).ok()?;
            Some(Self { size, program: program?, params: buffer?, out, out_view: view? })
        }
    }

    /// The size of the pictures it makes.
    pub fn dimensions(&self) -> (u32, u32) {
        self.size
    }

    /// The picture after the program; the same one if it cannot be read.
    pub fn apply<'a>(&'a self, context: &ID3D11DeviceContext, src: &'a ID3D11Texture2D) -> &'a ID3D11Texture2D {
        // SAFETY: plain calls; everything bound is let go again at the end.
        unsafe {
            let mut view = None;
            let readable =
                context.GetDevice().is_ok_and(|device| device.CreateShaderResourceView(src, None, Some(&mut view)).is_ok());
            if !readable || view.is_none() {
                return src;
            }
            context.CSSetShader(&self.program, None);
            context.CSSetShaderResources(0, Some(&[view]));
            context.CSSetUnorderedAccessViews(0, 1, Some(&Some(self.out_view.clone())), None);
            context.CSSetConstantBuffers(0, Some(&[Some(self.params.clone())]));
            context.Dispatch(self.size.0.div_ceil(16), self.size.1.div_ceil(16), 1);
            context.CSSetShaderResources(0, Some(&[None]));
            context.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
        }
        &self.out
    }
}

fn compile(code: &str) -> Option<Vec<u8>> {
    let code = [HEAD, code].concat();
    let (mut made, mut errors) = (None, None);
    // SAFETY: the code is as long as said; the result is copied.
    unsafe {
        let compiled = D3DCompile(
            code.as_ptr().cast(),
            code.len(),
            PCSTR::null(),
            None,
            None,
            s!("main"),
            s!("cs_5_0"),
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut made,
            Some(&mut errors),
        );
        if let Err(e) = compiled {
            crate::log::warn_once("capture", &format!("picture effect not available: {e}"));
            return None;
        }
        let made = made?;
        Some(std::slice::from_raw_parts(made.GetBufferPointer().cast::<u8>(), made.GetBufferSize()).to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_programs_compile() {
        assert!(compile(SHARPEN).is_some());
        assert!(compile(TONE_MAP).is_some());
        assert!(compile(SHRINK).is_some());
    }
}
