//! Direct2D on a flip-model swapchain. Everything is drawn on the UI thread.

use crate::geom::*;
use std::cell::{Cell, RefCell};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
use windows::core::*;
use windows_numerics::{Matrix3x2, Vector2};

const FORMAT: DXGI_FORMAT = DXGI_FORMAT_B8G8R8A8_UNORM;

fn v2(x: f32, y: f32) -> Vector2 {
    Vector2 { x, y }
}

pub struct Gfx {
    pub dw: IDWriteFactory3,
    d2d: ID2D1Factory1,
    pub dc: ID2D1DeviceContext,
    brush: ID2D1SolidColorBrush,
    round: ID2D1StrokeStyle,
    d3d: ID3D11Device,
    swap: Option<IDXGISwapChain2>,
    target: Option<ID2D1Bitmap1>,
    pub waitable: HANDLE,
    pub scale: f32,
    /// In physical pixels.
    pub px: (u32, u32),
    clips: Cell<u32>,
    /// Bumped whenever device resources had to be recreated.
    pub generation: u32,
}

/// The slowest step of starting up. Does not need a window, so it can begin first.
pub fn device() -> Result<ID3D11Device> {
    let mut d = None;
    let mut last = Err(E_FAIL.into());
    for kind in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
        // SAFETY: plain creation call with valid out pointers.
        last = unsafe { D3D11CreateDevice(None, kind, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_SINGLETHREADED, None, D3D11_SDK_VERSION, Some(&mut d), None, None) };
        if last.is_ok() {
            break;
        }
    }
    last?;
    d.ok_or_else(|| E_FAIL.into())
}

pub fn dwrite() -> Result<IDWriteFactory3> {
    unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }
}

impl Gfx {
    /// With no window, drawing goes to an offscreen bitmap that `save_png` can write out.
    pub fn new(hwnd: Option<HWND>, dw: IDWriteFactory3, px: (u32, u32), scale: f32) -> Result<Gfx> {
        Gfx::with_device(device()?, hwnd, dw, px, scale)
    }

    pub fn with_device(d3d: ID3D11Device, hwnd: Option<HWND>, dw: IDWriteFactory3, px: (u32, u32), scale: f32) -> Result<Gfx> {
        unsafe {
            let d2d: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dxgi: IDXGIDevice1 = d3d.cast()?;
            let dc = d2d.CreateDevice(&dxgi)?.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let brush = dc.CreateSolidColorBrush(&rgb(0).f(), None)?;
            let round =
                d2d.CreateStrokeStyle(&D2D1_STROKE_STYLE_PROPERTIES1 { startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, lineJoin: D2D1_LINE_JOIN_ROUND, ..Default::default() }, None)?;
            let mut g =
                Gfx { dw, d2d, dc, brush, round: round.cast()?, d3d, swap: None, target: None, waitable: HANDLE::default(), scale, px: (px.0.max(1), px.1.max(1)), clips: Cell::new(0), generation: 0 };
            if let Some(h) = hwnd {
                g.make_swapchain(h, &dxgi)?;
            }
            g.make_target()?;
            Ok(g)
        }
    }

    unsafe fn make_swapchain(&mut self, hwnd: HWND, dxgi: &IDXGIDevice1) -> Result<()> {
        unsafe {
            let factory: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: self.px.0,
                Height: self.px.1,
                Format: FORMAT,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_NONE,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                Flags: DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0 as u32,
                ..Default::default()
            };
            let s: IDXGISwapChain2 = factory.CreateSwapChainForHwnd(dxgi, hwnd, &desc, None, None)?.cast()?;
            // Alt+Enter would bypass our own full screen handling.
            let _ = factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER);
            s.SetMaximumFrameLatency(1)?;
            self.waitable = s.GetFrameLatencyWaitableObject();
            self.swap = Some(s);
            Ok(())
        }
    }

    unsafe fn make_target(&mut self) -> Result<()> {
        unsafe {
            let dpi = 96.0 * self.scale;
            let mut p = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT { format: FORMAT, alphaMode: D2D1_ALPHA_MODE_IGNORE },
                dpiX: dpi,
                dpiY: dpi,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                ..Default::default()
            };
            let t = match &self.swap {
                Some(s) => self.dc.CreateBitmapFromDxgiSurface(&s.GetBuffer::<IDXGISurface>(0)?, Some(&p))?,
                None => {
                    p.bitmapOptions = D2D1_BITMAP_OPTIONS_TARGET;
                    self.dc.CreateBitmap(D2D_SIZE_U { width: self.px.0, height: self.px.1 }, None, 0, &p)?
                }
            };
            self.dc.SetTarget(&t);
            self.dc.SetDpi(dpi, dpi);
            self.target = Some(t);
            Ok(())
        }
    }

    pub fn size(&self) -> (f32, f32) {
        (self.px.0 as f32 / self.scale, self.px.1 as f32 / self.scale)
    }

    pub fn resize(&mut self, px: (u32, u32), scale: f32) -> Result<()> {
        let px = (px.0.max(1), px.1.max(1));
        if px == self.px && scale == self.scale {
            return Ok(());
        }
        self.px = px;
        self.scale = scale;
        unsafe {
            self.dc.SetTarget(None);
            self.target = None;
            if let Some(s) = &self.swap {
                s.ResizeBuffers(2, px.0, px.1, FORMAT, DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT)?;
            }
            self.make_target()
        }
    }

    pub fn begin(&self, bg: Color) {
        unsafe {
            self.dc.BeginDraw();
            self.dc.SetTransform(&Matrix3x2::identity());
            self.dc.Clear(Some(&bg.f()));
        }
    }

    /// False means the graphics device was lost and `Gfx` must be rebuilt.
    pub fn end(&self) -> bool {
        while self.clips.get() > 0 {
            self.unclip();
        }
        unsafe { self.dc.EndDraw(None, None).is_ok() }
    }

    pub fn present(&self, vsync: bool) -> bool {
        let Some(s) = &self.swap else { return true };
        let r = unsafe { s.Present(vsync as u32, DXGI_PRESENT(0)) };
        r != DXGI_ERROR_DEVICE_REMOVED && r != DXGI_ERROR_DEVICE_RESET
    }

    pub fn brush(&self, c: Color) -> &ID2D1SolidColorBrush {
        unsafe { self.brush.SetColor(&c.f()) };
        &self.brush
    }

    pub fn new_brush(&self, c: Color) -> Result<ID2D1SolidColorBrush> {
        unsafe { self.dc.CreateSolidColorBrush(&c.f(), None) }
    }

    pub fn fill(&self, r: Rect, c: Color) {
        unsafe { self.dc.FillRectangle(&r.d2d(), self.brush(c)) }
    }

    pub fn fill_round(&self, r: Rect, rad: f32, c: Color) {
        unsafe { self.dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: rad, radiusY: rad }, self.brush(c)) }
    }

    pub fn stroke_round(&self, r: Rect, rad: f32, c: Color, w: f32) {
        // Keep the stroke inside the rectangle so it lands on whole pixels.
        let r = r.inset(w / 2.0, w / 2.0);
        unsafe { self.dc.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: rad, radiusY: rad }, self.brush(c), w, None) }
    }

    pub fn circle(&self, x: f32, y: f32, r: f32, c: Color) {
        unsafe { self.dc.FillEllipse(&D2D1_ELLIPSE { point: v2(x, y), radiusX: r, radiusY: r }, self.brush(c)) }
    }

    pub fn ring(&self, x: f32, y: f32, r: f32, c: Color, w: f32) {
        unsafe { self.dc.DrawEllipse(&D2D1_ELLIPSE { point: v2(x, y), radiusX: r, radiusY: r }, self.brush(c), w, None) }
    }

    pub fn line(&self, a: (f32, f32), b: (f32, f32), c: Color, w: f32) {
        unsafe { self.dc.DrawLine(v2(a.0, a.1), v2(b.0, b.1), self.brush(c), w, &self.round) }
    }

    /// One physical pixel.
    pub fn hair(&self) -> f32 {
        1.0 / self.scale
    }

    pub fn snap(&self, v: f32) -> f32 {
        (v * self.scale).round() / self.scale
    }

    pub fn text(&self, l: &IDWriteTextLayout, x: f32, y: f32, c: Color) {
        unsafe { self.dc.DrawTextLayout(v2(x, y), l, self.brush(c), D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT) }
    }

    pub fn text_smooth(&self, l: &IDWriteTextLayout, x: f32, y: f32, c: Color) {
        unsafe { self.dc.DrawTextLayout(v2(x, y), l, self.brush(c), D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT | D2D1_DRAW_TEXT_OPTIONS_NO_SNAP) }
    }

    /// ClearType needs so much room per glyph that a screen of Chinese overflows the
    /// system's glyph cache and is drawn from scratch every frame. Grayscale fits.
    pub fn compact_text(&self, on: bool) {
        unsafe { self.dc.SetTextAntialiasMode(if on { D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE } else { D2D1_TEXT_ANTIALIAS_MODE_DEFAULT }) }
    }

    pub fn clip(&self, r: Rect) {
        self.clips.set(self.clips.get() + 1);
        unsafe { self.dc.PushAxisAlignedClip(&r.d2d(), D2D1_ANTIALIAS_MODE_ALIASED) }
    }

    pub fn unclip(&self) {
        self.clips.set(self.clips.get() - 1);
        unsafe { self.dc.PopAxisAlignedClip() }
    }

    pub fn offset(&self, x: f32, y: f32) {
        unsafe { self.dc.SetTransform(&Matrix3x2::translation(x, y)) }
    }

    pub fn bitmap(&self, p: &Pixels) -> Result<ID2D1Bitmap1> {
        let props = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: FORMAT, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0, ..Default::default() };
        unsafe { self.dc.CreateBitmap(D2D_SIZE_U { width: p.w, height: p.h }, Some(p.data.as_ptr().cast()), p.w * 4, &props) }
    }

    pub fn draw_bitmap(&self, b: &ID2D1Bitmap1, r: Rect, opacity: f32) {
        // Bitmaps are decoded at their display size, so this is normally a straight copy.
        unsafe { self.dc.DrawBitmap(b, Some(&r.d2d()), opacity, D2D1_INTERPOLATION_MODE_LINEAR, None, None) }
    }

    /// Draw an image with rounded corners.
    pub fn draw_bitmap_round(&self, b: &ID2D1Bitmap1, r: Rect, rad: f32) {
        unsafe {
            let s = b.GetSize();
            let props = D2D1_BITMAP_BRUSH_PROPERTIES1 { interpolationMode: D2D1_INTERPOLATION_MODE_LINEAR, ..Default::default() };
            if let Ok(br) = self.dc.CreateBitmapBrush(b, Some(&props), None) {
                br.SetTransform(&(Matrix3x2::scale(r.w / s.width, r.h / s.height) * Matrix3x2::translation(r.x, r.y)));
                self.dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: rad, radiusY: rad }, &br);
            }
        }
    }

    /// Render an SVG to pixels. Returns `None` for drawings the system cannot handle.
    pub fn svg(&self, data: &[u8], size: impl Fn(f32, f32) -> (u32, u32)) -> Option<Pixels> {
        let c = Canvas::on(&self.d2d, &self.d3d)?;
        let natural = svg_size(&String::from_utf8_lossy(data));
        let (w, h) = size(natural.0, natural.1);
        c.draw(w, h, None, |dc| unsafe {
            let dc: ID2D1DeviceContext5 = dc.cast()?;
            let stream = mem_stream(data).ok_or(E_FAIL)?;
            let doc = dc.CreateSvgDocument(&stream, D2D_SIZE_F { width: natural.0, height: natural.1 })?;
            dc.SetTransform(&Matrix3x2::scale(w as f32 / natural.0, h as f32 / natural.1));
            dc.DrawSvgDocument(&doc);
            Ok(())
        })
    }

    pub fn save_png(&self, path: &str) -> Result<()> {
        unsafe {
            let sz = D2D_SIZE_U { width: self.px.0, height: self.px.1 };
            let p = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT { format: FORMAT, alphaMode: D2D1_ALPHA_MODE_IGNORE },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                ..Default::default()
            };
            let t = self.target.as_ref().ok_or(E_FAIL)?;
            let px = read_back(&self.dc, t, sz, &p).ok_or(E_FAIL)?;
            encode_png(&px, path)
        }
    }
}

/// Draws into memory instead of a window.
pub struct Canvas {
    dc: ID2D1DeviceContext,
    pub device: IDXGIDevice,
}

impl Canvas {
    fn on(d2d: &ID2D1Factory1, d3d: &ID3D11Device) -> Option<Canvas> {
        unsafe {
            let device: IDXGIDevice = d3d.cast().ok()?;
            Some(Canvas { dc: d2d.CreateDevice(&device).ok()?.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE).ok()?, device })
        }
    }

    /// A canvas with a graphics device of its own, for use away from the UI thread.
    pub fn new() -> Option<Canvas> {
        unsafe { Canvas::on(&D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).ok()?, &device().ok()?) }
    }

    pub fn draw(&self, w: u32, h: u32, bg: Option<Color>, f: impl FnOnce(&ID2D1DeviceContext) -> Result<()>) -> Option<Pixels> {
        unsafe {
            let mut p = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT { format: FORMAT, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
                ..Default::default()
            };
            let sz = D2D_SIZE_U { width: w, height: h };
            let t = self.dc.CreateBitmap(sz, None, 0, &p).ok()?;
            self.dc.SetTarget(&t);
            self.dc.BeginDraw();
            self.dc.SetTransform(&Matrix3x2::identity());
            self.dc.Clear(bg.map(|c| c.f()).as_ref().map(|c| c as *const _));
            let ok = f(&self.dc).is_ok();
            let ok = self.dc.EndDraw(None, None).is_ok() && ok;
            self.dc.SetTarget(None);
            p.bitmapOptions = D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW;
            if ok { read_back(&self.dc, &t, sz, &p) } else { None }
        }
    }
}

unsafe fn read_back(dc: &ID2D1DeviceContext, t: &ID2D1Bitmap1, sz: D2D_SIZE_U, p: &D2D1_BITMAP_PROPERTIES1) -> Option<Pixels> {
    unsafe {
        let c = dc.CreateBitmap(sz, None, 0, p).ok()?;
        c.CopyFromBitmap(None, t, None).ok()?;
        let m = c.Map(D2D1_MAP_OPTIONS_READ).ok()?;
        let mut data = Vec::with_capacity((sz.width * sz.height * 4) as usize);
        for y in 0..sz.height {
            data.extend_from_slice(std::slice::from_raw_parts(m.bits.add((y * m.pitch) as usize), sz.width as usize * 4));
        }
        c.Unmap().ok()?;
        Some(Pixels { w: sz.width, h: sz.height, data })
    }
}

/// Premultiplied BGRA.
pub struct Pixels {
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
}

thread_local! {
    static WIC: RefCell<Option<IWICImagingFactory>> = const { RefCell::new(None) };
}

/// Each thread keeps its own imaging factory. COM is initialised on first use.
fn wic() -> Option<IWICImagingFactory> {
    WIC.with_borrow_mut(|w| {
        if w.is_none() {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                *w = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok();
            }
        }
        w.clone()
    })
}

unsafe fn mem_stream(data: &[u8]) -> Option<IStream> {
    unsafe { windows::Win32::UI::Shell::SHCreateMemStream(Some(data)) }
}

/// Decode and scale in one step. JPEG files are reduced during decoding, which makes
/// large scans several times cheaper.
pub fn decode(data: &[u8], size: impl Fn(f32, f32) -> (u32, u32)) -> Option<Pixels> {
    unsafe {
        let f = wic()?;
        let s = f.CreateStream().ok()?;
        s.InitializeFromMemory(data).ok()?;
        let d = f.CreateDecoderFromStream(&s, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?;
        let frame = d.GetFrame(0).ok()?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h).ok()?;
        if w == 0 || h == 0 {
            return None;
        }
        let (tw, th) = size(w as f32, h as f32);
        let (tw, th) = (tw.clamp(1, 8192), th.clamp(1, 8192));
        let mut src: IWICBitmapSource = frame.cast().ok()?;
        if tw < w || th < h {
            let sc = f.CreateBitmapScaler().ok()?;
            sc.Initialize(&src, tw.min(w), th.min(h), WICBitmapInterpolationModeFant).ok()?;
            (w, h) = (tw.min(w), th.min(h));
            src = sc.cast().ok()?;
        }
        let c = f.CreateFormatConverter().ok()?;
        c.Initialize(&src, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut).ok()?;
        let mut data = vec![0u8; (w * h * 4) as usize];
        c.CopyPixels(std::ptr::null(), w * 4, &mut data).ok()?;
        Some(Pixels { w, h, data })
    }
}

unsafe fn encode(p: &Pixels, path: &str, container: &GUID) -> Result<()> {
    unsafe {
        let f = wic().ok_or(E_FAIL)?;
        let s = f.CreateStream()?;
        s.InitializeFromFilename(&HSTRING::from(path), GENERIC_WRITE.0)?;
        let e = f.CreateEncoder(container, std::ptr::null())?;
        e.Initialize(&s, WICBitmapEncoderNoCache)?;
        let mut fr = None;
        e.CreateNewFrame(&mut fr, std::ptr::null_mut())?;
        let fr = fr.ok_or(E_FAIL)?;
        fr.Initialize(None)?;
        fr.SetSize(p.w, p.h)?;
        let mut fmt = GUID_WICPixelFormat24bppBGR;
        fr.SetPixelFormat(&mut fmt)?;
        let bgr: Vec<u8> = p.data.as_chunks::<4>().0.iter().flat_map(|c| [c[0], c[1], c[2]]).collect();
        fr.WritePixels(p.h, p.w * 3, &bgr)?;
        fr.Commit()?;
        e.Commit()
    }
}

pub fn encode_png(p: &Pixels, path: &str) -> Result<()> {
    unsafe { encode(p, path, &GUID_ContainerFormatPng) }
}

pub fn encode_jpeg(p: &Pixels, path: &str) -> Result<()> {
    unsafe { encode(p, path, &GUID_ContainerFormatJpeg) }
}

pub fn is_svg(d: &[u8]) -> bool {
    let h = &d[..d.len().min(1024)];
    !h.contains(&0) && memchr::memmem::find(h, b"<svg").is_some()
}

fn svg_size(s: &str) -> (f32, f32) {
    let Some(a) = s.find("<svg") else { return (300.0, 150.0) };
    let tag = &s[a + 4..a + s[a..].find('>').unwrap_or(s.len() - a)];
    let num = |v: &str| {
        let e = v.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(v.len());
        if v[e..].starts_with('%') { None } else { v[..e].parse::<f32>().ok().filter(|v| *v > 0.0) }
    };
    let w = crate::xml::attr(tag, "width").and_then(|v| num(&v));
    let h = crate::xml::attr(tag, "height").and_then(|v| num(&v));
    let vb = crate::xml::attr(tag, "viewBox").and_then(|v| {
        let p: Vec<f32> = v.split([' ', ',']).filter_map(|n| n.parse().ok()).collect();
        (p.len() == 4 && p[2] > 0.0 && p[3] > 0.0).then(|| (p[2], p[3]))
    });
    match (w, h, vb) {
        (Some(w), Some(h), _) => (w, h),
        (Some(w), None, Some(b)) => (w, w * b.1 / b.0),
        (None, Some(h), Some(b)) => (h * b.0 / b.1, h),
        (_, _, Some(b)) => b,
        _ => (300.0, 150.0),
    }
}

/// Image dimensions from the header alone, so layout does not wait for decoding.
pub fn image_size(d: &[u8]) -> Option<(f32, f32)> {
    use crate::file::{u16be, u16le, u32be, u32le};
    let wh = |w: usize, h: usize| (w > 0 && h > 0).then_some((w as f32, h as f32));
    if d.starts_with(b"\x89PNG") {
        return wh(u32be(d, 16), u32be(d, 20));
    }
    if d.starts_with(b"GIF8") {
        return wh(u16le(d, 6), u16le(d, 8));
    }
    if d.starts_with(b"BM") {
        return wh(u32le(d, 18), (u32le(d, 22) as i32).unsigned_abs() as usize);
    }
    if d.starts_with(&[0xFF, 0xD8]) {
        let mut i = 2;
        while i + 9 < d.len() {
            if d[i] != 0xFF {
                i += 1;
                continue;
            }
            match d[i + 1] {
                0xFF => i += 1,
                0xC0..=0xCF if !matches!(d[i + 1], 0xC4 | 0xC8 | 0xCC) => return wh(u16be(d, i + 7), u16be(d, i + 5)),
                0x01 | 0xD0..=0xD9 => i += 2,
                _ => i += 2 + u16be(d, i + 2),
            }
        }
        return None;
    }
    if is_svg(d) {
        return Some(svg_size(&String::from_utf8_lossy(d)));
    }
    // Anything else, including WebP and AVIF: ask the system codec.
    unsafe {
        let f = wic()?;
        let s = f.CreateStream().ok()?;
        s.InitializeFromMemory(d).ok()?;
        let fr = f.CreateDecoderFromStream(&s, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?.GetFrame(0).ok()?;
        let (mut w, mut h) = (0, 0);
        fr.GetSize(&mut w, &mut h).ok()?;
        wh(w as usize, h as usize)
    }
}
