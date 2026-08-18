use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::Duration,
};

use enigo::{Button as EnigoButton, Direction::Click, Enigo, Key as EnigoKey, Keyboard, Settings};
use rdev::{Button as RdevButton, EventType, Key as RdevKey, listen};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct Config {
    kps: u64,
    input_key: String,
    output_keys: Vec<String>,
}

/// Are we currently running the macro?
static RUNNING: AtomicBool = AtomicBool::new(false);
/// “Stop” flag that the background thread checks each cycle.
static STOP: AtomicBool = AtomicBool::new(false);

static PAUSE_MICROS: AtomicU64 = AtomicU64::new(10000);

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let content =
        std::fs::read_to_string("config.toml").expect("Failed to read config.toml. Does it exist?");
    let config: Config = toml::from_str(&content)
        .expect("Config could not be parsed. Did you type something incorrectly?");

    let wait_micros: u64 = 1000000 / config.kps;

    let mut output_keys_list = Vec::new();

    for output in config.output_keys {
        let output_key_raw = output.split(";;").collect::<Vec<&str>>();
        if output_key_raw
            .first()
            .is_some_and(|spec| spec.to_lowercase() == "unknown")
        {
            output_keys_list.push(EnigoKey::Other(
                output_key_raw
                    .last()
                    .expect("Did not contain output key to press")
                    .parse()
                    .unwrap(),
            ));
        } else if output_key_raw
            .first()
            .is_some_and(|spec| spec.to_lowercase() == "unicode")
        {
            output_keys_list.push(EnigoKey::Unicode(
                output_key_raw
                    .last()
                    .expect("Did not contain output key to press")
                    .parse()
                    .unwrap(),
            ));
        } else {
            panic!("output_key didn't contain valid syntax");
        }
    }

    let input_key_raw = config.input_key.split(";;").collect::<Vec<&str>>();
    let mut input_key: RdevKey = RdevKey::Unknown(0x87);
    let mut input_button: RdevButton = RdevButton::Unknown(0x87);
    if input_key_raw
        .first()
        .is_some_and(|spec| spec.to_lowercase() == "key")
    {
        input_key = RdevKey::Unknown(
            input_key_raw
                .last()
                .expect("Did not contain input key to press")
                .parse()
                .unwrap(),
        );
    } else if input_key_raw
        .first()
        .is_some_and(|spec| spec.to_lowercase() == "button")
    {
        input_button = RdevButton::Unknown(
            input_key_raw
                .last()
                .expect("Did not contain input key to press")
                .parse()
                .unwrap(),
        );
    } else {
        panic!("input_key didn't contain valid syntax");
    }

    PAUSE_MICROS.store(wait_micros, Ordering::SeqCst);
    // ------------------------------------------------------------
    // Global listener - reacts to X2 (start) and X1 (stop)
    // ------------------------------------------------------------
    println!("Macro ready! Hold Mouse5? to use the macro.");

    listen(move |event| {
        match event.event_type {
            // ------------- X2: start -------------------------------------------------
            press if press == EventType::ButtonPress(input_button) => {
                // only start if we're not already running
                if RUNNING.load(Ordering::SeqCst) {
                    return;
                }
                RUNNING.store(true, Ordering::SeqCst);
                STOP.store(false, Ordering::SeqCst);
                println!("Activated macro.");

                // Create the key-sending thread.
                let output_keys = output_keys_list.clone();
                thread::spawn(move || {
                    let mut enigo = Enigo::new(&Settings::default()).unwrap();

                    let micros = Duration::from_micros(PAUSE_MICROS.load(Ordering::SeqCst));

                    // Keep spamming E+F while X1 remains pressed
                    while !STOP.load(Ordering::SeqCst) {
                        for output_key in output_keys.iter() {
                            match enigo.key(*output_key, Click) {
                                Ok(_) => println!("Sent {:?}", output_key),
                                Err(e) => println!("Failed: {e:?}"),
                            }
                            thread::sleep(micros);
                        }
                    }

                    // Clean-up after the loop
                    RUNNING.store(false, Ordering::SeqCst);
                    println!("Deactivated macro.");
                });
            }

            release if release == EventType::ButtonRelease(input_button) => {
                if !RUNNING.load(Ordering::SeqCst) {
                    return;
                }
                STOP.store(true, Ordering::SeqCst);
            }

            press if press == EventType::KeyPress(input_key) => {
                // only start if we're not already running
                if RUNNING.load(Ordering::SeqCst) {
                    return;
                }
                RUNNING.store(true, Ordering::SeqCst);
                STOP.store(false, Ordering::SeqCst);
                println!("Activated macro.");

                // Create the key-sending thread.
                let output_keys = output_keys_list.clone();
                thread::spawn(move || {
                    let mut enigo = Enigo::new(&Settings::default()).unwrap();

                    let micros = Duration::from_micros(PAUSE_MICROS.load(Ordering::SeqCst));

                    // Keep spamming E+F while X1 remains pressed
                    while !STOP.load(Ordering::SeqCst) {
                        for output_key in output_keys.iter() {
                            match enigo.key(*output_key, Click) {
                                Ok(_) => println!("Sent {:?}", output_key),
                                Err(e) => println!("Failed: {e:?}"),
                            }

                            thread::sleep(micros);
                        }
                    }

                    // Clean-up after the loop
                    RUNNING.store(false, Ordering::SeqCst);
                    println!("Deactivated macro.");
                });
            }

            release if release == EventType::KeyRelease(input_key) => {
                if !RUNNING.load(Ordering::SeqCst) {
                    return;
                }
                STOP.store(true, Ordering::SeqCst);
            }

            _ => {
                // println!("{testing:#?}");
            }
        }
    })
    .unwrap();

    Ok(())
}
