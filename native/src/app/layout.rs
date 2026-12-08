//! Geometria della finestra principale e disegno di barre, tab e pannelli.
use super::*;

impl App {
    /// Barra dei progetti: c'è solo con due o più progetti, come nella 1.x.
    pub(super) fn bar_width(&self) -> i32 {
        if self.projects.borrow().len() >= 2 {
            self.scale(PROJECT_BAR)
        } else {
            0
        }
    }

    /// Barra dei progetti, a sinistra di tutto, per l'intera altezza.
    pub(super) fn bar_rect(&self) -> RECT {
        RECT { left: 0, top: 0, right: self.bar_width(), bottom: self.client_rect().bottom }
    }

    pub(super) fn main_top(&self) -> i32 {
        self.scale(TOP_BAR)
    }

    pub(super) fn top_bar_rect(&self) -> RECT {
        RECT { left: self.bar_width(), top: 0, right: self.client_rect().right, bottom: self.main_top() }
    }

    /// Fondo della barra delle tab, dove inizia l'editor (o la barra di ricerca).
    pub(super) fn tabs_bottom(&self) -> i32 {
        self.main_top() + self.scale(TAB_HEIGHT)
    }

    /// Bordo destro dell'explorer in pixel reali; con l'explorer nascosto, quello della barra dei progetti.
    pub(super) fn explorer_edge(&self) -> i32 {
        if self.explorer_visible.get() {
            self.bar_width() + self.scale(self.explorer_width.get().max(EXPLORER_MIN))
        } else {
            self.bar_width()
        }
    }

    pub(super) fn editor_left(&self) -> i32 {
        if self.explorer_visible.get() {
            self.explorer_edge() + self.scale(SPLITTER)
        } else {
            self.bar_width()
        }
    }

    pub(super) fn layout(&self) {
        let client = self.client_rect();
        let tab = self.tabs_bottom();
        let panel = self.panel_rect();
        let bottom = panel.top;
        let left = self.editor_left();
        let find_height = self.scale(self.find.height());
        let tree_top = self.main_top() + self.scale(EXPLORER_HEADER);
        // SAFETY: finestre valide create da questo thread.
        unsafe {
            let tree = self.explorer_visible.get() && self.explorer.root().is_some();
            let editor = !self.is_empty_state();
            ShowWindow(self.sci.hwnd, if editor { SW_SHOW } else { SW_HIDE });
            ShowWindow(self.explorer.hwnd(), if tree { SW_SHOW } else { SW_HIDE });
            MoveWindow(self.explorer.hwnd(), self.bar_width(), tree_top, self.explorer_edge() - self.bar_width(), (bottom - tree_top).max(0), 1);
            MoveWindow(self.sci.hwnd, left, tab + find_height, (client.right - left - self.right_strip()).max(0), (bottom - tab - find_height).max(0), 1);
            let minimap_width = self.scale(minimap::WIDTH);
            ShowWindow(self.minimap.sci.hwnd, if self.minimap_on.get() && editor { SW_SHOW } else { SW_HIDE });
            MoveWindow(self.minimap.sci.hwnd, client.right - minimap_width, tab + find_height, minimap_width, (bottom - tab - find_height).max(0), 1);
            InvalidateRect(self.hwnd, std::ptr::null(), 0);
        }
        self.find.layout(RECT { left, top: tab, right: client.right, bottom: tab + find_height }, |value| self.scale(value));
        self.panel.layout(panel, |value| self.scale(value));
        let mut tool: TTTOOLINFOW = unsafe { std::mem::zeroed() };
        tool.cbSize = std::mem::size_of::<TTTOOLINFOW>() as u32;
        tool.hwnd = self.hwnd;
        tool.rect = self.bar_rect();
        // SAFETY: struttura locale valida per la chiamata.
        unsafe { SendMessageW(self.tooltip, TTM_NEWTOOLRECTW, 0, &tool as *const _ as isize) };
    }

    pub(super) fn invalidate(&self) {
        // SAFETY: finestra valida.
        unsafe { InvalidateRect(self.hwnd, std::ptr::null(), 0) };
    }

    pub(super) fn refresh(&self) {
        let title = {
            let docs = self.docs.borrow();
            docs.get(self.active.get()).filter(|doc| !doc.placeholder).map_or_else(|| "Steroitor".to_string(), |doc| format!("{}{} — Steroitor", if doc.dirty { "● " } else { "" }, doc.name()))
        };
        let title = wide(&title);
        // SAFETY: finestra valida, stringa terminata da zero.
        unsafe { SetWindowTextW(self.hwnd, title.as_ptr()) };
        self.invalidate();
    }

    pub(super) fn client_rect(&self) -> RECT {
        let mut client = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        // SAFETY: finestra valida.
        unsafe { GetClientRect(self.hwnd, &mut client) };
        client
    }

    pub(super) fn status_rect(&self) -> RECT {
        let client = self.client_rect();
        RECT { left: self.bar_width(), top: client.bottom - self.scale(STATUS_HEIGHT), ..client }
    }

    pub(super) fn splitter_rect(&self) -> Option<RECT> {
        let edge = self.explorer_edge();
        self.explorer_visible.get().then(|| RECT { left: edge, top: self.main_top(), right: edge + self.scale(SPLITTER), bottom: self.panel_rect().top })
    }

    pub(super) fn header_rect(&self) -> RECT {
        RECT { left: self.bar_width(), top: self.main_top(), right: self.explorer_edge(), bottom: self.main_top() + self.scale(EXPLORER_HEADER) }
    }

    pub(super) fn find_rect(&self) -> RECT {
        let top = self.tabs_bottom();
        RECT { left: self.editor_left(), top, right: self.client_rect().right, bottom: top + self.scale(self.find.height()) }
    }

    pub(super) fn paint(&self) {
        // SAFETY: disegno GDI su un bitmap in memoria, poi copiato; WS_CLIPCHILDREN protegge i controlli figli.
        unsafe {
            let mut paint: PAINTSTRUCT = std::mem::zeroed();
            let target = BeginPaint(self.hwnd, &mut paint);
            let client = self.client_rect();
            let dc = CreateCompatibleDC(target);
            let bitmap = CreateCompatibleBitmap(target, client.right.max(1), client.bottom.max(1));
            let previous_bitmap = SelectObject(dc, bitmap);
            let previous_font = SelectObject(dc, self.font.get());
            SetBkMode(dc, TRANSPARENT as i32);
            fill(dc, &client, self.palette.panel);
            self.paint_projects(dc);
            self.paint_top_bar(dc);
            if self.explorer_visible.get() {
                self.paint_header(dc);
            }
            if let Some(splitter) = self.splitter_rect() {
                fill(dc, &splitter, self.palette.panel);
                fill(dc, &RECT { left: splitter.left, right: splitter.left + 1, ..splitter }, self.palette.border);
            }
            self.paint_tabs(dc, &client);
            if self.is_empty_state() {
                self.paint_empty_state(dc);
            }
            if self.find.is_open() {
                self.find.paint(dc, self.find_rect(), &self.palette, |value| self.scale(value));
            }
            if self.panel.visible.get() {
                self.panel.paint(dc, self.panel_rect(), &self.palette, &self.fonts.get(), |value| self.scale(value));
                SelectObject(dc, self.font.get());
            }
            self.paint_ruler(dc);
            self.paint_status(dc);
            BitBlt(target, 0, 0, client.right, client.bottom, dc, 0, 0, SRCCOPY);
            SelectObject(dc, previous_font);
            SelectObject(dc, previous_bitmap);
            DeleteObject(bitmap);
            DeleteDC(dc);
            EndPaint(self.hwnd, &paint);
        }
    }

    /// Barra in alto: Nuovo, Apri, Apri cartella, Clona, Nuovo progetto … ▶ Esegui, Impostazioni, Explorer, Pannello.
    unsafe fn paint_top_bar(&self, dc: HDC) {
        let palette = &self.palette;
        let rect = self.top_bar_rect();
        Self::strip(dc, rect, palette);
        let pointer = self.pointer.get();
        let mut buttons = Vec::new();
        let mut place = |dc: HDC, left: i32, label: &str, button: TopButton, on: bool| -> RECT {
            let area = RECT { left, top: rect.top + self.scale(4), right: left + text_width(dc, label) + self.scale(16), bottom: rect.bottom - self.scale(4) };
            if pointer.is_some_and(|(x, y)| contains(&area, x, y)) {
                fill(dc, &area, palette.hover);
            }
            text(dc, label, &area, if on { palette.accent } else { palette.fg }, DT_CENTER);
            buttons.push((area, button));
            area
        };
        let mut left = rect.left + self.scale(6);
        for (label, button) in [("Nuovo", TopButton::New), ("Apri", TopButton::Open), ("Apri cartella", TopButton::OpenFolder), ("Clona", TopButton::Clone), ("Nuovo progetto", TopButton::NewProject)] {
            left = place(dc, left, label, button, false).right + self.scale(2);
        }
        let entries = [("▶ Esegui", TopButton::Run, false), ("Impostazioni", TopButton::Settings, false), ("Explorer", TopButton::Explorer, self.explorer_visible.get()), ("Pannello", TopButton::Panel, self.panel.visible.get())];
        let width: i32 = entries.iter().map(|(label, _, _)| text_width(dc, label) + self.scale(18)).sum();
        let mut left = rect.right - self.scale(6) - width;
        for (label, button, on) in entries {
            left = place(dc, left, label, button, on).right + self.scale(2);
        }
        *self.top_buttons.borrow_mut() = buttons;
    }

    pub(super) fn panel_height(&self) -> i32 {
        if !self.panel.visible.get() {
            return 0;
        }
        let available = self.status_rect().top - self.tabs_bottom() - self.scale(EDITOR_MIN);
        self.scale(self.panel.height.get()).clamp(self.scale(panel::HEADER + 60), available.max(self.scale(panel::HEADER + 60)))
    }

    pub(super) fn panel_rect(&self) -> RECT {
        let status = self.status_rect();
        RECT { top: status.top - self.panel_height(), bottom: status.top, ..status }
    }

    pub(super) fn panel_splitter_at(&self, x: i32, y: i32) -> Option<panel::Split> {
        self.panel.splitter_at(self.panel_rect(), x, y, |value| self.scale(value))
    }

    pub(super) fn over_panel_splitter(&self, y: i32) -> bool {
        self.panel.visible.get() && (y - self.panel_rect().top).abs() <= self.scale(3)
    }

    pub(super) fn tab_at(&self, x: i32, y: i32) -> Option<(usize, bool)> {
        let tabs = self.tabs.borrow();
        let index = tabs.iter().position(|(tab, _)| contains(tab, x, y))?;
        Some((index, contains(&tabs[index].1, x, y)))
    }
}
