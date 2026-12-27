# blade-ball-macro

Hold a key or mouse button to spam a configured sequence of key presses / mouse clicks.

Current keybinds:
- Hold Mouse5: use macro

## Platform support

- **Linux (X11 and Wayland)**: reads input directly from the kernel
  (`/dev/input` via evdev) and injects through a virtual device (uinput).
  No X11 required — works natively on Wayland.
- **Windows / macOS**: uses rdev + enigo (X11-only stacks cannot work on Wayland).

## Linux setup

The macro needs read access to `/dev/input/event*` and write access to
`/dev/uinput`:

```sh
# read input devices (log out and back in after this)
sudo usermod -aG input $USER

# write the virtual output device
sudo modprobe uinput
echo 'KERNEL=="uinput", GROUP="input", MODE="0660"' | sudo tee /etc/udev/rules.d/99-uinput.rules
sudo udevadm control --reload && sudo udevadm trigger -s input
# log out and back in again
```

## Key codes on Linux

Codes are Linux input-event codes from
`/usr/include/linux/input-event-codes.h` (or `evtest`). Common values:

| Spec | Meaning |
| --- | --- |
| `key;;30` | `a` on a standard PC keyboard |
| `key;;1` | Escape |
| `button;;left` | left mouse button (`BTN_LEFT`, 272) |
| `button;;right` | right mouse button |
| `button;;middle` | middle mouse button |
| `button;;mouse4` / `button;;mouse5` | side buttons |

`unicode;;<char>` output specs are mapped through a built-in US layout table
(letters, digits, and common punctuation, including shifted symbols).
Characters outside the table need `unknown;;<code>` instead.

Note: numeric codes on Linux are raw input-event codes (`BTN_LEFT` is 272,
not 1). Prefer the button names (`left`, `right`, `mouse5`, ...) for portability.

## Key codes on Windows

Key codes are Windows virtual-key codes (VK_*, see
[Microsoft's docs](https://learn.microsoft.com/en-us/windows/win32/inputdev/virtual-key-codes)),
e.g. `key;;65` is `A`. Mouse buttons:

| Spec | Meaning |
| --- | --- |
| `button;;left` | left mouse button |
| `button;;right` | right mouse button |
| `button;;middle` | middle mouse button |
| `button;;mouse4` (= `button;;1`) | side button 1 (XBUTTON1) |
| `button;;mouse5` (= `button;;2`) | side button 2 (XBUTTON2) |

Numeric `button;;N` values are XBUTTON numbers on Windows (1 and 2 only),
while on Linux they are raw input-event codes — prefer the names.