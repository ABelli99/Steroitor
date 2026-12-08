//! Cicli di messaggi modali (menu, dialoghi, message box) e messaggi rimandati alla loro chiusura.
//!
//! Un modale gira il suo ciclo di messaggi dentro un gestore della finestra principale, spesso con dello stato
//! in prestito: gli eventi asincroni (Git, file cambiati, plugin, timer) che arrivano intanto non vanno gestiti
//! lì dentro, ma rimessi in coda quando l'ultimo modale si chiude.
use std::cell::{Cell, RefCell};

use windows_sys::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows_sys::Win32::UI::WindowsAndMessaging::{DispatchMessageW, GetMessageW, PostMessageW, PostQuitMessage, TranslateMessage, MSG};

pub enum Flow<T> {
    Dispatch,
    Skip,
    Exit(T),
}

type Deferred = (HWND, u32, WPARAM, LPARAM);

thread_local! {
    static DEPTH: Cell<u32> = const { Cell::new(0) };
    static DEFERRED: RefCell<Vec<Deferred>> = const { RefCell::new(Vec::new()) };
}

/// Esegue `body` come modale; alla chiusura dell'ultimo i messaggi rimandati tornano in coda.
pub fn run<T>(body: impl FnOnce() -> T) -> T {
    DEPTH.with(|depth| depth.set(depth.get() + 1));
    let result = body();
    let depth = DEPTH.with(|depth| {
        depth.set(depth.get() - 1);
        depth.get()
    });
    if depth == 0 {
        for (hwnd, message, wparam, lparam) in DEFERRED.with(RefCell::take) {
            // SAFETY: rimette in coda un messaggio già ricevuto, con gli stessi parametri.
            unsafe { PostMessageW(hwnd, message, wparam, lparam) };
        }
    }
    result
}

/// true se c'è un modale aperto e il messaggio è stato messo da parte (una volta sola: i timer si ripetono).
pub fn defer(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> bool {
    if DEPTH.with(Cell::get) == 0 {
        return false;
    }
    DEFERRED.with(|deferred| {
        let mut deferred = deferred.borrow_mut();
        if !deferred.contains(&(hwnd, message, wparam, lparam)) {
            deferred.push((hwnd, message, wparam, lparam));
        }
    });
    true
}

/// Ciclo modale: `done` dice se il dialogo ha finito, `filter` decide cosa fare di ogni messaggio.
/// Un WM_QUIT torna in coda per il ciclo principale e chiude con `on_quit`.
pub fn message_loop<T>(on_quit: T, mut done: impl FnMut() -> Option<T>, mut filter: impl FnMut(&MSG) -> Flow<T>) -> T {
    run(|| {
        // SAFETY: MSG è POD; il ciclo usa le API standard dei messaggi sul thread della UI.
        let mut msg: MSG = unsafe { std::mem::zeroed() };
        loop {
            if let Some(value) = done() {
                return value;
            }
            if unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) } <= 0 {
                unsafe { PostQuitMessage(0) };
                return on_quit;
            }
            match filter(&msg) {
                Flow::Exit(value) => return value,
                Flow::Skip => continue,
                Flow::Dispatch => {}
            }
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defers_only_while_a_modal_is_open_and_only_once() {
        let hwnd = std::ptr::null_mut();
        assert!(!defer(hwnd, 1, 0, 0));
        run(|| {
            assert!(defer(hwnd, 1, 0, 0));
            assert!(defer(hwnd, 1, 0, 0));
            assert_eq!(DEFERRED.with(|deferred| deferred.borrow().len()), 1);
        });
        assert_eq!(DEFERRED.with(|deferred| deferred.borrow().len()), 0);
    }
}
