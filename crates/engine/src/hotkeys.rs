pub const CTRL: u32 = 1;
pub const SHIFT: u32 = 2;
pub const ALT: u32 = 4;
pub const WIN: u32 = 8;

pub fn parse(text: &str) -> Option<(u32, u32)> {
    let mut mods = 0;
    let mut key = None;
    for token in text.split('+').map(str::trim) {
        match token.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => mods |= CTRL,
            "shift" => mods |= SHIFT,
            "alt" | "menu" => mods |= ALT,
            "win" | "windows" => mods |= WIN,
            "" => return None,
            _ => {
                if key.is_some() {
                    return None;
                }
                key = Some(key_code(token)?);
            }
        }
    }
    if mods == 0 {
        None
    } else {
        key.map(|k| (mods, k))
    }
}

fn key_code(text: &str) -> Option<u32> {
    let t = text.to_ascii_uppercase();
    if t.len() == 1 {
        let c = t.as_bytes()[0];
        if c.is_ascii_alphanumeric() {
            return Some(c as u32);
        }
    }
    if let Some(n) = t.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()) {
        if (1..=24).contains(&n) {
            return Some(0x6F + n);
        }
    }
    if let Some(n) = t.strip_prefix("NUMPAD").and_then(|n| n.parse::<u32>().ok()) {
        if n <= 9 {
            return Some(0x60 + n);
        }
    }
    if t.starts_with('D') && t.len() == 2 && t.as_bytes()[1].is_ascii_digit() {
        return Some(t.as_bytes()[1] as u32);
    }
    if let Some(n) = t.strip_prefix("NUMBER").and_then(|n| n.parse::<u32>().ok()) {
        if n <= 9 {
            return Some(0x30 + n);
        }
    }
    Some(match t.as_str() {
        "SPACE" => 0x20,
        "UP" => 0x26,
        "DOWN" => 0x28,
        "LEFT" => 0x25,
        "RIGHT" => 0x27,
        "RETURN" | "ENTER" => 0x0D,
        "ESCAPE" => 0x1B,
        "TAB" => 9,
        "BACK" | "BACKSPACE" => 8,
        "DELETE" => 0x2E,
        "INSERT" => 0x2D,
        "HOME" => 0x24,
        "END" => 0x23,
        "PRIOR" | "PAGEUP" => 0x21,
        "NEXT" | "PAGEDOWN" => 0x22,
        "CAPITAL" | "CAPSLOCK" => 0x14,
        "SNAPSHOT" | "PRINTSCREEN" => 0x2C,
        "SCROLL" => 0x91,
        "PAUSE" => 0x13,
        "NUMLOCK" | "NUMBERKEYLOCK" => 0x90,
        "OEM1" | "OEMSEMICOLON" => 0xBA,
        "OEMPLUS" => 0xBB,
        "OEMCOMMA" => 0xBC,
        "OEMMINUS" => 0xBD,
        "OEMPERIOD" => 0xBE,
        "OEM2" | "OEMQUESTION" => 0xBF,
        "OEM3" | "OEMTILDE" => 0xC0,
        "OEM4" | "OEMOPENBRACKETS" => 0xDB,
        "OEM5" | "OEMPIPE" => 0xDC,
        "OEM6" | "OEMCLOSEBRACKETS" => 0xDD,
        "OEM7" | "OEMQUOTES" => 0xDE,
        "OEM102" | "OEMBACKSLASH" => 0xE2,
        "MULTIPLY" => 0x6A,
        "ADD" => 0x6B,
        "SEPARATOR" => 0x6C,
        "SUBTRACT" => 0x6D,
        "DECIMAL" => 0x6E,
        "DIVIDE" => 0x6F,
        _ => return None,
    })
}

pub fn key_name(vk: u32) -> String {
    match vk {
        0x41..=0x5A | 0x30..=0x39 => char::from_u32(vk).unwrap().to_string(),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        0x60..=0x69 => format!("NumPad{}", vk - 0x60),
        0x20 => "Space".into(),
        0x0D => "Enter".into(),
        0x1B => "Escape".into(),
        9 => "Tab".into(),
        8 => "Backspace".into(),
        0x25 => "Left".into(),
        0x26 => "Up".into(),
        0x27 => "Right".into(),
        0x28 => "Down".into(),
        0x2E => "Delete".into(),
        0x2D => "Insert".into(),
        0x24 => "Home".into(),
        0x23 => "End".into(),
        0x21 => "PageUp".into(),
        0x22 => "PageDown".into(),
        _ => format!("Key {vk:X}"),
    }
}

pub fn format(mods: u32, vk: u32) -> String {
    let mut parts = Vec::new();
    for (flag, name) in [(CTRL, "Ctrl"), (SHIFT, "Shift"), (ALT, "Alt"), (WIN, "Win")] {
        if mods & flag != 0 {
            parts.push(name.to_owned());
        }
    }
    parts.push(key_name(vk));
    parts.join("+")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_both_winui_and_wpf_key_names() {
        assert_eq!(parse("Ctrl+Space"), Some((CTRL, 0x20)));
        assert_eq!(parse("Alt+Number1"), parse("Alt+D1"));
        assert_eq!(parse("Win+Enter"), parse("Win+Return"));
        assert_eq!(parse("Ctrl+Shift+F24"), Some((CTRL | SHIFT, 0x87)));
        assert_eq!(parse("Ctrl+A+B"), None);
        assert_eq!(parse("Ctrl+Unknown+A"), None);
        assert_eq!(parse("A"), None);
    }
}
