//! Menu contestuali disegnati dall'app, come `ContextMenu.svelte` della versione Tauri: sfondo del pannello, bordo
//! arrotondato, voci alte 25 px con 10 px di margine, intestazioni di sezione in maiuscolo grigio da 11 px, voci
//! pericolose in rosso, suggerimento (scorciatoia) a destra. Un sottomenu non si apre di lato: come nella versione
//! Tauri sostituisce le voci, con "← Indietro" in fondo. Il menu di Windows non sa fare né il rosso né le sezioni.
use std::cell::{Cell, RefCell};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{SetFocus, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SPACE, VK_UP};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::dialogs::wide;
use crate::paint::{fill, frame, round_rect, text, text_width};
use crate::theme::Palette;

/// Bit da unire all'id di una voce di `explorer::popup_menu` per mostrarla in rosso; l'id restituito non lo contiene.
pub const DANGER: usize = 1 << 62;
const CLASS_NAME: &str = "SteroitorMenu";
const ITEM: i32 = 25;
const SECTION: i32 = 21;
const SEPARATOR: i32 = 9;
const PADDING: i32 = 4;
const MIN_WIDTH: i32 = 180;
const BACK: usize = usize::MAX;
/// DWMWA_WINDOW_CORNER_PREFERENCE / DWMWCP_ROUNDSMALL e DWMWA_BORDER_COLOR (Windows 11).
const CORNER_PREFERENCE: u32 = 33;
const ROUND_SMALL: i32 = 3;
const BORDER_COLOR: u32 = 34;

#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    Item { id: usize, label: String, hint: String, danger: bool },
    Section(String),
    Separator,
    /// Voce che sostituisce il menu con le sue voci.
    Sub(String, Vec<Entry>),
}

impl Entry {
    pub fn item(id: usize, label: impl Into<String>) -> Entry {
        Entry::Item { id, label: label.into(), hint: String::new(), danger: false }
    }

    pub fn hinted(id: usize, label: impl Into<String>, hint: impl Into<String>) -> Entry {
        Entry::Item { id, label: label.into(), hint: hint.into(), danger: false }
    }

    pub fn danger(id: usize, label: impl Into<String>) -> Entry {
        Entry::Item { id, label: label.into(), hint: String::new(), danger: true }
    }

    fn actionable(&self) -> bool {
        matches!(self, Entry::Item { .. } | Entry::Sub(..))
    }

    fn height(&self) -> i32 {
        match self {
            Entry::Section(_) => SECTION,
            Entry::Separator => SEPARATOR,
            _ => ITEM,
        }
    }

    fn label(&self) -> String {
        match self {
            Entry::Item { label, .. } => label.clone(),
            Entry::Section(label) => label.to_uppercase(),
            Entry::Sub(label, _) => format!("{label} ›"),
            Entry::Separator => String::new(),
        }
    }
}

/// Le voci di `explorer::popup_menu`: id 0 separatore, `usize::MAX` sezione, bit `DANGER` voce in rosso.
pub fn from_pairs(entries: &[(usize, &str)]) -> Vec<Entry> {
    entries
        .iter()
        .map(|&(id, label)| match id {
            0 => Entry::Separator,
            usize::MAX => Entry::Section(label.to_owned()),
            id if id & DANGER != 0 => Entry::danger(id & !DANGER, label),
            // "Voce<TAB>scorciatoia", come nei menu di Windows.
            id => match label.split_once('\t') {
                Some((label, hint)) => Entry::hinted(id, label, hint),
                None => Entry::item(id, label),
            },
        })
        .collect()
}

struct State {
    palette: Palette,
    font: HFONT,
    section_font: HFONT,
    /// Menu aperti uno dentro l'altro: l'ultimo è quello mostrato.
    stack: Vec<Vec<Entry>>,
    hot: Option<usize>,
    done: Option<usize>,
    /// Il bordo lo disegna DWM (Windows 11); altrimenti lo disegna `paint`.
    dwm_border: bool,
    /// Bordo inferiore (schermo) di un menu aperto sopra il puntatore: resta fermo quando le voci cambiano.
    bottom: Option<i32>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    static STYLE: Cell<Option<(Palette, HFONT)>> = const { Cell::new(None) };
}

/// Colori e font dei menu; l'app li imposta all'avvio e a ogni cambio di DPI.
pub fn set_style(palette: &Palette, font: HFONT) {
    STYLE.with(|style| style.set(Some((*palette, font))));
}

fn scale(hwnd: HWND, value: i32) -> i32 {
    // SAFETY: finestra valida o nulla (DPI di sistema).
    value * unsafe { GetDpiForWindow(hwnd) }.max(96) as i32 / 96
}

fn shown(state: &State) -> Vec<Entry> {
    let mut entries = state.stack.last().cloned().unwrap_or_default();
    if state.stack.len() > 1 {
        entries.push(Entry::Separator);
        entries.push(Entry::item(BACK, "← Indietro"));
    }
    entries
}

/// Larghezza e altezza del menu (pixel reali) per le voci mostrate.
unsafe fn measure(hwnd: HWND, state: &State, entries: &[Entry]) -> (i32, i32) {
    let s = |value| scale(hwnd, value);
    let dc = GetDC(hwnd);
    let mut width = s(MIN_WIDTH) - 2 * s(PADDING);
    for entry in entries {
        let font = if matches!(entry, Entry::Section(_)) { state.section_font } else { state.font };
        let previous = SelectObject(dc, font);
        let mut needed = text_width(dc, &entry.label()) + 2 * s(10);
        if let Entry::Item { hint, .. } = entry {
            if !hint.is_empty() {
                needed += s(24) + text_width(dc, hint);
            }
        }
        SelectObject(dc, previous);
        width = width.max(needed);
    }
    ReleaseDC(hwnd, dc);
    let height: i32 = entries.iter().map(|entry| s(entry.height())).sum();
    (width + 2 * s(PADDING) + 2, height + 2 * s(PADDING) + 2)
}

fn entry_at(hwnd: HWND, entries: &[Entry], y: i32) -> Option<usize> {
    let mut top = scale(hwnd, PADDING) + 1;
    for (index, entry) in entries.iter().enumerate() {
        let bottom = top + scale(hwnd, entry.height());
        if y >= top && y < bottom {
            return entry.actionable().then_some(index);
        }
        top = bottom;
    }
    None
}

unsafe fn paint(hwnd: HWND, state: &State) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let target = BeginPaint(hwnd, &mut ps);
    let mut client = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    GetClientRect(hwnd, &mut client);
    let dc = CreateCompatibleDC(target);
    let bitmap = CreateCompatibleBitmap(target, client.right.max(1), client.bottom.max(1));
    let old_bitmap = SelectObject(dc, bitmap);
    let s = |value| scale(hwnd, value);
    let palette = &state.palette;
    fill(dc, &client, palette.panel);
    if !state.dwm_border {
        frame(dc, &client, palette.border);
    }
    SetBkMode(dc, TRANSPARENT as i32);
    let previous = SelectObject(dc, state.font);
    let entries = shown(state);
    let (left, right) = (s(PADDING) + 1, client.right - s(PADDING) - 1);
    let mut top = s(PADDING) + 1;
    for (index, entry) in entries.iter().enumerate() {
        let bottom = top + s(entry.height());
        let row = RECT { left, top, right, bottom };
        let inner = RECT { left: left + s(10), right: right - s(10), ..row };
        match entry {
            Entry::Separator => {
                let middle = (top + bottom) / 2;
                fill(dc, &RECT { left, top: middle, right, bottom: middle + 1 }, palette.border);
            }
            Entry::Section(_) => {
                SelectObject(dc, state.section_font);
                text(dc, &entry.label(), &RECT { top: top + s(4), bottom: bottom - s(2), ..inner }, palette.muted, DT_LEFT | DT_END_ELLIPSIS);
                SelectObject(dc, state.font);
            }
            Entry::Item { hint, danger, .. } => {
                if state.hot == Some(index) {
                    round_rect(dc, &row, Some(palette.hover), None, s(4));
                }
                if !hint.is_empty() {
                    text(dc, hint, &inner, palette.muted, DT_RIGHT);
                }
                text(dc, &entry.label(), &inner, if *danger { palette.danger } else { palette.fg }, DT_LEFT | DT_END_ELLIPSIS);
            }
            Entry::Sub(..) => {
                if state.hot == Some(index) {
                    round_rect(dc, &row, Some(palette.hover), None, s(4));
                }
                text(dc, &entry.label(), &inner, palette.fg, DT_LEFT | DT_END_ELLIPSIS);
            }
        }
        top = bottom;
    }
    SelectObject(dc, previous);
    BitBlt(target, 0, 0, client.right, client.bottom, dc, 0, 0, SRCCOPY);
    SelectObject(dc, old_bitmap);
    DeleteObject(bitmap);
    DeleteDC(dc);
    EndPaint(hwnd, &ps);
}

/// Sceglie la voce `index` del menu mostrato: un sottomenu o "← Indietro" cambiano le voci, una voce chiude.
unsafe fn choose(hwnd: HWND, index: usize) {
    let resize = STATE.with(|state| {
        let mut state = state.borrow_mut();
        let state = state.as_mut()?;
        match shown(state).get(index)? {
            Entry::Item { id: BACK, .. } => {
                state.stack.pop();
            }
            Entry::Item { id, .. } => {
                state.done = Some(*id);
                return None;
            }
            Entry::Sub(_, entries) => state.stack.push(entries.clone()),
            _ => return None,
        }
        let entries = shown(state);
        state.hot = entries.iter().position(Entry::actionable);
        let (width, height) = measure(hwnd, state, &entries);
        Some((width, height, state.bottom))
    });
    if let Some((width, height, bottom)) = resize {
        let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        GetWindowRect(hwnd, &mut rect);
        SetWindowPos(hwnd, std::ptr::null_mut(), rect.left, bottom.map_or(rect.top, |bottom| bottom - height), width, height, SWP_NOZORDER | SWP_NOACTIVATE);
        InvalidateRect(hwnd, std::ptr::null(), 0);
    }
}

/// Frecce: la voce attiva successiva o precedente, saltando sezioni e separatori, in giro come nella versione Tauri.
fn step(state: &mut State, forward: bool) {
    let entries = shown(state);
    let actionable: Vec<usize> = entries.iter().enumerate().filter(|(_, entry)| entry.actionable()).map(|(index, _)| index).collect();
    if actionable.is_empty() {
        return;
    }
    let position = state.hot.and_then(|hot| actionable.iter().position(|&index| index == hot));
    let next = match (position, forward) {
        (None, true) => 0,
        (None, false) => actionable.len() - 1,
        (Some(position), true) => (position + 1) % actionable.len(),
        (Some(position), false) => (position + actionable.len() - 1) % actionable.len(),
    };
    state.hot = Some(actionable[next]);
}

unsafe extern "system" fn menu_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
    match message {
        WM_PAINT => {
            STATE.with(|state| {
                if let Some(state) = state.borrow().as_ref() {
                    paint(hwnd, state);
                }
            });
            0
        }
        WM_ERASEBKGND => 1,
        WM_MOUSEMOVE => {
            let changed = STATE.with(|state| {
                let mut state = state.borrow_mut();
                let state = state.as_mut()?;
                let hot = entry_at(hwnd, &shown(state), y);
                (hot.is_some() && hot != state.hot).then(|| state.hot = hot)
            });
            if changed.is_some() {
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            0
        }
        WM_LBUTTONUP => {
            let index = STATE.with(|state| state.borrow().as_ref().and_then(|state| entry_at(hwnd, &shown(state), y)));
            if let Some(index) = index {
                choose(hwnd, index);
            }
            0
        }
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_ACTIVATE if (wparam & 0xFFFF) as u32 == WA_INACTIVE => {
            // Un clic fuori chiude, come nella versione Tauri.
            STATE.with(|state| {
                if let Some(state) = state.borrow_mut().as_mut() {
                    state.done.get_or_insert(0);
                }
            });
            0
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

fn window(owner: HWND) -> HWND {
    thread_local! {
        static WINDOW: Cell<HWND> = const { Cell::new(std::ptr::null_mut()) };
    }
    WINDOW.with(|cell| {
        if !cell.get().is_null() {
            return cell.get();
        }
        let class_name = wide(CLASS_NAME);
        // SAFETY: classe e finestra create una volta e riusate per tutta la vita dell'app.
        let hwnd = unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let class = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_DROPSHADOW,
                lpfnWndProc: Some(menu_proc),
                hInstance: instance,
                hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
                lpszClassName: class_name.as_ptr(),
                ..std::mem::zeroed()
            };
            RegisterClassExW(&class);
            CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST, class_name.as_ptr(), std::ptr::null(), WS_POPUP, 0, 0, 0, 0, owner, std::ptr::null_mut(), instance, std::ptr::null())
        };
        cell.set(hwnd);
        hwnd
    })
}

/// Mostra il menu al puntatore (sopra il puntatore con `above`, come il menu VCS della status bar);
/// l'id della voce scelta, 0 se chiuso senza scegliere.
pub fn show(owner: HWND, entries: Vec<Entry>, above: bool) -> usize {
    let Some((palette, font)) = STYLE.with(Cell::get) else { return 0 };
    let hwnd = window(owner);
    // SAFETY: finestra del menu mostrata e nascosta qui; il ciclo dei messaggi finisce quando il menu si chiude.
    unsafe {
        let mut metrics: LOGFONTW = std::mem::zeroed();
        GetObjectW(font, std::mem::size_of::<LOGFONTW>() as i32, (&mut metrics as *mut LOGFONTW).cast());
        metrics.lfHeight = -scale(owner, 11);
        let section_font = CreateFontIndirectW(&metrics);
        let color = palette.border;
        let dwm_border = DwmSetWindowAttribute(hwnd, BORDER_COLOR, (&color as *const u32).cast(), 4) == 0;
        DwmSetWindowAttribute(hwnd, CORNER_PREFERENCE, (&ROUND_SMALL as *const i32).cast(), 4);
        let mut state = State { palette, font, section_font, stack: vec![entries], hot: None, done: None, dwm_border, bottom: None };
        let shown_entries = shown(&state);
        state.hot = shown_entries.iter().position(Entry::actionable);
        let (width, height) = measure(hwnd, &state, &shown_entries);
        STATE.with(|slot| *slot.borrow_mut() = Some(state));

        let mut point = POINT { x: 0, y: 0 };
        GetCursorPos(&mut point);
        let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(monitor, &mut info);
        let work = info.rcWork;
        let x = point.x.min(work.right - width).max(work.left);
        let y = if above { point.y - height } else { point.y.min(work.bottom - height) }.max(work.top);
        STATE.with(|state| {
            if let Some(state) = state.borrow_mut().as_mut() {
                state.bottom = above.then_some(y + height);
            }
        });
        SetWindowPos(hwnd, HWND_TOPMOST, x, y, width, height, SWP_SHOWWINDOW);
        SetForegroundWindow(hwnd);
        SetFocus(hwnd);
        InvalidateRect(hwnd, std::ptr::null(), 0);

        let mut msg: MSG = std::mem::zeroed();
        let chosen = loop {
            if let Some(done) = STATE.with(|state| state.borrow().as_ref().and_then(|state| state.done)) {
                break done;
            }
            if GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) <= 0 {
                // WM_QUIT arrivato col menu aperto: va rimesso in coda per il ciclo principale.
                PostQuitMessage(0);
                break 0;
            }
            if matches!(msg.message, WM_KEYDOWN | WM_SYSKEYDOWN) {
                let key = msg.wParam as u16;
                match key {
                    VK_ESCAPE => break 0,
                    VK_UP | VK_DOWN => {
                        STATE.with(|state| {
                            if let Some(state) = state.borrow_mut().as_mut() {
                                step(state, key == VK_DOWN);
                            }
                        });
                        InvalidateRect(hwnd, std::ptr::null(), 0);
                    }
                    VK_RETURN | VK_SPACE | VK_RIGHT => {
                        let hot = STATE.with(|state| state.borrow().as_ref().and_then(|state| state.hot.filter(|&hot| key != VK_RIGHT || matches!(shown(state).get(hot), Some(Entry::Sub(..))))));
                        if let Some(hot) = hot {
                            choose(hwnd, hot);
                        }
                    }
                    VK_LEFT => {
                        let back = STATE.with(|state| state.borrow().as_ref().filter(|state| state.stack.len() > 1).map(|state| shown(state).len() - 1));
                        if let Some(back) = back {
                            choose(hwnd, back);
                        }
                    }
                    _ => {}
                }
                continue;
            }
            // I clic fuori dal menu lo chiudono; quello sul menu arriva alla sua finestra.
            if matches!(msg.message, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_NCLBUTTONDOWN | WM_NCRBUTTONDOWN) && msg.hwnd != hwnd {
                break 0;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        };
        let state = STATE.with(|slot| slot.borrow_mut().take());
        ShowWindow(hwnd, SW_HIDE);
        SetForegroundWindow(owner);
        if let Some(state) = state {
            DeleteObject(state.section_font);
        }
        chosen
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_separators_sections_and_danger_items() {
        let entries = from_pairs(&[(1, "Apri\tCtrl+O"), (0, ""), (usize::MAX, "Reset"), (2 | DANGER, "Elimina")]);
        assert_eq!(entries, vec![Entry::hinted(1, "Apri", "Ctrl+O"), Entry::Separator, Entry::Section("Reset".into()), Entry::danger(2, "Elimina")]);
        assert_eq!(Entry::Section("Branch locali".into()).label(), "BRANCH LOCALI");
        assert!(!Entry::Separator.actionable() && !Entry::Section(String::new()).actionable());
    }

    #[test]
    fn arrows_skip_sections_and_wrap() {
        let entries = vec![Entry::Section("a".into()), Entry::item(1, "x"), Entry::Separator, Entry::item(2, "y")];
        let mut state = State { palette: crate::theme::system_palette(), font: std::ptr::null_mut(), section_font: std::ptr::null_mut(), stack: vec![entries], hot: Some(1), done: None, dwm_border: false, bottom: None };
        step(&mut state, true);
        assert_eq!(state.hot, Some(3));
        step(&mut state, true);
        assert_eq!(state.hot, Some(1));
        step(&mut state, false);
        assert_eq!(state.hot, Some(3));
        state.stack.push(vec![Entry::item(5, "z")]);
        assert_eq!(shown(&state).last(), Some(&Entry::item(BACK, "← Indietro")));
    }
}
