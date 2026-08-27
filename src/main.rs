use std::{
    sync::Arc,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    thread,
    time::Duration,
};

use enigo::{
    Button as EnigoButton, Direction::Click, Enigo, Key as EnigoKey, Keyboard, Mouse, Settings,
};
use rdev::{Button as RdevButton, EventType, Key as RdevKey, listen};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct Config {
    kps: u64,
    input_key: String,
    output_keys: Vec<String>,
    debug_mode: bool,
}

static RUNNING: AtomicBool = AtomicBool::new(false);
static STOP: AtomicBool = AtomicBool::new(false);
static PAUSE_MICROS: AtomicU64 = AtomicU64::new(10000);

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let content = std::fs::read_to_string("config.toml")?;
    let config: Config = toml::from_str(&content)?;

    // 1. Parse Output Keys
    let mut keys_to_type: Vec<EnigoKey> = Vec::new();
    let mut buttons_to_click: Vec<EnigoButton> = Vec::new();

    for output in &config.output_keys {
        let parts: Vec<&str> = output.split(";;").collect();
        let type_str = parts.first().unwrap_or(&"").to_lowercase();
        let val_str = parts.last().ok_or("Invalid config syntax")?;

        match type_str.as_str() {
            "unknown" => keys_to_type.push(EnigoKey::Other(val_str.parse()?)),
            "unicode" => keys_to_type.push(EnigoKey::Unicode(val_str.parse()?)),
            "button" => match val_str.to_lowercase().as_str() {
                "left" => buttons_to_click.push(EnigoButton::Left),
                "right" => buttons_to_click.push(EnigoButton::Right),
                other => panic!("Invalid button: {}", other),
            },
            _ => panic!("Invalid output type: {}", type_str),
        }
    }

    // 2. Parse Input Key/Button
    let input_parts: Vec<&str> = config.input_key.split(";;").collect();
    let input_type = input_parts.first().unwrap_or(&"").to_lowercase();
    let input_val = input_parts.last().ok_or("Invalid input syntax")?;

    let mut target_key: Option<RdevKey> = None;
    let mut target_button: Option<RdevButton> = None;

    if input_type == "key" {
        target_key = Some(RdevKey::Unknown(input_val.parse()?));
    } else if input_type == "button" {
        target_button = Some(RdevButton::Unknown(input_val.parse()?));
    } else {
        panic!("Invalid input type: {}", input_type);
    }

    // Calculate delay
    let delay = if config.kps > 0 {
        1_000_000 / config.kps
    } else {
        1000 // Default 1000ms if KPS is 0
    };
    PAUSE_MICROS.store(delay, Ordering::Relaxed);

    println!(
        "Macro Ready! Hold {} to activate.",
        if target_button.is_some() {
            "Mouse Button"
        } else {
            "Keyboard Key"
        }
    );

    // Wrap vectors in Arc so we can share them safely
    let keys_vec = Arc::new(keys_to_type);
    let buttons_vec = Arc::new(buttons_to_click);

    // Clone these handles into the listener closure
    let keys_capture = keys_vec.clone();
    let buttons_capture = buttons_vec.clone();

    listen(move |event| {
        match event.event_type {
            // --- MOUSE ---
            EventType::ButtonPress(btn)
                if target_button.is_some() && btn == *target_button.as_ref().unwrap() =>
            {
                if !RUNNING.load(Ordering::Relaxed) {
                    RUNNING.store(true, Ordering::Relaxed);
                    STOP.store(false, Ordering::Relaxed);
                    println!("[+] Activated");

                    // FIX: Clone the Arc handles for the new thread
                    let k_clone = Arc::clone(&keys_capture);
                    let b_clone = Arc::clone(&buttons_capture);

                    thread::spawn(move || {
                        run_macro(k_clone, b_clone, config.debug_mode);
                    });
                }
            }
            EventType::ButtonRelease(btn)
                if target_button.is_some() && btn == *target_button.as_ref().unwrap() =>
            {
                if RUNNING.load(Ordering::Relaxed) {
                    println!("[ ] Stopping...");
                    STOP.store(true, Ordering::Relaxed);
                }
            }

            // --- KEYBOARD ---
            EventType::KeyPress(k)
                if target_key.is_some() && k == *target_key.as_ref().unwrap() =>
            {
                if !RUNNING.load(Ordering::Relaxed) {
                    RUNNING.store(true, Ordering::Relaxed);
                    STOP.store(false, Ordering::Relaxed);
                    println!("[+] Activated");

                    // FIX: Clone the Arc handles for the new thread
                    let k_clone = Arc::clone(&keys_capture);
                    let b_clone = Arc::clone(&buttons_capture);

                    thread::spawn(move || {
                        run_macro(k_clone, b_clone, config.debug_mode);
                    });
                }
            }
            EventType::KeyRelease(k)
                if target_key.is_some() && k == *target_key.as_ref().unwrap() =>
            {
                if RUNNING.load(Ordering::Relaxed) {
                    println!("[ ] Stopping...");
                    STOP.store(true, Ordering::Relaxed);
                }
            }

            _ => {}
        }
    })
    .unwrap();

    // Keep main alive if listen returns
    loop {
        thread::sleep(Duration::from_secs(1));
    }
}

// Function now accepts Arcs directly
fn run_macro(keys: Arc<Vec<EnigoKey>>, buttons: Arc<Vec<EnigoButton>>, debug: bool) {
    let mut enigo = Enigo::new(&Settings::default()).expect("Failed to init Enigo");
    let micros = Duration::from_micros(PAUSE_MICROS.load(Ordering::Relaxed));

    while !STOP.load(Ordering::Relaxed) {
        for key in keys.iter() {
            // Only print debug info if explicitly enabled and env var is set
            // This prevents spamming the console during the loop
            if debug && std::env::var("RUST_LOG").is_ok() {
                eprintln!("[LOG]: Pressing {:?}", key);
            }
            let _ = enigo.key(*key, Click);
        }
        for btn in buttons.iter() {
            if debug && std::env::var("RUST_LOG").is_ok() {
                eprintln!("[LOG]: Clicking {:?}", btn);
            }
            let _ = enigo.button(*btn, Click);
        }
        thread::sleep(micros);
    }

    RUNNING.store(false, Ordering::Relaxed);
    println!("[-] Deactivated macro.");
}
