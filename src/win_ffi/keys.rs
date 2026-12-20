//! Hotkeys as text ("Ctrl+F8"): reading, showing and catching them.

use super::*;

/// A hotkey as Windows wants it: what is held, and the key.
pub fn parse_hotkey_combo(combo: &str) -> Option<(u32, u32)> {
    let mut mods = MOD_NOREPEAT.0;
    let mut main_vk: Option<u16> = None;

    for part in combo.split('+').map(str::trim).filter(|s| !s.is_empty()) {
        match part.to_ascii_uppercase().as_str() {
            "CTRL" | "CONTROL" => mods |= MOD_CONTROL.0,
            "ALT" => mods |= MOD_ALT.0,
            "SHIFT" => mods |= MOD_SHIFT.0,
            other => main_vk = Some(parse_vk(other)?),
        }
    }

    main_vk.map(|vk| (mods, vk as u32))
}

fn vk_from_layout_char(ch: char, fallback: u16) -> u16 {
    let res = unsafe { VkKeyScanW(ch as u16) };
    if res != -1 && ((res >> 8) & 0xFF) == 0 {
        (res as u16) & 0xFF
    } else {
        fallback
    }
}

/// Keys with a name, as they are written in a hotkey.
const NAMED: [(&str, VIRTUAL_KEY); 71] = [
    ("F1", VK_F1),
    ("F2", VK_F2),
    ("F3", VK_F3),
    ("F4", VK_F4),
    ("F5", VK_F5),
    ("F6", VK_F6),
    ("F7", VK_F7),
    ("F8", VK_F8),
    ("F9", VK_F9),
    ("F10", VK_F10),
    ("F11", VK_F11),
    ("F12", VK_F12),
    ("F13", VK_F13),
    ("F14", VK_F14),
    ("F15", VK_F15),
    ("F16", VK_F16),
    ("F17", VK_F17),
    ("F18", VK_F18),
    ("F19", VK_F19),
    ("F20", VK_F20),
    ("F21", VK_F21),
    ("F22", VK_F22),
    ("F23", VK_F23),
    ("F24", VK_F24),
    ("Space", VK_SPACE),
    ("Tab", VK_TAB),
    ("Enter", VK_RETURN),
    ("Backspace", VK_BACK),
    ("Insert", VK_INSERT),
    ("Delete", VK_DELETE),
    ("Home", VK_HOME),
    ("End", VK_END),
    ("PageUp", VK_PRIOR),
    ("PageDown", VK_NEXT),
    ("Up", VK_UP),
    ("Down", VK_DOWN),
    ("Left", VK_LEFT),
    ("Right", VK_RIGHT),
    ("Numpad0", VK_NUMPAD0),
    ("Numpad1", VK_NUMPAD1),
    ("Numpad2", VK_NUMPAD2),
    ("Numpad3", VK_NUMPAD3),
    ("Numpad4", VK_NUMPAD4),
    ("Numpad5", VK_NUMPAD5),
    ("Numpad6", VK_NUMPAD6),
    ("Numpad7", VK_NUMPAD7),
    ("Numpad8", VK_NUMPAD8),
    ("Numpad9", VK_NUMPAD9),
    ("Numpad*", VK_MULTIPLY),
    ("NumpadAdd", VK_ADD),
    ("Numpad-", VK_SUBTRACT),
    ("Numpad.", VK_DECIMAL),
    ("Numpad/", VK_DIVIDE),
    ("PrintScreen", VK_SNAPSHOT),
    ("Pause", VK_PAUSE),
    ("ScrollLock", VK_SCROLL),
    ("CapsLock", VK_CAPITAL),
    ("NumLock", VK_NUMLOCK),
    ("OEM_1", VK_OEM_1),
    ("OEM_PLUS", VK_OEM_PLUS),
    ("OEM_COMMA", VK_OEM_COMMA),
    ("OEM_MINUS", VK_OEM_MINUS),
    ("OEM_PERIOD", VK_OEM_PERIOD),
    ("OEM_2", VK_OEM_2),
    ("OEM_3", VK_OEM_3),
    ("OEM_4", VK_OEM_4),
    ("OEM_5", VK_OEM_5),
    ("OEM_6", VK_OEM_6),
    ("OEM_7", VK_OEM_7),
    ("OEM_8", VK_OEM_8),
    ("OEM_102", VK_OEM_102),
];

/// Other ways to write some of them.
const ALSO: [(&str, VIRTUAL_KEY); 5] =
    [("RETURN", VK_RETURN), ("DEL", VK_DELETE), ("PGUP", VK_PRIOR), ("PGDN", VK_NEXT), ("NUMPAD+", VK_ADD)];

/// Keys written as their character. Where that is depends on the keyboard; the
/// key of a US one otherwise.
const CHARACTERS: [(&str, char, VIRTUAL_KEY); 12] = [
    ("-", '-', VK_OEM_MINUS),
    ("=", '=', VK_OEM_PLUS),
    ("PLUS", '+', VK_OEM_PLUS),
    ("[", '[', VK_OEM_4),
    ("]", ']', VK_OEM_6),
    ("\\", '\\', VK_OEM_5),
    (";", ';', VK_OEM_1),
    ("'", '\'', VK_OEM_7),
    (",", ',', VK_OEM_COMMA),
    (".", '.', VK_OEM_PERIOD),
    ("/", '/', VK_OEM_2),
    ("`", '`', VK_OEM_3),
];

/// Keys that can't be a hotkey: Shift, Ctrl, Alt, the Windows keys, and
/// numbers no real key has.
fn is_usable(vk: u16) -> bool {
    !matches!(
        vk,
        0..=0x07 | 0x0A..=0x0B | 0x0E..=0x12 | 0x15..=0x1A | 0x1B..=0x1F | 0x3A..=0x40 | 0x5B..=0x5F
            | 0x88..=0x8F | 0x92..=0x9F | 0xA0..=0xA5 | 0xB8..=0xB9 | 0xC1..=0xDA | 0xE0..=0xE1 | 0xE3..=0xE4 | 0xE6..=u16::MAX
    )
}

fn vk_to_token(vk: u16) -> String {
    if let Some((name, _)) = NAMED.iter().find(|(_, key)| key.0 == vk) {
        return (*name).to_owned();
    }
    match vk {
        0x30..=0x39 | 0x41..=0x5A => char::from(vk as u8).to_string(),
        _ => format!("VK_0x{vk:02X}"),
    }
}

/// The keys held down right now as a hotkey; "None" for Esc. Nothing while
/// another program is in front.
pub fn poll_pressed_hotkey_combo() -> Option<String> {
    let front = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
    if find_own_main_hwnd() != Some(front) {
        return None;
    }
    let down = |vk: u16| unsafe { GetAsyncKeyState(i32::from(vk)) < 0 };
    let held: Vec<&str> = [("Ctrl", VK_CONTROL), ("Alt", VK_MENU), ("Shift", VK_SHIFT)]
        .iter()
        .filter(|(_, key)| down(key.0))
        .map(|(name, _)| *name)
        .collect();
    if held.is_empty() && down(VK_ESCAPE.0) {
        return Some("None".to_owned());
    }
    let key = (0x08..=0xFE).filter(|vk| is_usable(*vk)).find(|vk| down(*vk)).map(vk_to_token)?;
    Some([held, vec![&key]].concat().join("+"))
}

/// A hotkey as it is shown: keys whose place depends on the keyboard get the
/// name that is printed on them.
pub fn hotkey_display_label(combo: &str) -> String {
    let parts: Vec<String> = combo.split('+').map(str::trim).filter(|s| !s.is_empty()).map(shown_key).collect();
    if parts.is_empty() { "None".to_owned() } else { parts.join("+") }
}

fn shown_key(part: &str) -> String {
    let upper = part.to_ascii_uppercase();
    if upper == "NUMPADADD" {
        return "Numpad+".to_owned();
    }
    let by_number = upper.starts_with("OEM_") || upper.starts_with("VK_0X");
    let Some(vk) = parse_vk(&upper).filter(|_| by_number) else { return part.to_owned() };
    let media = ["Mute", "Vol-", "Vol+", "Next", "Prev", "Stop", "Play/Pause"];
    match usize::from(vk).checked_sub(0xAD).and_then(|i| media.get(i)) {
        Some(name) => (*name).to_owned(),
        None => printed_name(vk).unwrap_or_else(|| part.to_owned()),
    }
}

/// What is printed on a key of the keyboard in use.
fn printed_name(vk: u16) -> Option<String> {
    let place = unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC) } as i32;
    let extended = i32::from(matches!(vk, 0x21..=0x28 | 0x2D..=0x2E | 0x6F | 0x90 | 0xE2));
    let mut buf = [0_u16; 32];
    let len = unsafe { GetKeyNameTextW((place << 16) | (extended << 24), &mut buf) }.max(0) as usize;
    let name = String::from_utf16_lossy(&buf[..len]);
    (place != 0 && !name.trim().is_empty()).then_some(name)
}

/// The key with this name, in capitals.
fn parse_vk(name: &str) -> Option<u16> {
    if let Some((_, key)) = NAMED.iter().chain(&ALSO).find(|(n, _)| n.eq_ignore_ascii_case(name)) {
        return Some(key.0);
    }
    if let Some((_, ch, us)) = CHARACTERS.iter().find(|(n, ..)| *n == name) {
        return Some(vk_from_layout_char(*ch, us.0));
    }
    if let Some(number) = name.strip_prefix("VK_0X") {
        return u16::from_str_radix(number, 16).ok().filter(|vk| !matches!(vk, 0..=0x07 | 0xFF..=u16::MAX | 0x10..=0x12 | 0xA0..=0xA5));
    }
    match name.as_bytes() {
        [c] if c.is_ascii_alphanumeric() => Some(u16::from(*c)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_is_read_back_as_itself() {
        for vk in (0x08..=0xFE).filter(|vk| is_usable(*vk)) {
            let name = vk_to_token(vk);
            assert_eq!(parse_hotkey_combo(&format!("Ctrl+{name}")).map(|c| c.1), Some(u32::from(vk)), "{name}");
        }
    }

    #[test]
    fn hotkeys_are_read_and_shown() {
        let (mods, key) = parse_hotkey_combo(" ctrl + Shift+c").unwrap();
        assert_eq!((mods & !MOD_NOREPEAT.0, key), (MOD_CONTROL.0 | MOD_SHIFT.0, u32::from(b'C')));
        assert_eq!(parse_hotkey_combo("Ctrl+Shift"), None, "no key");
        assert_eq!(parse_hotkey_combo("None"), None);
        assert_eq!(hotkey_display_label("Ctrl+NumpadAdd"), "Ctrl+Numpad+");
        assert_eq!(hotkey_display_label("VK_0xB3"), "Play/Pause");
        assert_eq!(hotkey_display_label("Alt+F10"), "Alt+F10");
        assert_eq!(hotkey_display_label(""), "None");
    }
}
