use std::fs;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

fn set_led(idx: usize, color: &str, brightness: u8) {
    let path = format!("/sys/class/leds/led{}:{}/brightness", idx, color);
    let _ = fs::write(path, brightness.to_string());
}

fn clear_all_leds() {
    for i in 0..6 {
        set_led(i, "red", 0);
        set_led(i, "green", 0);
        set_led(i, "blue", 0);
    }
}

fn blink_green_twice() {
    for _ in 0..2 {
        clear_all_leds();
        for i in 0..6 {
            set_led(i, "green", 255);
        }
        thread::sleep(Duration::from_millis(220));
        clear_all_leds();
        thread::sleep(Duration::from_millis(180));
    }
}

fn start_ring_animation(
    duration_secs: u64,
    stop_flag: Arc<AtomicBool>,
    joined_flag: Arc<AtomicBool>,
    active_flag: Arc<AtomicBool>,
) {
    thread::spawn(move || {
        clear_all_leds();
        let start = Instant::now();
        let total = Duration::from_secs(duration_secs);
        let mut head: usize = 0;

        while start.elapsed() < total && !stop_flag.load(Ordering::Relaxed) {
            if joined_flag.swap(false, Ordering::SeqCst) {
                blink_green_twice();
                let _ = Command::new("mosquitto_pub")
                    .args(["-t", "zigbee/bridge/permit_join", "-m", "0"])
                    .spawn();
                break;
            }

            let tail1 = (head + 5) % 6;
            let tail2 = (head + 4) % 6;

            for i in 0..6 {
                let val = if i == head {
                    255
                } else if i == tail1 {
                    70
                } else if i == tail2 {
                    15
                } else {
                    0
                };
                set_led(i, "blue", val);
            }

            head = (head + 1) % 6;
            thread::sleep(Duration::from_millis(120));
        }

        clear_all_leds();
        active_flag.store(false, Ordering::Relaxed);
    });
}

fn main() {
    let gpio_path = "/sys/class/gpio/gpio55/value";

    if !Path::new(gpio_path).exists() {
        let _ = fs::write("/sys/class/gpio/export", "55");
        thread::sleep(Duration::from_millis(100));
        let _ = fs::write("/sys/class/gpio/gpio55/direction", "in");
    }

    let idle_val = fs::read_to_string(gpio_path)
        .unwrap_or_else(|e| {
            eprintln!("[BTN] Ошибка чтения {}: {}", gpio_path, e);
            std::process::exit(1);
        })
        .trim()
        .to_string();

    clear_all_leds();

    let joining_active = Arc::new(AtomicBool::new(false));
    let device_joined = Arc::new(AtomicBool::new(false));

    // Фоновый слушатель событий подключения устройств из MQTT с защитой от дублей (антидребезг 3 сек)
    let active_clone = joining_active.clone();
    let joined_clone = device_joined.clone();
    thread::spawn(move || {
        let mut last_blink = Instant::now() - Duration::from_secs(10);
        loop {
            if let Ok(mut child) = Command::new("mosquitto_sub")
                .args(["-t", "zigbee/bridge/event"])
                .stdout(Stdio::piped())
                .spawn()
            {
                if let Some(stdout) = child.stdout.take() {
                    let reader = BufReader::new(stdout);
                    for line in reader.lines().map_while(Result::ok) {
                        if line.contains("device_joined")
                            && last_blink.elapsed() >= Duration::from_secs(3)
                        {
                            last_blink = Instant::now();
                            println!("[BTN] Устройство подключено -> 2 зелёные вспышки и стоп поиска!");
                            if active_clone.load(Ordering::Relaxed) {
                                joined_clone.store(true, Ordering::SeqCst);
                            } else {
                                blink_green_twice();
                            }
                        }
                    }
                }
                let _ = child.wait();
            }
            thread::sleep(Duration::from_secs(2));
        }
    });

    println!("[BTN] Слушаем кнопку Power на {} (покой = '{}')...", gpio_path, idle_val);

    let mut press_time: Option<Instant> = None;
    let mut triggered = false;
    let mut current_stop: Option<Arc<AtomicBool>> = None;

    loop {
        if let Ok(val) = fs::read_to_string(gpio_path) {
            let cur = val.trim();
            if cur != idle_val {
                let t0 = *press_time.get_or_insert_with(Instant::now);
                if !triggered && t0.elapsed() >= Duration::from_millis(2500) {
                    triggered = true;
                    println!("[BTN] Удержание >= 2.5с -> запускаем поиск (180с) + синий круг!");

                    if let Some(prev) = current_stop.take() {
                        prev.store(true, Ordering::Relaxed);
                        thread::sleep(Duration::from_millis(130));
                    }

                    let stop = Arc::new(AtomicBool::new(false));
                    current_stop = Some(stop.clone());
                    joining_active.store(true, Ordering::Relaxed);
                    device_joined.store(false, Ordering::SeqCst);

                    start_ring_animation(
                        180,
                        stop,
                        device_joined.clone(),
                        joining_active.clone(),
                    );

                    let _ = Command::new("mosquitto_pub")
                        .args(["-t", "zigbee/bridge/permit_join", "-m", "180"])
                        .status();
                }
            } else {
                press_time = None;
                triggered = false;
            }
        }
        thread::sleep(Duration::from_millis(50));
    }
}
