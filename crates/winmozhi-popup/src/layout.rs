use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

pub const LOGICAL_WIDTH: f32 = 200.0;
pub const LOGICAL_MAX_HEIGHT: f32 = 420.0;
pub const PADDING: f32 = 4.0;
pub const HEADER_HEIGHT: f32 = 26.0;
pub const ROW_HEIGHT: f32 = 36.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonitorBounds {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PopupRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

pub fn row_height(font_size: u32) -> f32 {
    (font_size as f32 + 18.0).max(ROW_HEIGHT)
}

pub fn logical_popup_height(item_count: usize) -> f32 {
    logical_popup_height_for_font(item_count, 16)
}

pub fn logical_popup_height_for_font(item_count: usize, font_size: u32) -> f32 {
    let visible_items = item_count.clamp(1, 7) as f32;
    let h = PADDING * 2.0 + HEADER_HEIGHT + 4.0 + visible_items * row_height(font_size);
    h.min(LOGICAL_MAX_HEIGHT)
}

pub fn parse_hex_color(hex: &str, fallback: (f32, f32, f32)) -> D2D1_COLOR_F {
    let s = hex.trim().trim_start_matches('#');
    if s.len() == 6 {
        if let Ok(val) = u32::from_str_radix(s, 16) {
            let r = ((val >> 16) & 0xFF) as f32 / 255.0;
            let g = ((val >> 8) & 0xFF) as f32 / 255.0;
            let b = (val & 0xFF) as f32 / 255.0;
            return D2D1_COLOR_F { r, g, b, a: 1.0 };
        }
    } else if s.len() == 8 {
        if let Ok(val) = u32::from_str_radix(s, 16) {
            let a = ((val >> 24) & 0xFF) as f32 / 255.0;
            let r = ((val >> 16) & 0xFF) as f32 / 255.0;
            let g = ((val >> 8) & 0xFF) as f32 / 255.0;
            let b = (val & 0xFF) as f32 / 255.0;
            return D2D1_COLOR_F { r, g, b, a };
        }
    }
    D2D1_COLOR_F {
        r: fallback.0,
        g: fallback.1,
        b: fallback.2,
        a: 1.0,
    }
}

/// Computes physical pixel bounds clamped inside the target monitor's work area.
pub fn compute_clamped_popup_rect(
    anchor_x: i32,
    anchor_y: i32,
    is_mouse_fallback: bool,
    scale_factor: f64,
    logical_height: f32,
    work: MonitorBounds,
) -> PopupRect {
    let scaled_w = (LOGICAL_WIDTH as f64 * scale_factor).round() as i32;
    let scaled_h = (logical_height as f64 * scale_factor).round() as i32;
    let pad = (5.0 * scale_factor).round() as i32;

    let mut final_x = anchor_x;
    let mut final_y = anchor_y;

    if is_mouse_fallback {
        final_x += (15.0 * scale_factor).round() as i32;
        final_y += (20.0 * scale_factor).round() as i32;
    } else {
        final_y += (6.0 * scale_factor).round() as i32;
    }

    if final_x + scaled_w > work.right {
        final_x = work.right - scaled_w - pad;
    }
    if final_x < work.left {
        final_x = work.left + pad;
    }

    if final_y + scaled_h > work.bottom {
        let flip_offset = if is_mouse_fallback { 10.0 } else { 28.0 };
        final_y = anchor_y - scaled_h - (flip_offset * scale_factor).round() as i32;
    }
    if final_y < work.top {
        final_y = work.top + pad;
    }

    PopupRect {
        x: final_x,
        y: final_y,
        width: scaled_w,
        height: scaled_h,
    }
}

pub fn hit_test_row(dip_y: f32, item_count: usize) -> Option<usize> {
    hit_test_row_with_font(dip_y, item_count, 16)
}

/// Hit-tests a DIP y-coordinate against visible suggestion rows.
pub fn hit_test_row_with_font(dip_y: f32, item_count: usize, font_size: u32) -> Option<usize> {
    let list_top = PADDING + HEADER_HEIGHT + 4.0;
    if dip_y < list_top {
        return None;
    }
    let idx = ((dip_y - list_top) / row_height(font_size)).floor() as usize;
    if idx < item_count {
        Some(idx)
    } else {
        None
    }
}