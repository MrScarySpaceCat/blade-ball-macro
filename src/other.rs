use enigo::{
    Button as EnigoButton, Direction::Click, Enigo, Key as EnigoKey, Keyboard, Mouse, Settings,
};
use rdev::{Button as RdevButton, EventType, Key as RdevKey};
use rdev::listen as rdev_listen;

use crate::{Action, MouseButton};

/// What stops the macro. Mirrors the two supported `input_key` specs.
#[derive(Debug, Clone, Copy)]
pub enum Trigger {
    Key(RdevKey),
    Button(RdevButton),
}

impl std::fmt::Display for Trigger {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match *self {
            Trigger::Key(RdevKey::Unknown(code)) => write!(f, "key {code}"),
            Trigger::Key(key) => write!(f, "{key:?}"),
            Trigger::Button(RdevButton::Unknown(1)) => write!(f, "button mouse4"),
            Trigger::Button(RdevButton::Unknown(2)) => write!(f, "button mouse5"),
            Trigger::Button(RdevButton::Unknown(code)) => write!(f, "button {code}"),
            Trigger::Button(button) => write!(f, "{button:?}"),
        }
    }
}

/// Parses `spec;;value` input specs: `key;;<code>`, `button;;<code>`.
impl std::str::FromStr for Trigger {
    type Err = String;

    fn from_str(spec: &str) -> Result<Self, Self::Err> {
        let (kind, value) = crate::split_spec(spec)?;
        match kind.to_ascii_lowercase().as_str() {
            "key" => Ok(Trigger::Key(RdevKey::Unknown(crate::parse_num(
                value, spec,
            )?))),
            "button" => match value.to_ascii_lowercase().as_str() {
                "left" => Ok(Trigger::Button(RdevButton::Left)),
                "right" => Ok(Trigger::Button(RdevButton::Right)),
                "middle" => Ok(Trigger::Button(RdevButton::Middle)),
                // Windows reports side buttons as XBUTTON1/XBUTTON2.
                "mouse4" => Ok(Trigger::Button(RdevButton::Unknown(1))),
                "mouse5" => Ok(Trigger::Button(RdevButton::Unknown(2))),
                _ => Ok(Trigger::Button(RdevButton::Unknown(crate::parse_num(
                    value, spec,
                )?))),
            },
            _ => Err(format!(
                "input_key entry {spec:?} must start with key;; or button;;"
            )),
        }
    }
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

pub fn init() -> Result<(), String> {
    Ok(())
}

/// Wraps an enigo handle for the duration of one macro run.
pub struct Sender(Enigo);

impl Sender {
    pub fn new() -> Result<Self, String> {
        Enigo::new(&Settings::default())
            .map(Sender)
            .map_err(|err| format!("{err}. Is the game window focused?"))
    }

    pub fn send(&mut self, action: Action) -> Result<(), String> {
        match action {
            Action::Char(ch) => self
                .0
                .key(EnigoKey::Unicode(ch), Click)
                .map_err(|err| format!("{err:?}")),
            Action::Key(code) => self
                .0
                .key(EnigoKey::Other(code), Click)
                .map_err(|err| format!("{err:?}")),
            Action::Button(button) => self
                .0
                .button(
                    match button {
                        MouseButton::Left => EnigoButton::Left,
                        MouseButton::Right => EnigoButton::Right,
                    },
                    Click,
                )
                .map_err(|err| format!("{err:?}")),
        }
    }
}

/// Watches global input and calls `on_event(true)` on trigger press,
/// `on_event(false)` on release. Blocks the calling thread forever.
pub fn listen<F>(trigger: Trigger, on_event: F) -> Result<(), String>
where
    F: Fn(bool) + Send + 'static,
{
    rdev_listen(move |event| match event.event_type {
        EventType::ButtonPress(button) if button == trigger_button(&trigger) => on_event(true),
        EventType::ButtonRelease(button) if button == trigger_button(&trigger) => on_event(false),
        EventType::KeyPress(key) if key == trigger_key(&trigger) => on_event(true),
        EventType::KeyRelease(key) if key == trigger_key(&trigger) => on_event(false),
        _ => {}
    })
    .map_err(|err| format!("{err:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_input_specs() {
        assert!(matches!(
            "button;;left".parse::<Trigger>().unwrap(),
            Trigger::Button(RdevButton::Left)
        ));
        assert!(matches!(
            "button;;mouse5".parse::<Trigger>().unwrap(),
            Trigger::Button(RdevButton::Unknown(2))
        ));
        assert!(matches!(
            "button;;middle".parse::<Trigger>().unwrap(),
            Trigger::Button(RdevButton::Middle)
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
        let button_trigger: Trigger = "button;;left".parse().unwrap();
        // A button trigger must never match real key events: the sentinel for
        // "no key trigger" must not be a key code any real event reports.
        assert_eq!(trigger_key(&button_trigger), RdevKey::Unknown(0));
        let key_trigger: Trigger = "key;;135".parse().unwrap();
        assert_eq!(trigger_button(&key_trigger), RdevButton::Unknown(0));
    }
}