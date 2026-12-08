//! Date e ore in italiano, nel fuso orario del sistema, come nella 1.x.
use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};

/// Intervalli da 100 ns tra il 1601 (epoca di FILETIME) e il 1970 (epoca Unix).
const UNIX_EPOCH_TICKS: u64 = 116_444_736_000_000_000;

fn local_system_time(milliseconds: u64) -> Option<SYSTEMTIME> {
    let ticks = milliseconds * 10_000 + UNIX_EPOCH_TICKS;
    let file_time = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    // SAFETY: strutture locali inizializzate; fuso orario corrente del sistema.
    unsafe {
        let (mut utc, mut local): (SYSTEMTIME, SYSTEMTIME) = (std::mem::zeroed(), std::mem::zeroed());
        if FileTimeToSystemTime(&file_time, &mut utc) == 0 || SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) == 0 {
            return None;
        }
        Some(local)
    }
}

fn local_date(timestamp: i64) -> Option<SYSTEMTIME> {
    local_system_time(timestamp.max(0) as u64 * 1000)
}

/// Data e ora locali di un timestamp Unix, come `14/11/2026 12:30`.
pub fn local_time(timestamp: i64) -> String {
    local_date(timestamp).map_or_else(String::new, |local| format!("{:02}/{:02}/{} {:02}:{:02}", local.wDay, local.wMonth, local.wYear, local.wHour, local.wMinute))
}

/// Data e ora come `toLocaleString("it-IT", { dateStyle: "medium", timeStyle: "short" })` della 1.x: `14 nov 2026, 12:30`.
pub fn absolute_time(timestamp: i64) -> String {
    const MONTHS: [&str; 12] = ["gen", "feb", "mar", "apr", "mag", "giu", "lug", "ago", "set", "ott", "nov", "dic"];
    local_date(timestamp).map_or_else(String::new, |local| {
        format!("{} {} {}, {:02}:{:02}", local.wDay, MONTHS[usize::from(local.wMonth.clamp(1, 12)) - 1], local.wYear, local.wHour, local.wMinute)
    })
}

/// Ora locale (ore:minuti:secondi) di un istante in millisecondi dall'epoca Unix.
pub fn local_clock(milliseconds: u128) -> String {
    local_system_time(milliseconds as u64).map_or_else(String::new, |local| format!("{:02}:{:02}:{:02}", local.wHour, local.wMinute, local.wSecond))
}

pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_secs() as i64)
}

/// Tempo trascorso in italiano, come `Intl.RelativeTimeFormat("it", { numeric: "auto" })` della 1.x.
pub fn relative_time(timestamp: i64, now: i64) -> String {
    const UNITS: [(i64, &str, &str, &str); 6] = [
        (31_536_000, "anno", "anni", "l'anno scorso"),
        (2_592_000, "mese", "mesi", "il mese scorso"),
        (604_800, "settimana", "settimane", "la settimana scorsa"),
        (86_400, "giorno", "giorni", "ieri"),
        (3_600, "ora", "ore", ""),
        (60, "minuto", "minuti", ""),
    ];
    let elapsed = now - timestamp;
    for (seconds, one, many, last) in UNITS {
        if elapsed.abs() < seconds {
            continue;
        }
        let count = (elapsed as f64 / seconds as f64).round() as i64;
        if count < 0 {
            let count = -count;
            return format!("tra {count} {}", if count == 1 { one } else { many });
        }
        return match count {
            1 if !last.is_empty() => last.to_string(),
            2 if seconds == 86_400 => "l'altro ieri".to_string(),
            1 => format!("1 {one} fa"),
            _ => format!("{count} {many} fa"),
        };
    }
    "adesso".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_local_dates() {
        let formatted = local_time(1_700_000_000);
        assert_eq!(formatted.len(), "14/11/2023 22:13".len());
        assert!(formatted.contains("/11/2023"));
        assert!(absolute_time(1_700_000_000).starts_with("14 nov 2023, ") || absolute_time(1_700_000_000).starts_with("15 nov 2023, "));
        assert_eq!(local_clock(1_700_000_000_000).len(), "22:13:20".len());
    }

    #[test]
    fn formats_relative_times_like_version_1() {
        let now = 1_700_000_000;
        assert_eq!(relative_time(now - 20, now), "adesso");
        assert_eq!(relative_time(now - 120, now), "2 minuti fa");
        assert_eq!(relative_time(now - 3_600, now), "1 ora fa");
        assert_eq!(relative_time(now - 86_400, now), "ieri");
        assert_eq!(relative_time(now - 2 * 86_400, now), "l'altro ieri");
        assert_eq!(relative_time(now - 5 * 86_400, now), "5 giorni fa");
        assert_eq!(relative_time(now - 40_000_000, now), "l'anno scorso");
    }
}
