//! Primitive GDI per le parti disegnate a mano (tab, status bar, barra di ricerca, intestazione dell'explorer).
use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::Graphics::Gdi::*;

pub unsafe fn fill(dc: HDC, rect: &RECT, color: u32) {
    let brush = CreateSolidBrush(color);
    FillRect(dc, rect, brush);
    DeleteObject(brush);
}

pub unsafe fn frame(dc: HDC, rect: &RECT, color: u32) {
    let brush = CreateSolidBrush(color);
    FrameRect(dc, rect, brush);
    DeleteObject(brush);
}

pub unsafe fn text(dc: HDC, text: &str, rect: &RECT, color: u32, flags: DRAW_TEXT_FORMAT) {
    // DrawTextW con le ellissi legge il buffer anche quando la lunghezza è 0: con un Vec vuoto il puntatore non è valido.
    if text.is_empty() {
        return;
    }
    let mut text: Vec<u16> = text.encode_utf16().collect();
    let mut rect = *rect;
    SetTextColor(dc, color);
    DrawTextW(dc, text.as_mut_ptr(), text.len() as i32, &mut rect, flags | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX);
}

pub unsafe fn text_width(dc: HDC, text: &str) -> i32 {
    let text: Vec<u16> = text.encode_utf16().collect();
    let mut size = std::mem::zeroed();
    GetTextExtentPoint32W(dc, text.as_ptr(), text.len() as i32, &mut size);
    size.cx
}

/// Rettangolo con gli angoli arrotondati (`border-radius` della 1.x); `None` lascia vuoto lo sfondo o il bordo.
pub unsafe fn round_rect(dc: HDC, rect: &RECT, background: Option<u32>, border: Option<u32>, radius: i32) {
    let brush = background.map_or(GetStockObject(NULL_BRUSH), |color| CreateSolidBrush(color));
    let pen = border.or(background).map_or(GetStockObject(NULL_PEN), |color| CreatePen(PS_SOLID, 1, color));
    let (old_brush, old_pen) = (SelectObject(dc, brush), SelectObject(dc, pen));
    RoundRect(dc, rect.left, rect.top, rect.right, rect.bottom, radius * 2, radius * 2);
    SelectObject(dc, old_brush);
    SelectObject(dc, old_pen);
    if background.is_some() {
        DeleteObject(brush);
    }
    if border.or(background).is_some() {
        DeleteObject(pen);
    }
}

/// `value` pixel a 96 DPI portati ai DPI della finestra; una finestra non valida (DPI 0) vale 96.
pub fn scale(hwnd: windows_sys::Win32::Foundation::HWND, value: i32) -> i32 {
    // SAFETY: GetDpiForWindow accetta qualsiasi handle e restituisce 0 se non è valido.
    let dpi = unsafe { windows_sys::Win32::UI::HiDpi::GetDpiForWindow(hwnd) } as i32;
    value * if dpi == 0 { 96 } else { dpi } / 96
}
