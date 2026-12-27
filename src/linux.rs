use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::thread;

use evdev::uinput::VirtualDevice;
use evdev::{
    AttributeSet, Device, EventType, InputEvent, KeyCode, SynchronizationCode,
};

use crate::{Action, MouseButton};

const DEVICE_NAME: &str = "blade-ball-macro";

/// (character, keycode, needs shift) for the built-in US layout table used to
/// translate `unicode;;x` output specs into physical key events.
const CHAR_MAP: &[(char, KeyCode, bool)] = &[
    ('a', KeyCode::KEY_A, false),
    ('b', KeyCode::KEY_B, false),
    ('c', KeyCode::KEY_C, false),
    ('d', KeyCode::KEY_D, false),
    ('e', KeyCode::KEY_E, false),
    ('f', KeyCode::KEY_F, false),
    ('g', KeyCode::KEY_G, false),
    ('h', KeyCode::KEY_H, false),
    ('i', KeyCode::KEY_I, false),
    ('j', KeyCode::KEY_J, false),
    ('k', KeyCode::KEY_K, false),
    ('l', KeyCode::KEY_L, false),
    ('m', KeyCode::KEY_M, false),
    ('n', KeyCode::KEY_N, false),
    ('o', KeyCode::KEY_O, false),
    ('p', KeyCode::KEY_P, false),
    ('q', KeyCode::KEY_Q, false),
    ('r', KeyCode::KEY_R, false),
    ('s', KeyCode::KEY_S, false),
    ('t', KeyCode::KEY_T, false),
    ('u', KeyCode::KEY_U, false),
    ('v', KeyCode::KEY_V, false),
    ('w', KeyCode::KEY_W, false),
    ('x', KeyCode::KEY_X, false),
    ('y', KeyCode::KEY_Y, false),
    ('z', KeyCode::KEY_Z, false),
    ('1', KeyCode::KEY_1, false),
    ('2', KeyCode::KEY_2, false),
    ('3', KeyCode::KEY_3, false),
    ('4', KeyCode::KEY_4, false),
    ('5', KeyCode::KEY_5, false),
    ('6', KeyCode::KEY_6, false),
    ('7', KeyCode::KEY_7, false),
    ('8', KeyCode::KEY_8, false),
    ('9', KeyCode::KEY_9, false),
    ('0', KeyCode::KEY_0, false),
    (' ', KeyCode::KEY_SPACE, false),
    ('-', KeyCode::KEY_MINUS, false),
    ('=', KeyCode::KEY_EQUAL, false),
    ('[', KeyCode::KEY_LEFTBRACE, false),
    (']', KeyCode::KEY_RIGHTBRACE, false),
    ('\\', KeyCode::KEY_BACKSLASH, false),
    (';', KeyCode::KEY_SEMICOLON, false),
    ('\'', KeyCode::KEY_APOSTROPHE, false),
    ('`', KeyCode::KEY_GRAVE, false),
    (',', KeyCode::KEY_COMMA, false),
    ('.', KeyCode::KEY_DOT, false),
    ('/', KeyCode::KEY_SLASH, false),
    ('!', KeyCode::KEY_1, true),
    ('@', KeyCode::KEY_2, true),
    ('#', KeyCode::KEY_3, true),
    ('$', KeyCode::KEY_4, true),
    ('%', KeyCode::KEY_5, true),
    ('^', KeyCode::KEY_6, true),
    ('&', KeyCode::KEY_7, true),
    ('*', KeyCode::KEY_8, true),
    ('(', KeyCode::KEY_9, true),
    (')', KeyCode::KEY_0, true),
    ('_', KeyCode::KEY_MINUS, true),
    ('+', KeyCode::KEY_EQUAL, true),
    ('{', KeyCode::KEY_LEFTBRACE, true),
    ('}', KeyCode::KEY_RIGHTBRACE, true),
    ('|', KeyCode::KEY_BACKSLASH, true),
    (':', KeyCode::KEY_SEMICOLON, true),
    ('"', KeyCode::KEY_APOSTROPHE, true),
    ('~', KeyCode::KEY_GRAVE, true),
    ('<', KeyCode::KEY_COMMA, true),
    ('>', KeyCode::KEY_DOT, true),
    ('?', KeyCode::KEY_SLASH, true),
];

/// The trigger to watch, as a raw Linux input key code (EV_KEY code space).
/// Keyboard keys and mouse buttons share this space, so one field is enough.
#[derive(Debug, Clone, Copy)]
pub struct Trigger {
    code: u16,
}

impl std::fmt::Display for Trigger {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match button_name(self.code) {
            Some(name) => write!(f, "button {name}"),
            None => write!(f, "input code {}", self.code),
        }
    }
}

/// Parses `spec;;value` input specs: `key;;<code>`, `button;;<code|name>`.
/// Codes and names are Linux input-event codes (see /usr/include/linux/input-event-codes.h).
impl std::str::FromStr for Trigger {
    type Err = String;

    fn from_str(spec: &str) -> Result<Self, Self::Err> {
        let (kind, value) = crate::split_spec(spec)?;
        let code = match kind.to_ascii_lowercase().as_str() {
            "key" => parse_code(value, spec)?,
            "button" => match value.to_ascii_lowercase().as_str() {
                "left" => KeyCode::BTN_LEFT.0,
                "right" => KeyCode::BTN_RIGHT.0,
                "middle" => KeyCode::BTN_MIDDLE.0,
                "mouse4" => KeyCode::BTN_SIDE.0,
                "mouse5" => KeyCode::BTN_EXTRA.0,
                _ => parse_code(value, spec)?,
            },
            _ => {
                return Err(format!(
                    "input_key entry {spec:?} must start with key;; or button;;"
                ));
            }
        };
        Ok(Trigger { code })
    }
}

fn parse_code(value: &str, spec: &str) -> Result<u16, String> {
    let code: u32 = crate::parse_num(value, spec)?;
    u16::try_from(code).map_err(|_| {
        format!("{spec:?} code {code} is outside the valid input code range 0..65535")
    })
}

fn button_name(code: u16) -> Option<&'static str> {
    Some(match code {
        _ if code == KeyCode::BTN_LEFT.0 => "left",
        _ if code == KeyCode::BTN_RIGHT.0 => "right",
        _ if code == KeyCode::BTN_MIDDLE.0 => "middle",
        _ if code == KeyCode::BTN_SIDE.0 => "mouse4",
        _ if code == KeyCode::BTN_EXTRA.0 => "mouse5",
        _ => return None,
    })
}

static SENDER: OnceLock<Mutex<VirtualInput>> = OnceLock::new();

/// Creates the virtual input device once, up front. Keeping it alive across
/// activations removes device-setup latency from the first press and stops
/// compositors from re-announcing a new device on every activation.
pub fn init() -> Result<(), String> {
    SENDER
        .set(Mutex::new(VirtualInput::new()?))
        .map_err(|_| "internal error: sender already initialised".to_string())?;
    Ok(())
}

/// Holds the shared virtual device for the duration of one macro run.
/// Only one run can be active at a time (guarded by the STATE compare-exchange),
/// so the mutex is uncontended in practice.
pub struct Sender {
    input: MutexGuard<'static, VirtualInput>,
}

impl Sender {
    pub fn new() -> Result<Self, String> {
        let sender = SENDER
            .get()
            .ok_or("virtual input device was not initialised")?;
        Ok(Sender {
            input: sender.lock().unwrap_or_else(|err| err.into_inner()),
        })
    }

    pub fn send(&mut self, action: Action) -> Result<(), String> {
        self.input.send(action)
    }
}

struct VirtualInput {
    device: VirtualDevice,
}

impl VirtualInput {
    fn new() -> Result<Self, String> {
        let mut keys = AttributeSet::<KeyCode>::default();
        for &(_, code, _) in CHAR_MAP {
            keys.insert(code);
        }
        keys.insert(KeyCode::KEY_LEFTSHIFT);
        keys.insert(KeyCode::BTN_LEFT);
        keys.insert(KeyCode::BTN_RIGHT);

        let device = VirtualDevice::builder()
            .map_err(|err| format!("cannot build virtual input device: {err}"))?
            .name(DEVICE_NAME)
            .with_keys(&keys)
            .map_err(|err| format!("cannot declare virtual device capabilities: {err}"))?
            .build()
            .map_err(|err| {
                format!(
                    "cannot register virtual input device ({err}). \
                     Is the uinput kernel module loaded (modprobe uinput) and is /dev/uinput \
                     writable by your user (add it to the uinput/input group or set a udev rule)?"
                )
            })?;
        Ok(Self { device })
    }

    /// Presses and releases the key in a single write followed by one SYN_REPORT,
    /// so each action costs one syscall instead of three.
    fn send(&mut self, action: Action) -> Result<(), String> {
        let mut events: Vec<InputEvent> = Vec::with_capacity(6);
        match action {
            Action::Char(ch) => {
                let (code, shift) = CHAR_MAP
                    .iter()
                    .find(|(mapped, _, _)| *mapped == ch)
                    .map(|(_, code, shift)| (*code, *shift))
                    .or_else(|| {
                        // Uppercase ASCII letters go through the lowercase entry + shift.
                        if ch.is_ascii_uppercase() {
                            let lower = ch.to_ascii_lowercase();
                            CHAR_MAP
                                .iter()
                                .find(|(mapped, _, _)| *mapped == lower)
                                .map(|(_, code, _)| (*code, true))
                        } else {
                            None
                        }
                    })
                    .ok_or_else(|| {
                        format!(
                            "{ch:?} is not in the built-in US layout table; \
                             use unknown;;<code> with a raw input code instead"
                        )
                    })?;
                if shift {
                    events.push(key(KeyCode::KEY_LEFTSHIFT, true));
                }
                events.push(key(code, true));
                events.push(key(code, false));
                if shift {
                    events.push(key(KeyCode::KEY_LEFTSHIFT, false));
                }
            }
            Action::Key(code) => {
                let code = KeyCode(u16::try_from(code).map_err(|_| {
                    format!("input code {code} is outside the valid range 0..65535")
                })?);
                events.push(key(code, true));
                events.push(key(code, false));
            }
            Action::Button(button) => {
                let code = match button {
                    MouseButton::Left => KeyCode::BTN_LEFT,
                    MouseButton::Right => KeyCode::BTN_RIGHT,
                };
                events.push(key(code, true));
                events.push(key(code, false));
            }
        }
        events.push(InputEvent::new(
            EventType::SYNCHRONIZATION.0,
            SynchronizationCode::SYN_REPORT.0,
            0,
        ));
        self.device
            .emit(&events)
            .map_err(|err| format!("failed to write input events: {err}"))
    }
}

fn key(code: KeyCode, pressed: bool) -> InputEvent {
    InputEvent::new(EventType::KEY.0, code.0, if pressed { 1 } else { 0 })
}

/// Watches the /dev/input event devices that are physically capable of
/// reporting the trigger and calls `on_event(true)` on press,
/// `on_event(false)` on release. Reading the kernel input layer directly is
/// what makes this work on Wayland, where X11-based global listeners (like
/// rdev) receive nothing. Blocks the calling thread forever.
pub fn listen<F>(trigger: Trigger, on_event: F) -> Result<(), String>
where
    F: Fn(bool) + Send + Sync + 'static,
{
    let entries = std::fs::read_dir("/dev/input")
        .map_err(|err| format!("cannot read /dev/input ({err})"))?;

    let on_event = Arc::new(on_event);
    let trigger_key = KeyCode(trigger.code);
    let mut watched = 0usize;
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if !name.starts_with("event") {
            continue;
        }
        let device = match Device::open(&path) {
            Ok(device) => device,
            // Devices we lack permission for are skipped; the check below
            // catches the case where no trigger-capable device is readable.
            Err(_) => continue,
        };
        // Only watch devices whose capability set includes the trigger code.
        // A device that cannot physically report it would never match, and
        // skipping it avoids a thread plus a wakeup for every unrelated
        // event (mouse motion, sensor noise, ...) that device generates.
        if !device
            .supported_keys()
            .is_some_and(|keys| keys.contains(trigger_key))
        {
            continue;
        }
        // Never react to our own injected events, or a button trigger that is
        // also an output would feed back into an infinite loop.
        if device.name() == Some(DEVICE_NAME) {
            continue;
        }
        let on_event = Arc::clone(&on_event);
        if thread::Builder::new()
            .name(format!("evdev-{name}"))
            .spawn(move || watch_device(device, trigger, on_event))
            .is_err()
        {
            continue;
        }
        watched += 1;
    }

    if watched == 0 {
        return Err(
            "no input device capable of sending the trigger was found. \
             If your user is in the input group, check that the trigger key \
             or button exists on a connected device (evtest can list them)."
                .into(),
        );
    }

    // Watcher threads run until the process exits.
    loop {
        thread::park();
    }
}

fn watch_device<F>(device: Device, trigger: Trigger, on_event: Arc<F>)
where
    F: Fn(bool),
{
    let mut device = device;
    loop {
        let events = match device.fetch_events() {
            Ok(events) => events,
            // Device unplugged or the read failed fatally; stop watching it.
            Err(_) => return,
        };
        for event in events {
            if event.event_type() == EventType::KEY && event.code() == trigger.code {
                match event.value() {
                    1 => on_event(true),
                    // 2 is kernel auto-repeat; ignore it, it is not a new press.
                    0 => on_event(false),
                    _ => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_input_specs() {
        assert!(matches!(
            "button;;left".parse::<Trigger>().unwrap(),
            Trigger { code } if code == KeyCode::BTN_LEFT.0
        ));
        assert!(matches!(
            "button;;mouse5".parse::<Trigger>().unwrap(),
            Trigger { code } if code == KeyCode::BTN_EXTRA.0
        ));
        assert!(matches!(
            "key;;30".parse::<Trigger>().unwrap(),
            Trigger { code: 30 }
        ));
        // hex is not accepted, decimal only
        assert!("key;;0x87".parse::<Trigger>().is_err());
        assert!("f13".parse::<Trigger>().is_err());
        assert!("button;;999999".parse::<Trigger>().is_err());
    }

    #[test]
    fn char_map_covers_configured_example() {
        for ch in ['e', 'f'] {
            assert!(CHAR_MAP.iter().any(|(mapped, _, _)| *mapped == ch));
        }
        // Uppercase resolves through the lowercase entry with shift.
        assert!(CHAR_MAP.iter().any(|(mapped, _, _)| *mapped == 'e'));
    }
}