use crate::settings::{rgb, Settings};
use anyhow::Result;
use std::time::{Duration, Instant};
use windows::{
    core::{w, Interface},
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::{Common::*, *},
            Direct3D::*,
            Direct3D11::*,
            DirectComposition::*,
            DirectWrite::*,
            Dxgi::{Common::*, *},
            Gdi::*,
        },
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
};
use windows_numerics::Vector2;

pub struct Pulse {
    pub point: POINT,
    pub color: String,
    pub start: Instant,
    pub compact: bool,
}
pub struct KeyBadge {
    pub text: String,
    pub start: Instant,
}
pub struct Scene {
    pub cursor: POINT,
    pub pulses: Vec<Pulse>,
    pub key: Option<KeyBadge>,
    pub spotlight_since: Instant,
}
impl Scene {
    pub fn new() -> Self {
        Self {
            cursor: POINT::default(),
            pulses: Vec::new(),
            key: None,
            spotlight_since: Instant::now(),
        }
    }
    pub fn prune(&mut self) {
        self.pulses
            .retain(|p| p.start.elapsed() < Duration::from_millis(260));
        if self
            .key
            .as_ref()
            .is_some_and(|k| k.start.elapsed() >= Duration::from_millis(1400))
        {
            self.key = None;
        }
    }
    pub fn visible(&self, settings: &Settings) -> bool {
        settings.spotlight_enabled || !self.pulses.is_empty() || self.key.is_some()
    }
    pub fn animating(&self, settings: &Settings) -> bool {
        !self.pulses.is_empty()
            || self
                .key
                .as_ref()
                .is_some_and(|k| k.start.elapsed().as_millis() < 110)
            || (settings.spotlight_enabled && self.spotlight_since.elapsed().as_millis() < 260)
    }
}

fn color(rgb: [f32; 3], a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: rgb[0],
        g: rgb[1],
        b: rgb[2],
        a,
    }
}
fn rect(l: f32, t: f32, r: f32, b: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: l,
        top: t,
        right: r,
        bottom: b,
    }
}
fn ease(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    1. - (1. - t).powi(3)
}

pub struct Renderer {
    hwnd: HWND,
    context: ID2D1DeviceContext,
    swap: IDXGISwapChain1,
    _composition: IDCompositionDevice,
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
    write: IDWriteFactory,
    brush: ID2D1SolidColorBrush,
    spot: Option<ID2D1RadialGradientBrush>,
    style: Option<(Settings, f32)>,
    text: Option<(String, f32, IDWriteTextLayout, DWRITE_TEXT_METRICS)>,
    bounds: RECT,
    pub frames: u64,
    pub software: bool,
}

impl Renderer {
    pub unsafe fn new(hwnd: HWND) -> Result<Self> {
        let mut device = None;
        let mut software = false;
        if D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )
        .is_err()
        {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )?;
            software = true;
        }
        let device = device.unwrap();
        let dxgi: IDXGIDevice = device.cast()?;
        let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let d2d_device = factory.CreateDevice(&dxgi)?;
        let context = d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
        let adapter = dxgi.GetAdapter()?;
        let dxgi_factory: IDXGIFactory2 = adapter.GetParent()?;
        let description = DXGI_SWAP_CHAIN_DESC1 {
            Width: 1,
            Height: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
            ..Default::default()
        };
        let swap = dxgi_factory.CreateSwapChainForComposition(&device, &description, None)?;
        let composition: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
        let target = composition.CreateTargetForHwnd(hwnd, true)?;
        let visual = composition.CreateVisual()?;
        visual.SetContent(&swap)?;
        target.SetRoot(&visual)?;
        composition.Commit()?;
        let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let brush = context.CreateSolidColorBrush(&color([1., 1., 1.], 1.), None)?;
        let mut result = Self {
            hwnd,
            context,
            swap,
            _composition: composition,
            _target: target,
            _visual: visual,
            write,
            brush,
            spot: None,
            style: None,
            text: None,
            bounds: RECT::default(),
            frames: 0,
            software,
        };
        result.set_target()?;
        Ok(result)
    }

    unsafe fn set_target(&mut self) -> Result<()> {
        let surface: IDXGISurface = self.swap.GetBuffer(0)?;
        let properties = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.,
            dpiY: 96.,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            ..Default::default()
        };
        let bitmap = self
            .context
            .CreateBitmapFromDxgiSurface(&surface, Some(&properties))?;
        self.context.SetTarget(&bitmap);
        self.context
            .SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        Ok(())
    }

    unsafe fn place(&mut self, bounds: RECT, topmost: bool) -> Result<()> {
        let width = (bounds.right - bounds.left).max(1) as u32;
        let height = (bounds.bottom - bounds.top).max(1) as u32;
        if bounds != self.bounds {
            let old_width = (self.bounds.right - self.bounds.left).max(1) as u32;
            let old_height = (self.bounds.bottom - self.bounds.top).max(1) as u32;
            if width != old_width || height != old_height {
                self.context.SetTarget(None);
                self.swap.ResizeBuffers(
                    2,
                    width,
                    height,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_SWAP_CHAIN_FLAG(0),
                )?;
                self.set_target()?;
            }
            self.bounds = bounds;
            SetWindowPos(
                self.hwnd,
                Some(if topmost {
                    HWND_TOPMOST
                } else {
                    HWND_NOTOPMOST
                }),
                bounds.left,
                bounds.top,
                width as i32,
                height as i32,
                SWP_NOACTIVATE,
            )?;
        }
        Ok(())
    }

    pub unsafe fn render(
        &mut self,
        settings: &Settings,
        scene: &Scene,
        topmost: bool,
    ) -> Result<()> {
        let monitor = MonitorFromPoint(scene.cursor, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        GetMonitorInfoW(monitor, &mut info).ok()?;
        let mut dpi_x = 96;
        let mut dpi_y = 96;
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
        let scale = dpi_x as f32 / 96.;
        let bounds = if settings.spotlight_enabled {
            info.rcMonitor
        } else if scene.key.is_some() {
            info.rcWork
        } else if let Some(pulse) = scene.pulses.last() {
            let half = (40. * scale).ceil() as i32;
            RECT {
                left: pulse.point.x - half,
                top: pulse.point.y - half,
                right: pulse.point.x + half,
                bottom: pulse.point.y + half,
            }
        } else {
            info.rcWork
        };
        self.place(bounds, topmost)?;
        if self
            .style
            .as_ref()
            .is_none_or(|(s, d)| s != settings || *d != scale)
        {
            self.create_spot(settings, scale)?;
            self.style = Some((settings.clone(), scale));
        }
        let width = (bounds.right - bounds.left) as f32;
        let height = (bounds.bottom - bounds.top) as f32;
        self.context.BeginDraw();
        self.context.Clear(Some(&color([0., 0., 0.], 0.)));
        if settings.spotlight_enabled {
            if let Some(spot) = &self.spot {
                spot.SetCenter(Vector2 {
                    X: (scene.cursor.x - bounds.left) as f32,
                    Y: (scene.cursor.y - bounds.top) as f32,
                });
                spot.SetOpacity(ease(scene.spotlight_since.elapsed().as_secs_f32() / 0.26));
                self.context
                    .FillRectangle(&rect(0., 0., width, height), spot);
            }
        }
        for pulse in &scene.pulses {
            let t = (pulse.start.elapsed().as_secs_f32() / 0.26).clamp(0., 1.);
            let radius = if pulse.compact {
                18. * scale * (0.55 + 0.8 * t)
            } else {
                (settings.spot_diameter as f32 * 0.44).max(40.) * scale * (0.92 + 0.08 * t)
            };
            let ellipse = D2D1_ELLIPSE {
                point: Vector2 {
                    X: (pulse.point.x - bounds.left) as f32,
                    Y: (pulse.point.y - bounds.top) as f32,
                },
                radiusX: radius,
                radiusY: radius,
            };
            let rgb = rgb(&pulse.color).unwrap_or([0.2, 0.76, 1.]);
            self.brush.SetColor(&color(
                rgb,
                if pulse.compact {
                    0.10 * (1. - t)
                } else {
                    0.16 * (1. - t)
                },
            ));
            self.context.FillEllipse(&ellipse, &self.brush);
            if pulse.compact {
                self.brush.SetColor(&color(rgb, 0.9 * (1. - t)));
                self.context
                    .DrawEllipse(&ellipse, &self.brush, 3. * scale, None);
            }
        }
        if let Some(key) = &scene.key {
            self.draw_key(key, settings, scale, width, height)?;
        }
        self.context.EndDraw(None, None)?;
        self.swap.Present(1, DXGI_PRESENT(0)).ok()?;
        self.frames += 1;
        let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        Ok(())
    }

    unsafe fn create_spot(&mut self, settings: &Settings, scale: f32) -> Result<()> {
        let rgb = rgb(&settings.overlay_color).unwrap_or([0., 0., 0.]);
        let radius = settings.spot_diameter as f32 / 2. * scale;
        let feather = (settings.feather_size as f32 * scale / radius).clamp(0.02, 0.95);
        let edge = 1. - feather;
        let alpha = settings.overlay_opacity as f32 / 255.;
        let mut stops = vec![
            D2D1_GRADIENT_STOP {
                position: 0.,
                color: color(rgb, 0.),
            },
            D2D1_GRADIENT_STOP {
                position: edge,
                color: color(rgb, 0.),
            },
        ];
        for i in 1..=24 {
            let t = i as f32 / 24.;
            let smooth = t * t * t * (t * (t * 6. - 15.) + 10.);
            stops.push(D2D1_GRADIENT_STOP {
                position: edge + feather * t,
                color: color(rgb, alpha * smooth),
            });
        }
        let rt: &ID2D1RenderTarget = &self.context;
        let collection =
            rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
        self.spot = Some(rt.CreateRadialGradientBrush(
            &D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                center: Vector2::default(),
                gradientOriginOffset: Vector2::default(),
                radiusX: radius,
                radiusY: radius,
            },
            None,
            &collection,
        )?);
        Ok(())
    }

    unsafe fn draw_key(
        &mut self,
        key: &KeyBadge,
        settings: &Settings,
        scale: f32,
        width: f32,
        height: f32,
    ) -> Result<()> {
        let font = settings.keystroke_font_size as f32 * scale;
        if self
            .text
            .as_ref()
            .is_none_or(|(text, size, _, _)| *text != key.text || *size != font)
        {
            let format = self.write.CreateTextFormat(
                w!("Segoe UI"),
                None,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                font,
                w!("en-us"),
            )?;
            let text: Vec<u16> = key.text.encode_utf16().collect();
            let layout = self.write.CreateTextLayout(
                &text,
                &format,
                (width - 80. * scale).max(20.),
                100. * scale,
            )?;
            let mut metrics = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut metrics)?;
            self.text = Some((key.text.clone(), font, layout, metrics));
        }
        let (_, _, layout, metrics) = self.text.as_ref().unwrap();
        let box_width = metrics.width + 36. * scale;
        let box_height = metrics.height + 20. * scale;
        let left = (width - box_width) / 2.;
        let top = height - 90. * scale - box_height;
        let shape = D2D1_ROUNDED_RECT {
            rect: rect(left, top, left + box_width, top + box_height),
            radiusX: 12. * scale,
            radiusY: 12. * scale,
        };
        let fade = ease(key.start.elapsed().as_secs_f32() / 0.11);
        self.brush
            .SetColor(&color([0.094, 0.106, 0.14], 0.90 * fade));
        self.context.FillRoundedRectangle(&shape, &self.brush);
        self.brush.SetColor(&color([1., 1., 1.], 0.33 * fade));
        self.context
            .DrawRoundedRectangle(&shape, &self.brush, scale, None);
        self.brush.SetColor(&color([1., 1., 1.], fade));
        let rt: &ID2D1RenderTarget = &self.context;
        rt.DrawTextLayout(
            Vector2 {
                X: left + 18. * scale,
                Y: top + 10. * scale,
            },
            layout,
            &self.brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );
        Ok(())
    }
}
