use std::{
    error::Error,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
    thread,
    time::{Duration, Instant},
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
    #[serde(default)]
    debug_mode: bool,
}

/// One thing the macro sends per cycle.
#[derive(Debug, Clone, Copy)]
enum Action {
    Key(EnigoKey),
    Button(EnigoButton),
}

/// What stops the macro. Mirrors the two supported `input_key` specs.
#[derive(Debug, Clone, Copy)]
enum Trigger {
    Key(RdevKey),
    Button(RdevButton),
}

/// Idle | Running
static STATE: AtomicU8 = AtomicU8::new(STATE_IDLE);
/// Level-triggered: true while the trigger is held, polled by the sending thread.
static HELD: AtomicBool = AtomicBool::new(false);
static DEBUG: AtomicBool = AtomicBool::new(false);

const STATE_IDLE: u8 = 0;
const STATE_RUNNING: u8 = 1;

impl std::fmt::Display for Trigger {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match *self {
            Trigger::Key(RdevKey::Unknown(code)) => write!(f, "key {code}"),
            Trigger::Key(key) => write!(f, "{key:?}"),
            Trigger::Button(RdevButton::Unknown(code)) => write!(f, "button {code}"),
            Trigger::Button(button) => write!(f, "{button:?}"),
        }
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let content = match std::fs::read_to_string("config.toml") {
        Ok(content) => content,
        Err(err) => {
            return Err(format!("Failed to read config.toml ({err}). Does it exist?").into());
        }
    };
    let config: Config =
        toml::from_str(&content).map_err(|err| format!("Config could not be parsed: {err}"))?;

    DEBUG.store(config.debug_mode, Ordering::Relaxed);

    let actions: Arc<[Action]> = config
        .output_keys
        .iter()
        .map(|spec| spec.parse())
        .collect::<Result<Vec<_>, String>>()?
        .into();

    let trigger: Trigger = config.input_key.parse()?;

    let cycle = cycle_period(config.kps, actions.len())?;

    let _timer = HighPrecisionTimer::start();

    let trigger_name = trigger.to_string();
    println!("Macro ready! Hold {trigger_name} to use the macro.");

    listen(move |event| match event.event_type {
        EventType::ButtonPress(button) if button == trigger_button(&trigger) => {
            start(actions.clone(), cycle);
        }
        EventType::ButtonRelease(button) if button == trigger_button(&trigger) => {
            HELD.store(false, Ordering::Release);
        }
        EventType::KeyPress(key) if key == trigger_key(&trigger) => {
            start(actions.clone(), cycle);
        }
        EventType::KeyRelease(key) if key == trigger_key(&trigger) => {
            HELD.store(false, Ordering::Release);
        }
        _ => {}
    })
    .map_err(|err| format!("Global input listener failed: {err:?}"))?;

    Ok(())
}

/// Time budget for one full pass over all actions, so `kps` stays
/// presses-per-second no matter how many outputs are configured.
fn cycle_period(kps: u64, action_count: usize) -> Result<Duration, Box<dyn Error>> {
    if kps == 0 || kps > 100_000 {
        return Err("kps must be between 1 and 100000".into());
    }
    if action_count == 0 {
        return Err("output_keys must contain at least one action".into());
    }
    Ok(Duration::from_nanos(
        1_000_000_000 * action_count as u64 / kps,
    ))
}

fn trigger_key(trigger: &Trigger) -> RdevKey {
    match *trigger {
        Trigger::Key(key) => key,
        Trigger::Button(_) => RdevKey::Unknown(0),
    }
}

fn trigger_button(trigger: &Trigger) -> RdevButton {
    match *trigger {
        Trigger::Button(button) => button,
        Trigger::Key(_) => RdevButton::Unknown(0),
    }
}

fn start(actions: Arc<[Action]>, cycle: Duration) {
    // Level-triggered hold: a press that lands while an old thread is still
    // tearing down revives it instead of being dropped.
    HELD.store(true, Ordering::Release);
    // compare_exchange keeps exactly one sender thread alive.
    if STATE
        .compare_exchange(
            STATE_IDLE,
            STATE_RUNNING,
            Ordering::AcqRel,
            Ordering::Acquire,
        )
        .is_err()
    {
        return;
    }
    println!("Activated macro.");

    // Builder::spawn reports OS thread-creation failures; bare spawn would panic
    // (and panic=abort would kill the whole process).
    if thread::Builder::new()
        .spawn(move || {
            macro_run(&actions, cycle);
            STATE.store(STATE_IDLE, Ordering::Release);
            if HELD.load(Ordering::Acquire) {
                // Trigger still held; let the next press spawn the replacement.
                println!("Macro thread stopped while trigger still held.");
            } else {
                println!("Deactivated macro.");
            }
        })
        .is_err()
    {
        STATE.store(STATE_IDLE, Ordering::Release);
        HELD.store(false, Ordering::Release);
        eprintln!("Failed to start macro thread. Try closing other applications.");
    }
}

fn macro_run(actions: &[Action], cycle: Duration) {
    let mut enigo = match Enigo::new(&Settings::default()) {
        Ok(enigo) => enigo,
        Err(err) => {
            eprintln!("Failed to create input handle ({err}). Is the game window focused?");
            return;
        }
    };

    while HELD.load(Ordering::Acquire) {
        let start = Instant::now();

        // Fire the whole cycle back-to-back, then make up the remaining time.
        // Sleeping after every action (the old behaviour) capped throughput
        // at 1 / (sleep + per-action overhead) and drifted badly on Windows.
        for action in actions {
            let sent = match *action {
                Action::Key(key) => enigo.key(key, Click).is_ok(),
                Action::Button(button) => enigo.button(button, Click).is_ok(),
            };
            if !sent && DEBUG.load(Ordering::Relaxed) {
                eprintln!("Failed to send {action:?}");
            }
        }

        let elapsed = start.elapsed();
        if elapsed >= cycle {
            continue;
        }
        let remaining = cycle - elapsed;
        // Sleep overshoots by ~1 ms on Windows, so below ~2 ms cycles the
        // spin loop is the only way to actually reach the configured kps.
        if remaining < Duration::from_micros(2000) {
            while start.elapsed() < cycle {
                std::hint::spin_loop();
            }
        } else {
            thread::sleep(remaining);
        }
    }
}

/// Parses `spec;;value` output specs: `unicode;;e`, `unknown;;65`, `button;;left|right`.
impl std::str::FromStr for Action {
    type Err = String;

    fn from_str(spec: &str) -> Result<Self, Self::Err> {
        let (kind, value) = split_spec(spec)?;
        match kind.to_ascii_lowercase().as_str() {
            "unicode" => Ok(Action::Key(EnigoKey::Unicode(parse_char(value)?))),
            "unknown" => Ok(Action::Key(EnigoKey::Other(parse_num(value, spec)?))),
            "button" => Ok(Action::Button(match value.to_ascii_lowercase().as_str() {
                "left" => EnigoButton::Left,
                "right" => EnigoButton::Right,
                "1" => EnigoButton::Left,
                "2" => EnigoButton::Right,
                _ => return Err(format!("output_keys contains invalid button: {value}")),
            })),
            _ => Err(format!(
                "output_keys entry {spec:?} must start with unicode;;, unknown;; or button;;"
            )),
        }
    }
}

/// Parses `spec;;value` input specs: `key;;<code>`, `button;;<code>`.
impl std::str::FromStr for Trigger {
    type Err = String;

    fn from_str(spec: &str) -> Result<Self, Self::Err> {
        let (kind, value) = split_spec(spec)?;
        match kind.to_ascii_lowercase().as_str() {
            "key" => Ok(Trigger::Key(RdevKey::Unknown(parse_num(value, spec)?))),
            "button" => Ok(Trigger::Button(RdevButton::Unknown(parse_num(
                value, spec,
            )?))),
            _ => Err(format!(
                "input_key entry {spec:?} must start with key;; or button;;"
            )),
        }
    }
}

fn split_spec(spec: &str) -> Result<(&str, &str), String> {
    let mut parts = spec.split(";;");
    let kind = parts.next().unwrap_or_default();
    let value = parts
        .next()
        .ok_or_else(|| format!("{spec:?} is missing a ;;value part"))?;
    Ok((kind, value))
}

fn parse_num<T>(value: &str, spec: &str) -> Result<T, String>
where
    T: std::str::FromStr,
    T::Err: std::fmt::Display,
{
    value
        .trim()
        .parse()
        .map_err(|err| format!("{spec:?} needs a numeric code, got {value:?} ({err})"))
}

fn parse_char(value: &str) -> Result<char, String> {
    let value = value.trim();
    if value.len() == 1 {
        return Ok(value.chars().next().unwrap());
    }
    if let Ok(code) = value.parse::<u32>() {
        return char::from_u32(code)
            .ok_or_else(|| format!("{code} is not a valid unicode code point"));
    }
    Err(format!(
        "{value:?} is neither a single character nor a code point"
    ))
}

/// Windows sleep() only becomes ~1 ms accurate once timeBeginPeriod(1) is set;
/// without it the default 15.6 ms granularity smashes high kps values.
struct HighPrecisionTimer;

impl HighPrecisionTimer {
    fn start() -> Self {
        #[cfg(windows)]
        unsafe {
            timeBeginPeriod(1);
        }
        Self
    }
}

impl Drop for HighPrecisionTimer {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            timeEndPeriod(1);
        }
    }
}

#[cfg(windows)]
#[link(name = "winmm")]
unsafe extern "system" {
    fn timeBeginPeriod(period: u32) -> u32;
    fn timeEndPeriod(period: u32) -> u32;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_output_specs() {
        assert!(matches!(
            "unicode;;e".parse::<Action>().unwrap(),
            Action::Key(EnigoKey::Unicode('e'))
        ));
        assert!(matches!(
            "unicode;;101".parse::<Action>().unwrap(),
            Action::Key(EnigoKey::Unicode('e'))
        ));
        assert!(matches!(
            "unknown;;65".parse::<Action>().unwrap(),
            Action::Key(EnigoKey::Other(65))
        ));
        assert!(matches!(
            "button;;left".parse::<Action>().unwrap(),
            Action::Button(EnigoButton::Left)
        ));
        assert!(matches!(
            "button;;2".parse::<Action>().unwrap(),
            Action::Button(EnigoButton::Right)
        ));
    }

    #[test]
    fn rejects_bad_output_specs() {
        assert!("button;;middle".parse::<Action>().is_err());
        assert!("key;;e".parse::<Action>().is_err());
        assert!("unknown;;".parse::<Action>().is_err());
        assert!("unknown".parse::<Action>().is_err());
        assert!("unicode;;😀😀".parse::<Action>().is_err());
    }

    #[test]
    fn parses_input_specs() {
        assert!(matches!(
            "button;;1".parse::<Trigger>().unwrap(),
            Trigger::Button(RdevButton::Unknown(1))
        ));
        // hex is not accepted, decimal only
        assert!("key;;0x87".parse::<Trigger>().is_err());
        assert!(matches!(
            "key;;135".parse::<Trigger>().unwrap(),
            Trigger::Key(RdevKey::Unknown(135))
        ));
        assert!("f13".parse::<Trigger>().is_err());
        assert!("button;;999".parse::<Trigger>().is_err());
    }

    #[test]
    fn trigger_never_matches_wrong_event_kind() {
        let button_trigger: Trigger = "button;;1".parse().unwrap();
        // A button trigger must never match real key events: the sentinel for
        // "no key trigger" must not be a key code any real event reports.
        assert_eq!(trigger_key(&button_trigger), RdevKey::Unknown(0));
        let key_trigger: Trigger = "key;;135".parse().unwrap();
        assert_eq!(trigger_button(&key_trigger), RdevButton::Unknown(0));
    }

    #[test]
    fn cycle_period_keeps_kps_as_presses_per_second() {
        assert_eq!(cycle_period(60, 3).unwrap(), Duration::from_millis(50));
        assert_eq!(cycle_period(1000, 1).unwrap(), Duration::from_micros(1000));
    }

    #[test]
    fn cycle_period_rejects_extremes() {
        assert!(cycle_period(0, 1).is_err());
        assert!(cycle_period(100_001, 1).is_err());
        assert!(cycle_period(60, 0).is_err());
        // The old truncation trap: huge kps used to yield a zero cycle.
        assert!(cycle_period(10_000_000_000, 3).is_err());
    }

    #[test]
    fn config_parses_example_shape() {
        let config: Config = toml::from_str(
            r#"
            kps = 60
            input_key = "button;;1"
            output_keys = ["unicode;;e", "unicode;;f", "button;;left"]
            debug_mode = false
            "#,
        )
        .unwrap();
        assert_eq!(config.kps, 60);
        assert_eq!(config.output_keys.len(), 3);
    }
}
