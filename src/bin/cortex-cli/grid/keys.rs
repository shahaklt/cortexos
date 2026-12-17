//! Keyboard: grid commands (prefix and direct Alt shortcuts) and encoding keys for a child's PTY.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NewKind {
    Shell,
    Claude,
    Codex,
    Cortex,
    Aws,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cmd {
    Focus(usize),
    Move(Dir),
    Zoom,
    New(NewKind),
    Restart,
    Close,
    Save,
    Quit,
    Help,
}

/// Ctrl+Space (a NUL byte arrives as Ctrl+Space, some terminals report Ctrl+@).
pub fn is_prefix(key: &KeyEvent) -> bool {
    key.modifiers.contains(KeyModifiers::CONTROL)
        && !key.modifiers.contains(KeyModifiers::ALT)
        && matches!(key.code, KeyCode::Char(' ') | KeyCode::Char('@'))
}

/// The command a key means once the prefix was pressed (or with Alt held).
pub fn command(code: KeyCode) -> Option<Cmd> {
    Some(match code {
        KeyCode::Char(c @ '1'..='9') => Cmd::Focus(c as usize - '1' as usize),
        KeyCode::Left => Cmd::Move(Dir::Left),
        KeyCode::Right => Cmd::Move(Dir::Right),
        KeyCode::Up => Cmd::Move(Dir::Up),
        KeyCode::Down => Cmd::Move(Dir::Down),
        KeyCode::Char(c) => match c.to_ascii_lowercase() {
            'z' => Cmd::Zoom,
            'n' => Cmd::New(NewKind::Shell),
            'c' => Cmd::New(NewKind::Claude),
            'x' => Cmd::New(NewKind::Codex),
            'g' => Cmd::New(NewKind::Cortex),
            'a' => Cmd::New(NewKind::Aws),
            'r' => Cmd::Restart,
            'w' => Cmd::Close,
            's' => Cmd::Save,
            'q' => Cmd::Quit,
            '?' | '/' => Cmd::Help,
            _ => return None,
        },
        _ => return None,
    })
}

/// A direct shortcut: Alt plus a command key, no Ctrl.
pub fn direct(key: &KeyEvent) -> Option<Cmd> {
    if key.modifiers.contains(KeyModifiers::ALT) && !key.modifiers.contains(KeyModifiers::CONTROL) {
        command(key.code)
    } else {
        None
    }
}

fn modifier_param(mods: KeyModifiers) -> u8 {
    1 + u8::from(mods.contains(KeyModifiers::SHIFT))
        + 2 * u8::from(mods.contains(KeyModifiers::ALT))
        + 4 * u8::from(mods.contains(KeyModifiers::CONTROL))
}

fn csi_letter(letter: char, mods: KeyModifiers, app_cursor: bool) -> Vec<u8> {
    let plain = !mods.intersects(KeyModifiers::SHIFT | KeyModifiers::ALT | KeyModifiers::CONTROL);
    if plain {
        let lead = if app_cursor { "\x1bO" } else { "\x1b[" };
        format!("{lead}{letter}").into_bytes()
    } else {
        format!("\x1b[1;{}{letter}", modifier_param(mods)).into_bytes()
    }
}

fn csi_tilde(number: u8, mods: KeyModifiers) -> Vec<u8> {
    let plain = !mods.intersects(KeyModifiers::SHIFT | KeyModifiers::ALT | KeyModifiers::CONTROL);
    if plain { format!("\x1b[{number}~").into_bytes() } else { format!("\x1b[{number};{}~", modifier_param(mods)).into_bytes() }
}

/// What to write to the child's PTY for a key. Empty when the key means nothing to a terminal.
pub fn encode(key: &KeyEvent, app_cursor: bool) -> Vec<u8> {
    let mods = key.modifiers;
    let alt = mods.contains(KeyModifiers::ALT);
    let ctrl = mods.contains(KeyModifiers::CONTROL);
    let shift = mods.contains(KeyModifiers::SHIFT);
    let with_esc = |mut bytes: Vec<u8>| {
        if alt {
            bytes.insert(0, 0x1b);
        }
        bytes
    };
    match key.code {
        KeyCode::Char(c) => {
            if ctrl {
                let byte = match c {
                    'a'..='z' => Some(c as u8 - b'a' + 1),
                    'A'..='Z' => Some(c as u8 - b'A' + 1),
                    ' ' | '@' | '2' => Some(0),
                    '[' | '3' => Some(0x1b),
                    '\\' | '4' => Some(0x1c),
                    ']' | '5' => Some(0x1d),
                    '^' | '6' => Some(0x1e),
                    '_' | '7' | '-' | '/' => Some(0x1f),
                    '?' | '8' => Some(0x7f),
                    _ => None,
                };
                return match byte {
                    Some(b) => with_esc(vec![b]),
                    None => Vec::new(),
                };
            }
            let mut buf = [0u8; 4];
            with_esc(c.encode_utf8(&mut buf).as_bytes().to_vec())
        }
        KeyCode::Enter => {
            if shift || alt { b"\x1b\r".to_vec() } else { b"\r".to_vec() }
        }
        KeyCode::Backspace => with_esc(vec![if ctrl { 0x08 } else { 0x7f }]),
        KeyCode::Tab => with_esc(b"\t".to_vec()),
        KeyCode::BackTab => b"\x1b[Z".to_vec(),
        KeyCode::Esc => with_esc(vec![0x1b]),
        KeyCode::Up => csi_letter('A', mods, app_cursor),
        KeyCode::Down => csi_letter('B', mods, app_cursor),
        KeyCode::Right => csi_letter('C', mods, app_cursor),
        KeyCode::Left => csi_letter('D', mods, app_cursor),
        KeyCode::Home => csi_letter('H', mods, app_cursor),
        KeyCode::End => csi_letter('F', mods, app_cursor),
        KeyCode::Insert => csi_tilde(2, mods),
        KeyCode::Delete => csi_tilde(3, mods),
        KeyCode::PageUp => csi_tilde(5, mods),
        KeyCode::PageDown => csi_tilde(6, mods),
        KeyCode::F(n) => match n {
            1..=4 => {
                let letter = ['P', 'Q', 'R', 'S'][(n - 1) as usize];
                let plain = !mods.intersects(KeyModifiers::SHIFT | KeyModifiers::ALT | KeyModifiers::CONTROL);
                if plain { format!("\x1bO{letter}").into_bytes() } else { format!("\x1b[1;{}{letter}", modifier_param(mods)).into_bytes() }
            }
            5..=12 => {
                let number = [15, 17, 18, 19, 20, 21, 23, 24][(n - 5) as usize];
                csi_tilde(number, mods)
            }
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// An SGR mouse wheel report for a child that asked for mouse events (0-based cell).
pub fn wheel_report(up: bool, col: u16, row: u16) -> Vec<u8> {
    format!("\x1b[<{};{};{}M", if up { 64 } else { 65 }, col + 1, row + 1).into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(code: KeyCode, mods: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, mods)
    }
    fn enc(code: KeyCode, mods: KeyModifiers) -> Vec<u8> {
        encode(&k(code, mods), false)
    }
    const NONE: KeyModifiers = KeyModifiers::NONE;

    #[test]
    fn plain_and_control_characters() {
        assert_eq!(enc(KeyCode::Char('a'), NONE), b"a");
        assert_eq!(enc(KeyCode::Char('é'), NONE), "é".as_bytes());
        assert_eq!(enc(KeyCode::Char('A'), KeyModifiers::SHIFT), b"A");
        assert_eq!(enc(KeyCode::Char('c'), KeyModifiers::CONTROL), vec![3]);
        assert_eq!(enc(KeyCode::Char('d'), KeyModifiers::CONTROL), vec![4]);
        assert_eq!(enc(KeyCode::Char('z'), KeyModifiers::CONTROL), vec![26]);
        assert_eq!(enc(KeyCode::Char('['), KeyModifiers::CONTROL), vec![27]);
        assert_eq!(enc(KeyCode::Char(' '), KeyModifiers::CONTROL), vec![0]);
        assert_eq!(enc(KeyCode::Char('/'), KeyModifiers::CONTROL), vec![0x1f], "Ctrl+/ is undo in readline");
        assert_eq!(enc(KeyCode::Char('b'), KeyModifiers::ALT), b"\x1bb");
        assert_eq!(enc(KeyCode::Char('a'), KeyModifiers::ALT | KeyModifiers::CONTROL), b"\x1b\x01");
    }

    #[test]
    fn editing_keys() {
        assert_eq!(enc(KeyCode::Enter, NONE), b"\r");
        assert_eq!(enc(KeyCode::Enter, KeyModifiers::SHIFT), b"\x1b\r");
        assert_eq!(enc(KeyCode::Enter, KeyModifiers::ALT), b"\x1b\r");
        assert_eq!(enc(KeyCode::Backspace, NONE), vec![0x7f]);
        assert_eq!(enc(KeyCode::Backspace, KeyModifiers::ALT), vec![0x1b, 0x7f]);
        assert_eq!(enc(KeyCode::Tab, NONE), b"\t");
        assert_eq!(enc(KeyCode::BackTab, KeyModifiers::SHIFT), b"\x1b[Z");
        assert_eq!(enc(KeyCode::Esc, NONE), vec![0x1b]);
        assert_eq!(enc(KeyCode::Delete, NONE), b"\x1b[3~");
        assert_eq!(enc(KeyCode::Insert, NONE), b"\x1b[2~");
        assert_eq!(enc(KeyCode::PageUp, NONE), b"\x1b[5~");
        assert_eq!(enc(KeyCode::PageDown, NONE), b"\x1b[6~");
        assert_eq!(enc(KeyCode::Delete, KeyModifiers::CONTROL), b"\x1b[3;5~");
    }

    #[test]
    fn arrows_follow_application_cursor_mode_and_modifiers() {
        assert_eq!(encode(&k(KeyCode::Up, NONE), false), b"\x1b[A");
        assert_eq!(encode(&k(KeyCode::Up, NONE), true), b"\x1bOA");
        assert_eq!(encode(&k(KeyCode::Left, NONE), true), b"\x1bOD");
        assert_eq!(encode(&k(KeyCode::Up, KeyModifiers::CONTROL), false), b"\x1b[1;5A");
        assert_eq!(encode(&k(KeyCode::Right, KeyModifiers::CONTROL), true), b"\x1b[1;5C");
        assert_eq!(encode(&k(KeyCode::Left, KeyModifiers::ALT), false), b"\x1b[1;3D");
        assert_eq!(encode(&k(KeyCode::Down, KeyModifiers::SHIFT), false), b"\x1b[1;2B");
        assert_eq!(encode(&k(KeyCode::Home, NONE), false), b"\x1b[H");
        assert_eq!(encode(&k(KeyCode::End, NONE), true), b"\x1bOF");
    }

    #[test]
    fn function_keys() {
        assert_eq!(enc(KeyCode::F(1), NONE), b"\x1bOP");
        assert_eq!(enc(KeyCode::F(4), NONE), b"\x1bOS");
        assert_eq!(enc(KeyCode::F(5), NONE), b"\x1b[15~");
        assert_eq!(enc(KeyCode::F(10), NONE), b"\x1b[21~");
        assert_eq!(enc(KeyCode::F(12), NONE), b"\x1b[24~");
        assert_eq!(enc(KeyCode::F(5), KeyModifiers::CONTROL), b"\x1b[15;5~");
        assert_eq!(enc(KeyCode::F(2), KeyModifiers::SHIFT), b"\x1b[1;2Q");
        assert!(enc(KeyCode::F(13), NONE).is_empty());
    }

    #[test]
    fn prefix_and_commands() {
        assert!(is_prefix(&k(KeyCode::Char(' '), KeyModifiers::CONTROL)));
        assert!(is_prefix(&k(KeyCode::Char('@'), KeyModifiers::CONTROL)));
        assert!(!is_prefix(&k(KeyCode::Char(' '), NONE)));
        assert_eq!(command(KeyCode::Char('1')), Some(Cmd::Focus(0)));
        assert_eq!(command(KeyCode::Char('9')), Some(Cmd::Focus(8)));
        assert_eq!(command(KeyCode::Char('0')), None);
        assert_eq!(command(KeyCode::Left), Some(Cmd::Move(Dir::Left)));
        assert_eq!(command(KeyCode::Char('z')), Some(Cmd::Zoom));
        assert_eq!(command(KeyCode::Char('a')), Some(Cmd::New(NewKind::Aws)));
        assert_eq!(command(KeyCode::Char('q')), Some(Cmd::Quit));
        assert_eq!(command(KeyCode::Char('?')), Some(Cmd::Help));
        assert_eq!(command(KeyCode::Char('j')), None);
    }

    #[test]
    fn direct_shortcuts_need_alt_and_not_ctrl() {
        assert_eq!(direct(&k(KeyCode::Char('2'), KeyModifiers::ALT)), Some(Cmd::Focus(1)));
        assert_eq!(direct(&k(KeyCode::Char('z'), KeyModifiers::ALT)), Some(Cmd::Zoom));
        assert_eq!(direct(&k(KeyCode::Down, KeyModifiers::ALT)), Some(Cmd::Move(Dir::Down)));
        assert_eq!(direct(&k(KeyCode::Char('z'), NONE)), None);
        assert_eq!(direct(&k(KeyCode::Char('z'), KeyModifiers::ALT | KeyModifiers::CONTROL)), None);
        assert_eq!(direct(&k(KeyCode::Enter, KeyModifiers::ALT)), None, "Alt+Enter goes to the pane");
    }

    #[test]
    fn wheel_reports_are_one_based() {
        assert_eq!(wheel_report(true, 0, 0), b"\x1b[<64;1;1M");
        assert_eq!(wheel_report(false, 4, 9), b"\x1b[<65;5;10M");
    }
}
