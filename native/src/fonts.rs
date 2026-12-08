//! Font dell'interfaccia (pannelli, barre, editor vuoto), creati ai DPI della finestra.
use windows_sys::Win32::Graphics::Gdi::*;

use crate::dialogs::wide;

/// Font del pannello inferiore: la 1.x usa 12 px nelle tab Git e Commit e nelle sotto-tab della Console.
#[derive(Clone, Copy)]
pub struct Fonts {
    pub text: HFONT,
    pub bold: HFONT,
    pub mono: HFONT,
    pub mono_bold: HFONT,
    /// Titoli in maiuscoletto (11 px, semibold).
    pub section: HFONT,
    /// Ref nel log (11 px).
    pub badge: HFONT,
    /// Scorciatoie dell'editor vuoto (11 px, monospazio).
    pub kbd: HFONT,
    /// "Nessun file aperto" (15 px).
    pub title: HFONT,
}

impl Fonts {
    pub const NONE: Fonts = Fonts {
        text: std::ptr::null_mut(),
        bold: std::ptr::null_mut(),
        mono: std::ptr::null_mut(),
        mono_bold: std::ptr::null_mut(),
        section: std::ptr::null_mut(),
        badge: std::ptr::null_mut(),
        kbd: std::ptr::null_mut(),
        title: std::ptr::null_mut(),
    };

    pub unsafe fn create(scale: impl Fn(i32) -> i32) -> Fonts {
        let font = |px: i32, weight: i32, face: &str| {
            let face = wide(face);
            CreateFontW(-scale(px), 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, CLEARTYPE_QUALITY as u32, 0, face.as_ptr())
        };
        Fonts {
            text: font(12, 400, "Segoe UI"),
            bold: font(12, 600, "Segoe UI"),
            mono: font(12, 400, "Cascadia Mono"),
            mono_bold: font(12, 700, "Cascadia Mono"),
            section: font(11, 600, "Segoe UI"),
            badge: font(11, 400, "Segoe UI"),
            kbd: font(11, 400, "Cascadia Mono"),
            title: font(15, 400, "Segoe UI"),
        }
    }

    pub unsafe fn delete(&self) {
        for font in [self.text, self.bold, self.mono, self.mono_bold, self.section, self.badge, self.kbd, self.title] {
            if !font.is_null() {
                DeleteObject(font);
            }
        }
    }
}
