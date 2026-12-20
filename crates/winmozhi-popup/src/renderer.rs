use crate::layout::{
    hit_test_row_with_font, parse_hex_color, row_height, HEADER_HEIGHT, LOGICAL_WIDTH, PADDING,
};
use winmozhi_core::LocalPreferences;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
    D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Factory, ID2D1HwndRenderTarget, ID2D1SolidColorBrush,
    D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_FACTORY_OPTIONS, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_PRESENT_OPTIONS_IMMEDIATELY,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_ROUNDED_RECT,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::core::{w, Result};

pub struct PopupRenderer {
    d2d_factory: Option<ID2D1Factory>,
    dwrite_factory: Option<IDWriteFactory>,
    render_target: Option<ID2D1HwndRenderTarget>,
    pixel_size: Option<(u32, u32)>,
    text_brush: Option<ID2D1SolidColorBrush>,
    header_brush: Option<ID2D1SolidColorBrush>,
    selection_brush: Option<ID2D1SolidColorBrush>,
    hover_brush: Option<ID2D1SolidColorBrush>,
    border_brush: Option<ID2D1SolidColorBrush>,
    header_format: Option<IDWriteTextFormat>,
    item_format: Option<IDWriteTextFormat>,
    dpi: f32,
    supports_acrylic: bool,
    prefs: LocalPreferences,
    utf16_scratch: Vec<u16>,
}

impl PopupRenderer {
    pub fn new(supports_acrylic: bool, prefs: LocalPreferences) -> Result<Self> {
        Ok(Self {
            d2d_factory: None,
            dwrite_factory: None,
            render_target: None,
            pixel_size: None,
            text_brush: None,
            header_brush: None,
            selection_brush: None,
            hover_brush: None,
            border_brush: None,
            header_format: None,
            item_format: None,
            dpi: 96.0,
            supports_acrylic,
            prefs,
            utf16_scratch: Vec::new(),
        })
    }

    pub fn set_acrylic_support(&mut self, supports_acrylic: bool) {
        if self.supports_acrylic != supports_acrylic {
            self.discard_device_resources();
            self.supports_acrylic = supports_acrylic;
        }
    }

    pub fn font_size(&self) -> u32 {
        self.prefs.popup_font_size
    }

    pub fn update_preferences(&mut self, prefs: LocalPreferences) {
        let font_changed = self.prefs.popup_font_size != prefs.popup_font_size;
        let color_changed = self.prefs.popup_text_color != prefs.popup_text_color;
        self.prefs = prefs;
        if font_changed && self.header_format.is_some() {
            self.header_format = None;
            self.item_format = None;
        }
        if color_changed { self.discard_brushes(); }
    }

    pub fn set_dpi(&mut self, dpi: u32) {
        let new_dpi = dpi.max(96) as f32;
        if (self.dpi - new_dpi).abs() > 0.1 {
            self.dpi = new_dpi;
            if let Some(rt) = &self.render_target {
                unsafe {
                    rt.SetDpi(new_dpi, new_dpi);
                }
            }
        }
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        let requested = (width.max(1), height.max(1));
        if self.pixel_size == Some(requested) { return; }
        if let Some(rt) = &self.render_target {
            let size = D2D_SIZE_U { width: requested.0, height: requested.1 };
            unsafe {
                if rt.Resize(&size).is_err() { self.discard_device_resources(); }
                else { self.pixel_size = Some(requested); }
            }
        }
    }

    fn discard_brushes(&mut self) {
        self.text_brush = None;
        self.header_brush = None;
        self.selection_brush = None;
        self.hover_brush = None;
        self.border_brush = None;
    }

    /// Drop the hidden window surface and brushes after a long idle pause.
    /// Factories, text formats, font size and DPI survive for the next draw.
    pub fn release_hidden_surface(&mut self) {
        self.discard_device_resources();
    }

    fn discard_device_resources(&mut self) {
        self.discard_brushes();
        self.render_target = None;
        self.pixel_size = None;
    }

    fn rebuild_text_formats(&mut self) -> Result<()> {
        let item_size = (self.prefs.popup_font_size as f32).clamp(10.0, 32.0);
        let header_size = (item_size - 4.0).max(10.0);

        unsafe {
            if self.dwrite_factory.is_none() {
                self.dwrite_factory = Some(DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?);
            }
            let factory = self.dwrite_factory.as_ref().unwrap();
            let header_fmt = factory.CreateTextFormat(
                w!("Segoe UI"),
                None,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                header_size,
                w!("en-us"),
            )?;
            let _ = header_fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
            let _ = header_fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let _ = header_fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);

            let item_fmt = factory.CreateTextFormat(
                w!("Segoe UI"),
                None,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                item_size,
                w!("en-us"),
            )?;
            let _ = item_fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
            let _ = item_fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let _ = item_fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);

            self.header_format = Some(header_fmt);
            self.item_format = Some(item_fmt);
        }
        Ok(())
    }

    fn ensure_device_resources(&mut self, hwnd: HWND) -> Result<()> {
        unsafe {
            if self.header_format.is_none() || self.item_format.is_none() {
                self.rebuild_text_formats()?;
            }
            if self.render_target.is_none() {
                if self.d2d_factory.is_none() {
                    self.d2d_factory = Some(D2D1CreateFactory(
                        D2D1_FACTORY_TYPE_SINGLE_THREADED,
                        Some(&D2D1_FACTORY_OPTIONS::default()),
                    )?);
                }
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                let width = (rc.right - rc.left).max(1) as u32;
                let height = (rc.bottom - rc.top).max(1) as u32;

                let alpha_mode = if self.supports_acrylic {
                    D2D1_ALPHA_MODE_PREMULTIPLIED
                } else {
                    D2D1_ALPHA_MODE_IGNORE
                };

                let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
                    r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: alpha_mode,
                    },
                    dpiX: self.dpi,
                    dpiY: self.dpi,
                    ..Default::default()
                };

                let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                    hwnd,
                    pixelSize: D2D_SIZE_U { width, height },
                    presentOptions: D2D1_PRESENT_OPTIONS_IMMEDIATELY,
                };

                let rt = self
                    .d2d_factory
                    .as_ref().unwrap()
                    .CreateHwndRenderTarget(&rt_props, &hwnd_props)?;
                rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
                self.render_target = Some(rt);
                self.pixel_size = Some((width, height));
            }

            let rt = self.render_target.as_ref().unwrap();
            if self.text_brush.is_none() || self.header_brush.is_none() || self.selection_brush.is_none()
                || self.hover_brush.is_none() || self.border_brush.is_none() {
                let txt = parse_hex_color(&self.prefs.popup_text_color, (1.0, 1.0, 1.0));
                self.text_brush = Some(rt.CreateSolidColorBrush(&txt, None)?);

                let header = D2D1_COLOR_F {
                    r: txt.r,
                    g: txt.g,
                    b: txt.b,
                    a: 0.70,
                };
                self.header_brush = Some(rt.CreateSolidColorBrush(&header, None)?);

                let sel = D2D1_COLOR_F {
                    r: txt.r,
                    g: txt.g,
                    b: txt.b,
                    a: 0.18,
                };
                self.selection_brush = Some(rt.CreateSolidColorBrush(&sel, None)?);

                let hov = D2D1_COLOR_F {
                    r: txt.r,
                    g: txt.g,
                    b: txt.b,
                    a: 0.09,
                };
                self.hover_brush = Some(rt.CreateSolidColorBrush(&hov, None)?);

                let border = D2D1_COLOR_F {
                    r: txt.r,
                    g: txt.g,
                    b: txt.b,
                    a: 0.16,
                };
                self.border_brush = Some(rt.CreateSolidColorBrush(&border, None)?);
            }
        }
        Ok(())
    }

    pub fn render(
        &mut self,
        hwnd: HWND,
        manglish: &str,
        suggestions: &[String],
        selected_index: usize,
        hover_index: Option<usize>,
    ) {
        if self.ensure_device_resources(hwnd).is_err() {
            return;
        }

        let Some(rt) = self.render_target.as_ref() else {
            return;
        };
        let (
            Some(text_brush),
            Some(header_brush),
            Some(sel_brush),
            Some(hov_brush),
            Some(border_brush),
            Some(header_fmt),
            Some(item_fmt),
        ) = (
            self.text_brush.as_ref(),
            self.header_brush.as_ref(),
            self.selection_brush.as_ref(),
            self.hover_brush.as_ref(),
            self.border_brush.as_ref(),
            self.header_format.as_ref(),
            self.item_format.as_ref(),
        )
        else {
            return;
        };

        let clear_color = if self.supports_acrylic {
            D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }
        } else {
            let bg = parse_hex_color(&self.prefs.popup_background_color, (0.11, 0.11, 0.11));
            D2D1_COLOR_F {
                r: bg.r,
                g: bg.g,
                b: bg.b,
                a: 1.0,
            }
        };

        unsafe {
            let size = rt.GetSize();
            let width = size.width.max(LOGICAL_WIDTH);
            let height = size.height;

            rt.BeginDraw();
            rt.Clear(Some(&clear_color));

            // 1. Subtle outer border (only needed when DWM Acrylic frame is unavailable)
            if !self.supports_acrylic {
                let border_rect = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: 0.5,
                        top: 0.5,
                        right: (width - 0.5).max(1.0),
                        bottom: (height - 0.5).max(1.0),
                    },
                    radiusX: 8.0,
                    radiusY: 8.0,
                };
                rt.DrawRoundedRectangle(&border_rect, border_brush, 1.0, None);
            }

            // 2. Manglish header text
            if !manglish.is_empty() {
                self.utf16_scratch.clear();
                self.utf16_scratch.extend(manglish.encode_utf16());
                let header_rect = D2D_RECT_F {
                    left: PADDING + 8.0,
                    top: PADDING,
                    right: width - PADDING - 8.0,
                    bottom: PADDING + HEADER_HEIGHT,
                };
                rt.DrawText(
                    &self.utf16_scratch,
                    header_fmt,
                    &header_rect,
                    header_brush,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }

            // 3. Suggestion rows (matching PopupView.xaml ListViewItem)
            let row_h = row_height(self.prefs.popup_font_size);
            let mut y = PADDING + HEADER_HEIGHT + 4.0;
            for (idx, word) in suggestions.iter().take(7).enumerate() {
                let pill = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: PADDING + 4.0,
                        top: y + 2.0,
                        right: width - PADDING - 4.0,
                        bottom: y + row_h - 2.0,
                    },
                    radiusX: 4.0,
                    radiusY: 4.0,
                };

                if idx == selected_index {
                    rt.FillRoundedRectangle(&pill, sel_brush);
                    // WinUI 3 ListView selection indicator pill on the left edge
                    let indicator = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: PADDING + 4.0,
                            top: y + 9.0,
                            right: PADDING + 7.0,
                            bottom: y + row_h - 9.0,
                        },
                        radiusX: 1.5,
                        radiusY: 1.5,
                    };
                    rt.FillRoundedRectangle(&indicator, text_brush);
                } else if hover_index == Some(idx) {
                    rt.FillRoundedRectangle(&pill, hov_brush);
                }

                self.utf16_scratch.clear();
                self.utf16_scratch.extend(word.encode_utf16());
                let text_rect = D2D_RECT_F {
                    left: PADDING + 12.0,
                    top: y,
                    right: width - PADDING - 12.0,
                    bottom: y + row_h,
                };
                rt.DrawText(
                    &self.utf16_scratch,
                    item_fmt,
                    &text_rect,
                    text_brush,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                    DWRITE_MEASURING_MODE_NATURAL,
                );

                y += row_h;
            }

            if rt.EndDraw(None, None).is_err() {
                self.discard_device_resources();
            }
        }
    }

    pub fn row_at_physical_y(&self, phys_y: i32, item_count: usize) -> Option<usize> {
        let dip_y = phys_y as f32 * (96.0 / self.dpi.max(96.0));
        hit_test_row_with_font(dip_y, item_count, self.prefs.popup_font_size)
    }
}
