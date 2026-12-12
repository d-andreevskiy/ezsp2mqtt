use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub static ASH_DEBUG: AtomicBool = AtomicBool::new(false);

pub fn is_ash_debug() -> bool {
    ASH_DEBUG.load(Ordering::Relaxed)
}

pub fn now_hms() -> String {
    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let total_secs = dur.as_secs() + 3 * 3600; // MSK (UTC+3)
    let ms = dur.subsec_millis();
    let h = (total_secs / 3600) % 24;
    let m = (total_secs / 60) % 60;
    let s = total_secs % 60;
    format!("{:02}:{:02}:{:02}.{:03}", h, m, s, ms)
}

#[macro_export]
macro_rules! log_ts {
    ($($arg:tt)*) => {
        println!("[{}] {}", $crate::utils::now_hms(), format_args!($($arg)*));
    };
}

pub fn format_eui64_hex(eui: &[u8; 8]) -> String {
    format!(
        "0x{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        eui.get(7).unwrap_or(&0),
        eui.get(6).unwrap_or(&0),
        eui.get(5).unwrap_or(&0),
        eui.get(4).unwrap_or(&0),
        eui.get(3).unwrap_or(&0),
        eui.get(2).unwrap_or(&0),
        eui.get(1).unwrap_or(&0),
        eui.first().unwrap_or(&0)
    )
}

pub fn gpio_set(pin: u32, val: u8) {
    let base = format!("/sys/class/gpio/gpio{}", pin);
    if !Path::new(&base).exists() {
        let _ = fs::write("/sys/class/gpio/export", pin.to_string());
        thread::sleep(Duration::from_millis(20));
    }
    let _ = fs::write(format!("{}/direction", base), "out");
    let _ = fs::write(format!("{}/value", base), val.to_string());
}

pub fn pulse_led(led: &str) {
    let path = format!("/sys/class/leds/{}/brightness", led);
    let _ = fs::write(&path, "255");
    thread::sleep(Duration::from_millis(30));
    let _ = fs::write(&path, "0");
}

// pub fn parse_eui64_hex(s: &str) -> Option<[u8; 8]> {
//     let hex = s.trim().trim_start_matches("0x").trim_start_matches("0X");
//     if hex.len() != 16 {
//         return None;
//     }
//     let val = u64::from_str_radix(hex, 16).ok()?;
//     Some(val.to_be_bytes()) // Если format_eui64_hex использует u64::from_be_bytes
// }

pub fn parse_eui64_hex(s: &str) -> Option<[u8; 8]> {
    let hex = s.trim().trim_start_matches("0x").trim_start_matches("0X");
    if hex.len() != 16 {
        return None;
    }
    let val = u64::from_str_radix(hex, 16).ok()?;
    Some(val.to_le_bytes())
}
