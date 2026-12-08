//! Procedura della finestra principale: smista i messaggi di Windows ai metodi di App.
use super::*;

pub(super) fn point(lparam: LPARAM) -> (i32, i32) {
    ((lparam & 0xFFFF) as i16 as i32, ((lparam >> 16) & 0xFFFF) as i16 as i32)
}

pub(super) unsafe extern "system" fn window_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let Some(app) = app() else { return DefWindowProcW(hwnd, message, wparam, lparam) };
    let asynchronous = matches!(message, WM_GIT_EVENT | WM_FILES_CHANGED | WM_OPEN_PENDING | WM_TIMER | plugins::WM_PLUGIN_EVENT | crate::compare::WM_COMPARE_OPEN);
    if asynchronous && crate::modal::defer(hwnd, message, wparam, lparam) {
        return 0;
    }
    match message {
        WM_SIZE => {
            app.layout();
            0
        }
        WM_PAINT => {
            app.paint();
            0
        }
        WM_ERASEBKGND => 1,
        WM_SETFOCUS => {
            app.focus_editor();
            0
        }
        WM_SETCURSOR if (lparam & 0xFFFF) as u32 == HTCLIENT && wparam as HWND == hwnd => {
            if app.set_cursor() {
                1
            } else {
                DefWindowProcW(hwnd, message, wparam, lparam)
            }
        }
        WM_LBUTTONDOWN => {
            let (x, y) = point(lparam);
            app.on_click(x, y);
            0
        }
        WM_MOUSEMOVE => {
            let (x, y) = point(lparam);
            app.on_mouse_move(x, y);
            0
        }
        WM_MOUSELEAVE => {
            app.tracking.set(false);
            if app.pointer.take().is_some() {
                app.invalidate();
            }
            0
        }
        WM_LBUTTONDBLCLK => {
            // Doppio clic sullo spazio vuoto della barra delle tab: un file nuovo, come nella 1.x.
            let (x, y) = point(lparam);
            let strip = y >= app.main_top() && y < app.tabs_bottom() && x >= app.editor_left();
            if strip && app.tab_at(x, y).is_none() {
                app.new_document();
            } else {
                app.on_click(x, y);
            }
            0
        }
        WM_LBUTTONUP => {
            if app.dragging.replace(false) | app.dragging_panel.replace(false) | app.dragging_split.take().is_some() | app.tab_drag.take().is_some() {
                ReleaseCapture();
            }
            0
        }
        WM_MBUTTONUP => {
            let (x, y) = point(lparam);
            if let Some(index) = app.project_at(x, y) {
                app.close_project(index);
            } else if let Some(panel::ConsoleTarget::Terminal(id)) = app.panel.visible.get().then(|| app.panel.console_target_at(x, y)).flatten() {
                app.close_terminal(id);
            } else if let Some((index, _)) = app.tab_at(x, y) {
                app.close(index);
            }
            0
        }
        WM_NOTIFY => {
            let header = &*(lparam as *const NMHDR);
            if header.hwndFrom == app.sci.hwnd {
                app.on_notify(&*(lparam as *const Notification));
                return 0;
            }
            if app.panel.preview_pane(header.hwndFrom) {
                if header.code == SCN_UPDATEUI {
                    crate::side_by_side::sync_scroll([&app.panel.preview[0], &app.panel.preview[1]], header.hwndFrom);
                }
                return 0;
            }
            if header.hwndFrom == app.explorer.hwnd() && header.code == NM_CUSTOMDRAW {
                let draw = &mut *(lparam as *mut NMTVCUSTOMDRAW);
                return match draw.nmcd.dwDrawStage {
                    CDDS_PREPAINT => CDRF_NOTIFYITEMDRAW as LRESULT,
                    CDDS_ITEMPREPAINT => {
                        // Sempre un colore esplicito: sulla voce selezionata il tema scuro metterebbe il testo scuro sul blu.
                        draw.clrText = app.git_color(draw.nmcd.lItemlParam).unwrap_or(app.palette.fg);
                        // Selezione blu come nella 1.x (piena col focus): il tema la disegnerebbe grigia.
                        if draw.nmcd.uItemState & CDIS_SELECTED != 0 {
                            draw.nmcd.uItemState &= !(CDIS_SELECTED | CDIS_FOCUS);
                            let focused = GetFocus() == app.explorer.hwnd();
                            draw.clrTextBk = if focused { app.palette.selection } else { app.palette.selection_match };
                        }
                        CDRF_DODEFAULT as LRESULT
                    }
                    _ => CDRF_DODEFAULT as LRESULT,
                };
            }
            if header.hwndFrom == app.explorer.hwnd() {
                // Il menu e le conferme dell'explorer girano un ciclo di messaggi: i repository non restano in prestito.
                let roots: Vec<PathBuf> = app.repos.borrow().iter().map(|repo| repo.root.clone()).collect();
                let in_repo = |path: &Path| roots.iter().any(|root| crate::git::is_within(path, root));
                let (result, action) = app.explorer.on_notify(hwnd, header, lparam, &in_repo);
                if let Some(action) = action {
                    app.on_explorer_action(action);
                }
                return result;
            }
            0
        }
        WM_COMMAND => {
            let notification = ((wparam >> 16) & 0xFFFF) as u32;
            if app.panel.is_filter(lparam as HWND) && notification == EN_CHANGE {
                SetTimer(hwnd, LOG_FILTER_TIMER, LOG_FILTER_DELAY_MS, None);
            }
            if lparam as HWND == app.panel.message && notification == EN_CHANGE {
                InvalidateRect(hwnd, &app.panel_rect(), 0);
            }
            // Il bordo dei campi del pannello diventa del colore d'accento col focus, come nella 1.x.
            if (lparam as HWND == app.panel.message || app.panel.is_filter(lparam as HWND)) && matches!(notification, EN_SETFOCUS | EN_KILLFOCUS) {
                InvalidateRect(hwnd, &app.panel_rect(), 0);
            }
            if lparam as HWND == app.find.find && notification == EN_CHANGE {
                app.find.search(&app.sci, true, true);
                app.invalidate();
            }
            0
        }
        WM_CTLCOLOREDIT => {
            let dc = wparam as HDC;
            SetTextColor(dc, app.palette.fg);
            SetBkColor(dc, app.palette.editor);
            app.edit_brush as LRESULT
        }
        WM_CONTEXTMENU if wparam as HWND == app.sci.hwnd => {
            let point = POINT { x: (lparam & 0xFFFF) as i16 as i32, y: ((lparam >> 16) & 0xFFFF) as i16 as i32 };
            app.editor_menu(point, false);
            0
        }
        crate::compare::WM_COMPARE_OPEN => {
            if let Some(path) = app.compare.take_open_request() {
                app.open(&path);
                // Apre alla prima modifica, come "Apri nell'editor" della 1.x.
                app.update_markers();
                let line = app.sci.call(SCI_MARKERNEXT, 0, 0b111);
                if line >= 0 {
                    app.sci.call(SCI_GOTOLINE, line as usize, 0);
                    app.center_line(line as usize);
                }
            }
            0
        }
        WM_DROPFILES => {
            app.on_drop(wparam as HDROP);
            0
        }
        WM_GIT_EVENT => {
            app.on_git_events();
            0
        }
        WM_TERMINAL_OUTPUT => {
            app.with_terminal(wparam as u32, Terminal::on_output);
            0
        }
        WM_TERMINAL_EXIT => {
            app.with_terminal(wparam as u32, |terminal| terminal.on_exit(lparam as u32));
            app.invalidate();
            0
        }
        WM_COMMAND_LOGGED => {
            app.panel.append_console(&app.worker.take_log());
            0
        }
        WM_LIST_PAINT => {
            let row = &*(lparam as *const RowPaint);
            let (palette, font, scale) = (&app.palette, &app.fonts.get(), |value| app.scale(value));
            if row.list == app.panel.log.hwnd {
                app.panel.paint_log_row(row, palette, font, scale);
            } else if row.list == app.panel.branches.hwnd {
                app.panel.paint_branch_row(row, palette, font, scale);
            } else if row.list == app.panel.details.hwnd {
                app.panel.paint_detail_row(row, palette, font, scale);
            } else {
                app.panel.paint_file_row(row, palette, font, scale);
            }
            0
        }
        WM_LIST_EVENT => {
            let (event, index) = decode_event(lparam);
            app.on_list_event(wparam as HWND, event, index);
            0
        }
        WM_TIMER if wparam == MARKER_TIMER => {
            KillTimer(hwnd, MARKER_TIMER);
            app.update_markers();
            0
        }
        WM_TIMER if wparam == LOG_FILTER_TIMER => {
            KillTimer(hwnd, LOG_FILTER_TIMER);
            if let Some(root) = app.panel.root.borrow().clone() {
                app.load_log(&root);
            }
            0
        }
        WM_TIMER if wparam == plugins::COMPLETION_TIMER => {
            app.with_plugins(|plugins, sci, settings, path| plugins.complete(sci, settings, path, false));
            0
        }
        WM_TIMER if wparam == plugins::CHECK_TIMER => {
            app.with_plugins(|plugins, sci, settings, path| plugins.check(sci, settings, path));
            0
        }
        plugins::WM_PLUGIN_EVENT => {
            let mut problems = Vec::new();
            app.with_plugins(|plugins, sci, settings, path| problems = plugins.on_event(sci, settings, path));
            app.panel.append_console(&problems);
            match app.plugins.take_navigation() {
                Some(Some((path, position))) => app.navigate(&path, position),
                Some(None) => app.local_declaration(),
                None => {}
            }
            0
        }
        crate::definition_link::WM_EDITOR_LINK => app.on_editor_link(wparam, lparam),
        WM_MINIMAP_LINE => {
            app.center_line(wparam);
            0
        }
        WM_FILES_CHANGED => {
            app.on_files_changed();
            0
        }
        WM_DPICHANGED => {
            let suggested = &*(lparam as *const RECT);
            SetWindowPos(hwnd, std::ptr::null_mut(), suggested.left, suggested.top, suggested.right - suggested.left, suggested.bottom - suggested.top, SWP_NOZORDER | SWP_NOACTIVATE);
            app.update_font();
            app.layout();
            0
        }
        WM_CLOSE => {
            app.save_session();
            DestroyWindow(hwnd);
            0
        }
        // Logoff, riavvio, aggiornamenti di Windows: niente WM_CLOSE, la sessione (testo non salvato compreso) va scritta qui.
        WM_ENDSESSION => {
            if wparam != 0 {
                app.save_session();
            }
            0
        }
        WM_TIMER if wparam == SESSION_TIMER => {
            KillTimer(hwnd, SESSION_TIMER);
            app.session_pending.set(false);
            app.save_session();
            0
        }
        // I dati valgono solo durante la chiamata: i percorsi si copiano e si aprono dal ciclo principale.
        WM_COPYDATA => {
            let data = &*(lparam as *const windows_sys::Win32::System::DataExchange::COPYDATASTRUCT);
            if data.dwData == COPYDATA_OPEN && !data.lpData.is_null() {
                let text = String::from_utf16_lossy(std::slice::from_raw_parts(data.lpData as *const u16, data.cbData as usize / 2));
                app.pending_open.borrow_mut().extend(text.lines().filter(|line| !line.is_empty()).map(PathBuf::from));
                PostMessageW(hwnd, WM_OPEN_PENDING, 0, 0);
            }
            1
        }
        WM_OPEN_PENDING => {
            let paths = app.pending_open.take();
            if !paths.is_empty() {
                app.open_paths(paths);
            }
            0
        }
        WM_DESTROY => {
            app.panel.terminals.borrow_mut().drain(..).for_each(|terminal| terminal.close());
            for parked in app.projects.borrow_mut().iter_mut().flatten() {
                parked.panel.terminals.drain(..).for_each(|terminal| terminal.close());
            }
            app.plugins.shutdown();
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}
