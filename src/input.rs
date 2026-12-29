// SPDX-License-Identifier: GPL-3.0-only

//! What the program in the terminal is sent for keys and the mouse, following
//! xterm: <https://invisible-island.net/xterm/ctlseqs/ctlseqs.html>

use gpui::{Keystroke, Modifiers};

/// xterm's number for the modifiers held with a special key: 1 is none.
fn modifier_number(held: Modifiers) -> u8 {
    1 + u8::from(held.shift)
        + 2 * u8::from(held.alt)
        + 4 * u8::from(held.control)
        + 8 * u8::from(held.platform)
}

/// The control code of Ctrl and `key`.
fn control_code(key: &str) -> Option<u8> {
    let mut chars = key.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        return (key == "space").then_some(0);
    };
    Some(match c {
        'a'..='z' => c as u8 - b'a' + 1,
        '@' | '2' => 0,
        '[' | '3' => 0x1b,
        '\\' | '4' => 0x1c,
        ']' | '5' => 0x1d,
        '^' | '6' => 0x1e,
        '_' | '/' | '7' => 0x1f,
        '?' | '8' => 0x7f,
        _ => return None,
    })
}

/// The bytes for `keystroke`, or `None` when it is plain typing, which arrives
/// through the input method instead.
pub fn key_bytes(keystroke: &Keystroke, app_cursor: bool) -> Option<Vec<u8>> {
    let held = keystroke.modifiers;
    let number = modifier_number(held);
    // `ESC [ n ~`
    let tilde = |code: u8| {
        Some(if number == 1 {
            format!("\x1b[{code}~").into_bytes()
        } else {
            format!("\x1b[{code};{number}~").into_bytes()
        })
    };
    // `ESC [ X`, or `ESC O X` when the program asked for that.
    let lettered = |letter: char, ss3: bool| {
        Some(if number != 1 {
            format!("\x1b[1;{number}{letter}").into_bytes()
        } else if ss3 {
            format!("\x1bO{letter}").into_bytes()
        } else {
            format!("\x1b[{letter}").into_bytes()
        })
    };
    // Alt is sent as an escape ahead of the key.
    let prefixed = |bytes: &[u8]| {
        let mut out = Vec::with_capacity(bytes.len() + 1);
        if held.alt {
            out.push(0x1b);
        }
        out.extend_from_slice(bytes);
        Some(out)
    };

    match keystroke.key.as_str() {
        "up" => lettered('A', app_cursor),
        "down" => lettered('B', app_cursor),
        "right" => lettered('C', app_cursor),
        "left" => lettered('D', app_cursor),
        "home" => lettered('H', app_cursor),
        "end" => lettered('F', app_cursor),
        "f1" => lettered('P', true),
        "f2" => lettered('Q', true),
        "f3" => lettered('R', true),
        "f4" => lettered('S', true),
        "f5" => tilde(15),
        "f6" => tilde(17),
        "f7" => tilde(18),
        "f8" => tilde(19),
        "f9" => tilde(20),
        "f10" => tilde(21),
        "f11" => tilde(23),
        "f12" => tilde(24),
        "insert" => tilde(2),
        "delete" => tilde(3),
        "pageup" => tilde(5),
        "pagedown" => tilde(6),
        "backspace" => prefixed(if held.control { b"\x08" } else { b"\x7f" }),
        "enter" => prefixed(b"\r"),
        "escape" => prefixed(b"\x1b"),
        "tab" => prefixed(if held.shift { b"\x1b[Z" } else { b"\t" }),
        _ if held.platform => None,
        key if held.control => control_code(key).and_then(|code| prefixed(&[code])),
        "space" if held.alt => prefixed(b" "),
        _ if held.alt => {
            let typed = keystroke.key_char.as_deref().unwrap_or(&keystroke.key);
            (typed.chars().count() == 1)
                .then(|| prefixed(typed.as_bytes()))
                .flatten()
        }
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Button {
    Left,
    Middle,
    Right,
    WheelUp,
    WheelDown,
    WheelLeft,
    WheelRight,
}

impl Button {
    fn code(self) -> u8 {
        match self {
            Self::Left => 0,
            Self::Middle => 1,
            Self::Right => 2,
            Self::WheelUp => 64,
            Self::WheelDown => 65,
            Self::WheelLeft => 66,
            Self::WheelRight => 67,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MouseKind {
    Press,
    Release,
    /// Moved with the button held.
    Drag,
}

/// How the program asked to hear about the mouse.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MouseEncoding {
    Sgr,
    Utf8,
    Normal,
}

/// The report of the mouse at `column` and `row`, or `None` when that cell is
/// further than the encoding can say.
pub fn mouse_bytes(
    encoding: MouseEncoding,
    kind: MouseKind,
    button: Button,
    held: Modifiers,
    column: usize,
    row: usize,
) -> Option<Vec<u8>> {
    let modifiers = 4 * u8::from(held.shift) + 8 * u8::from(held.alt) + 16 * u8::from(held.control);
    let motion = if kind == MouseKind::Drag { 32 } else { 0 };

    if encoding == MouseEncoding::Sgr {
        let code = button.code() + modifiers + motion;
        let end = if kind == MouseKind::Release { 'm' } else { 'M' };
        return Some(format!("\x1b[<{code};{};{}{end}", column + 1, row + 1).into_bytes());
    }

    // The old encodings cannot say which button was let go.
    let code = if kind == MouseKind::Release {
        3
    } else {
        button.code() + motion
    };
    let utf8 = encoding == MouseEncoding::Utf8;
    let most = if utf8 { 2015 } else { 223 };
    if column >= most || row >= most {
        return None;
    }
    let mut out = vec![0x1b, b'[', b'M', 32 + code + modifiers];
    for position in [column, row] {
        let value = 32 + 1 + position as u32;
        if utf8 {
            let mut buffer = [0; 4];
            let c = char::from_u32(value)?;
            out.extend_from_slice(c.encode_utf8(&mut buffer).as_bytes());
        } else {
            out.push(u8::try_from(value).ok()?);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(keys: &'static str, app_cursor: bool) -> Option<Vec<u8>> {
        key_bytes(&Keystroke::parse(keys).expect("a keystroke"), app_cursor)
    }

    #[test]
    fn special_keys_follow_xterm() {
        assert_eq!(key("up", false).unwrap(), b"\x1b[A");
        assert_eq!(key("up", true).unwrap(), b"\x1bOA");
        assert_eq!(key("ctrl-up", true).unwrap(), b"\x1b[1;5A");
        assert_eq!(key("f1", false).unwrap(), b"\x1bOP");
        assert_eq!(key("shift-f5", false).unwrap(), b"\x1b[15;2~");
        assert_eq!(key("delete", false).unwrap(), b"\x1b[3~");
        assert_eq!(key("shift-tab", false).unwrap(), b"\x1b[Z");
        assert_eq!(key("enter", false).unwrap(), b"\r");
        assert_eq!(key("alt-backspace", false).unwrap(), b"\x1b\x7f");
        assert_eq!(key("ctrl-backspace", false).unwrap(), b"\x08");
    }

    #[test]
    fn control_and_alt_keys() {
        assert_eq!(key("ctrl-a", false).unwrap(), [1]);
        assert_eq!(key("ctrl-d", false).unwrap(), [4]);
        assert_eq!(key("ctrl-space", false).unwrap(), [0]);
        assert_eq!(key("ctrl-_", false).unwrap(), [0x1f]);
        assert_eq!(key("ctrl-alt-a", false).unwrap(), [0x1b, 1]);
        assert_eq!(key("alt-b", false).unwrap(), b"\x1bb");
        // Plain typing goes through the input method.
        assert_eq!(key("a", false), None);
        assert_eq!(key("space", false), None);
    }

    #[test]
    fn mouse_reports() {
        let none = Modifiers::default();
        let report =
            |encoding, kind, column| mouse_bytes(encoding, kind, Button::Left, none, column, 1);
        assert_eq!(
            report(MouseEncoding::Sgr, MouseKind::Press, 4).unwrap(),
            b"\x1b[<0;5;2M"
        );
        assert_eq!(
            report(MouseEncoding::Sgr, MouseKind::Release, 4).unwrap(),
            b"\x1b[<0;5;2m"
        );
        assert_eq!(
            report(MouseEncoding::Normal, MouseKind::Drag, 4).unwrap(),
            [0x1b, b'[', b'M', 64, 37, 34]
        );
        assert_eq!(report(MouseEncoding::Normal, MouseKind::Press, 223), None);
        assert_eq!(
            report(MouseEncoding::Utf8, MouseKind::Press, 200)
                .unwrap()
                .len(),
            7
        );
    }
}
