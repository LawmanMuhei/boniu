use windows::{
    core::{w, Result, PCWSTR},
    Win32::{
        Foundation::{HINSTANCE, RECT},
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            Gdi::{DRAW_TEXT_FORMAT, DT_CENTER, DT_RIGHT, DT_WORDBREAK, HDC},
            Imaging::{
                CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
                WICBitmapInterpolationModeHighQualityCubic, WICConvertBitmapSource,
            },
        },
        System::{
            Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
            LibraryLoader::GetModuleHandleW,
        },
        UI::WindowsAndMessaging::{DestroyIcon, LoadImageW, HICON, IMAGE_ICON, LR_DEFAULTCOLOR},
    },
};

// The existing palette is in Win32 COLORREF order (00BBGGRR).
fn color(value: u32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: (value & 255) as f32 / 255.0,
        g: ((value >> 8) & 255) as f32 / 255.0,
        b: ((value >> 16) & 255) as f32 / 255.0,
        a: 1.0,
    }
}

pub struct Canvas {
    target: ID2D1DCRenderTarget,
    origin: (i32, i32),
    brush: ID2D1SolidColorBrush,
    logo: ID2D1Bitmap,
    write: IDWriteFactory,
    pub body: IDWriteTextFormat,
    pub caption: IDWriteTextFormat,
    pub title: IDWriteTextFormat,
    pub symbols: IDWriteTextFormat,
}

// Pick a larger frame from the embedded ICO, then filter it once at the desired pixel size.
unsafe fn load_logo(target: &ID2D1DCRenderTarget, size: u32) -> Result<ID2D1Bitmap> {
    let imaging: IWICImagingFactory =
        CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
    let module = HINSTANCE(GetModuleHandleW(None)?.0);
    let side = size.next_power_of_two().clamp(32, 256) as i32;
    let handle = LoadImageW(
        Some(module),
        super::APP_ICON,
        IMAGE_ICON,
        side,
        side,
        LR_DEFAULTCOLOR,
    )?;
    let icon = HICON(handle.0);
    let bitmap = imaging.CreateBitmapFromHICON(icon);
    let _ = DestroyIcon(icon);
    let source = WICConvertBitmapSource(&GUID_WICPixelFormat32bppPBGRA, &bitmap?)?;
    let scaler = imaging.CreateBitmapScaler()?;
    scaler.Initialize(
        &source,
        size,
        size,
        WICBitmapInterpolationModeHighQualityCubic,
    )?;
    target.CreateBitmapFromWicBitmap(&scaler, None)
}

impl Canvas {
    pub fn new(logo_size: u32) -> Result<Self> {
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            // The DC target buffers just the native area. Video stays in the WebView child window.
            let target = factory.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_IGNORE,
                },
                ..Default::default()
            })?;
            target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = target.CreateSolidColorBrush(&color(0), None)?;
            let logo = load_logo(&target, logo_size)?;
            let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let font = |family: PCWSTR, size, weight| -> Result<IDWriteTextFormat> {
                let format = write.CreateTextFormat(
                    family,
                    None,
                    weight,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!("zh-CN"),
                )?;
                format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                let ellipsis = write.CreateEllipsisTrimmingSign(&format)?;
                format.SetTrimming(
                    &DWRITE_TRIMMING {
                        granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                        ..Default::default()
                    },
                    &ellipsis,
                )?;
                Ok(format)
            };
            let family = w!("Microsoft YaHei UI");
            Ok(Self {
                target,
                origin: (0, 0),
                brush,
                logo,
                body: font(family, 14.0, DWRITE_FONT_WEIGHT_NORMAL)?,
                caption: font(family, 12.0, DWRITE_FONT_WEIGHT_NORMAL)?,
                title: font(family, 21.0, DWRITE_FONT_WEIGHT_BOLD)?,
                symbols: font(w!("Segoe MDL2 Assets"), 14.0, DWRITE_FONT_WEIGHT_NORMAL)?,
                write,
            })
        }
    }

    pub fn draw(
        &mut self,
        dc: HDC,
        area: RECT,
        background: u32,
        logo_size: u32,
        paint: impl FnOnce(&Self),
    ) -> Result<()> {
        unsafe {
            if self.logo.GetPixelSize().width != logo_size {
                self.logo = load_logo(&self.target, logo_size)?;
            }
            self.target.BindDC(dc, &area)?;
            self.origin = (area.left, area.top);
            self.target.BeginDraw();
            self.target.Clear(Some(&color(background)));
            paint(self);
            self.target.EndDraw(None, None)
        }
    }

    pub fn scale(&self, dpi: i32) {
        // BindDC starts at the dirty rectangle. Keep drawing in client coordinates
        // even when the toolbar and settings panel use different layout scales.
        let dpi = dpi as f32;
        unsafe {
            self.target.SetDpi(dpi, dpi);
            let mut transform = Default::default();
            self.target.GetTransform(&mut transform);
            transform.M31 = -(self.origin.0 as f32) * 96.0 / dpi;
            transform.M32 = -(self.origin.1 as f32) * 96.0 / dpi;
            self.target.SetTransform(&transform);
        }
    }

    pub fn logo(&self, bounds: D2D_RECT_F) {
        unsafe {
            self.target.DrawBitmap(
                &self.logo,
                Some(&bounds),
                1.0,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
        }
    }

    pub fn clip(&self, bounds: D2D_RECT_F, paint: impl FnOnce()) {
        unsafe {
            self.target
                .PushAxisAlignedClip(&bounds, D2D1_ANTIALIAS_MODE_ALIASED);
            paint();
            self.target.PopAxisAlignedClip();
        }
    }

    pub fn fill(&self, rect: D2D_RECT_F, value: u32, radius: f32) {
        let radius = radius
            .min((rect.right - rect.left) * 0.5)
            .min((rect.bottom - rect.top) * 0.5);
        unsafe {
            self.brush.SetColor(&color(value));
            if radius <= 0.0 {
                self.target.FillRectangle(&rect, &self.brush);
            } else {
                self.target.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect,
                        radiusX: radius,
                        radiusY: radius,
                    },
                    &self.brush,
                );
            }
        }
    }

    pub fn circle(&self, x: f32, y: f32, radius: f32, value: u32) {
        let mut circle = D2D1_ELLIPSE {
            radiusX: radius,
            radiusY: radius,
            ..Default::default()
        };
        circle.point.X = x;
        circle.point.Y = y;
        unsafe {
            self.brush.SetColor(&color(value));
            self.target.FillEllipse(&circle, &self.brush);
        }
    }

    pub fn label_fits(&self, text: &[u16], width: f32) -> bool {
        if width <= 0.0 {
            return false;
        }
        unsafe {
            let Ok(layout) = self
                .write
                .CreateTextLayout(text, &self.caption, 4096.0, 64.0)
            else {
                return false;
            };
            let mut metrics = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut metrics).is_ok() && metrics.width <= width
        }
    }

    pub fn text(
        &self,
        bounds: D2D_RECT_F,
        text: &[u16],
        font: &IDWriteTextFormat,
        value: u32,
        align: DRAW_TEXT_FORMAT,
    ) {
        if text.is_empty() || bounds.right <= bounds.left || bounds.bottom <= bounds.top {
            return;
        }
        let horizontal = if align.contains(DT_CENTER) {
            DWRITE_TEXT_ALIGNMENT_CENTER
        } else if align.contains(DT_RIGHT) {
            DWRITE_TEXT_ALIGNMENT_TRAILING
        } else {
            DWRITE_TEXT_ALIGNMENT_LEADING
        };
        let wrap = if align.contains(DT_WORDBREAK) {
            DWRITE_WORD_WRAPPING_WRAP
        } else {
            DWRITE_WORD_WRAPPING_NO_WRAP
        };
        unsafe {
            let _ = font.SetTextAlignment(horizontal);
            let _ = font.SetWordWrapping(wrap);
            self.brush.SetColor(&color(value));
            self.target.DrawText(
                text,
                font,
                &bounds,
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }
}
