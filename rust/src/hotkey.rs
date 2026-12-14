use std::{cell::Cell, fmt};
use windows::Win32::{Foundation::HWND, UI::Input::KeyboardAndMouse::*};

pub const COUNT: usize = 5;
pub type Bindings = [Option<Shortcut>; COUNT];

const NAMED: &[(VIRTUAL_KEY, &str)] = &[
    (VK_BACK, "Backspace"), (VK_DELETE, "Delete"), (VK_DOWN, "Down"),
    (VK_END, "End"), (VK_RETURN, "Enter"), (VK_ESCAPE, "Escape"),
    (VK_HOME, "Home"), (VK_INSERT, "Insert"), (VK_LEFT, "Left"),
    (VK_NEXT, "PageDown"), (VK_PRIOR, "PageUp"), (VK_RIGHT, "Right"),
    (VK_SPACE, "Space"), (VK_TAB, "Tab"), (VK_UP, "Up"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shortcut {
    modifiers: HOT_KEY_MODIFIERS,
    key: u16,
}

pub fn defaults() -> Bindings {
    (*b"DBMFS").map(|key| Some(Shortcut {
        modifiers: MOD_CONTROL | MOD_ALT,
        key: key.into(),
    }))
}

fn key_name(key: u16) -> Option<String> {
    match key {
        0x30..=0x39 | 0x41..=0x5a => Some((key as u8 as char).to_string()),
        0x70..=0x87 => Some(format!("F{}", key - VK_F1.0 + 1)),
        _ => NAMED.iter().find(|(vk, _)| vk.0 == key).map(|(_, name)| name.to_string()),
    }
}

impl fmt::Display for Shortcut {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (bit, name) in [(MOD_CONTROL, "Ctrl"), (MOD_ALT, "Alt"), (MOD_SHIFT, "Shift"), (MOD_WIN, "Win")] {
            if self.modifiers.contains(bit) {
                write!(out, "{name}+")?;
            }
        }
        out.write_str(&key_name(self.key).ok_or(fmt::Error)?)
    }
}

impl Shortcut {
    fn new(modifiers: HOT_KEY_MODIFIERS, key: u16) -> Result<Self, &'static str> {
        if modifiers.0 == 0 || key_name(key).is_none() {
            return Err("请同时按下修饰键和字母、数字、方向键或功能键");
        }
        let reserved = key == VK_F12.0
            || (modifiers == MOD_ALT && [VK_F4, VK_TAB, VK_ESCAPE, VK_SPACE].contains(&VIRTUAL_KEY(key)))
            || (modifiers == (MOD_CONTROL | MOD_ALT) && key == VK_DELETE.0)
            || ((modifiers == MOD_CONTROL || modifiers == (MOD_CONTROL | MOD_SHIFT)) && key == VK_ESCAPE.0)
            || (modifiers == MOD_WIN && key == VK_L.0);
        if reserved {
            return Err("这是系统保留键，请换一个组合");
        }
        Ok(Self { modifiers, key })
    }

    pub fn parse(text: &str) -> Option<Self> {
        let mut modifiers = HOT_KEY_MODIFIERS(0);
        let mut key = None;
        for part in text.split('+').map(|s| s.trim().to_ascii_uppercase()) {
            match part.as_str() {
                "CTRL" | "CONTROL" | "COMMANDORCONTROL" => modifiers |= MOD_CONTROL,
                "ALT" => modifiers |= MOD_ALT,
                "WIN" | "SUPER" => modifiers |= MOD_WIN,
                "SHIFT" => modifiers |= MOD_SHIFT,
                _ if key.is_some() => return None,
                name => {
                    let vk = if name.len() == 1 && name.as_bytes()[0].is_ascii_alphanumeric() {
                        u16::from(name.as_bytes()[0])
                    } else if let Some(number) = name.strip_prefix('F') {
                        let n = number.parse::<u16>().ok().filter(|n| (1..=24).contains(n))?;
                        VK_F1.0 + n - 1
                    } else {
                        let name = match name {
                            "BACK" => "Backspace", "NEXT" => "PageDown", "PRIOR" => "PageUp",
                            "RETURN" => "Enter", _ => name,
                        };
                        NAMED.iter().find(|(_, label)| label.eq_ignore_ascii_case(name))?.0.0
                    };
                    key = Some(vk);
                }
            }
        }
        Self::new(modifiers, key?).ok()
    }

    pub fn capture(key: u16) -> Option<Result<Option<Self>, &'static str>> {
        if matches!(VIRTUAL_KEY(key), VK_CONTROL | VK_MENU | VK_SHIFT | VK_LWIN | VK_RWIN) {
            return None;
        }
        let mut modifiers = HOT_KEY_MODIFIERS(0);
        for (vk, flag) in [(VK_CONTROL, MOD_CONTROL), (VK_MENU, MOD_ALT), (VK_SHIFT, MOD_SHIFT),
            (VK_LWIN, MOD_WIN), (VK_RWIN, MOD_WIN)] {
            if unsafe { GetKeyState(vk.0 as i32) } < 0 {
                modifiers |= flag;
            }
        }
        if modifiers.0 == 0 && matches!(VIRTUAL_KEY(key), VK_DELETE | VK_BACK) {
            return Some(Ok(None));
        }
        Some(Self::new(modifiers, key).map(Some))
    }
}

pub struct Hotkeys {
    hwnd: HWND,
    simulate: bool,
    ids: [Cell<i32>; COUNT],
}

impl Hotkeys {
    pub fn new(hwnd: HWND, simulate: bool, keys: &Bindings) -> Self {
        let result = Self { hwnd, simulate, ids: Default::default() };
        result.reset(keys);
        result
    }

    pub fn reset(&self, keys: &Bindings) {
        self.unregister_all();
        for (index, &key) in keys.iter().enumerate() {
            if keys[..index].contains(&key) { continue; }
            let _ = self.replace(index, key, &[None; COUNT]);
        }
    }

    pub fn available(&self, index: usize) -> bool {
        self.ids[index].get() != 0
    }

    pub fn index(&self, id: usize) -> Option<usize> {
        if id == 0 { return None; }
        self.ids.iter().position(|slot| slot.get() as usize == id)
    }

    pub fn replace(&self, index: usize, key: Option<Shortcut>, keys: &Bindings) -> Result<(), &'static str> {
        let old = self.ids[index].get();
        if key == keys[index] && old != 0 { return Ok(()); }
        let mut next = 0;
        if let Some(shortcut) = key {
            if keys.iter().enumerate().any(|(other, value)| other != index && *value == key) {
                return Err("与其他快捷键重复，请换一个组合");
            }
            // Reserve a different ID before releasing the old binding so a conflict
            // can never leave the window without its previous restore shortcut.
            next = index as i32 + 1;
            if old == next { next += COUNT as i32; }
            if !self.simulate {
                unsafe { RegisterHotKey(Some(self.hwnd), next, shortcut.modifiers | MOD_NOREPEAT, shortcut.key.into()) }
                    .map_err(|_| "该快捷键已被占用，请换一个组合")?;
            }
        }
        self.unregister(index);
        self.ids[index].set(next);
        Ok(())
    }

    fn unregister(&self, index: usize) {
        let id = self.ids[index].take();
        if !self.simulate && id != 0 {
            unsafe { let _ = UnregisterHotKey(Some(self.hwnd), id); }
        }
    }

    pub fn unregister_all(&self) {
        for index in 0..COUNT { self.unregister(index); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_shortcut_and_reject_reserved_keys() {
        for text in ["Control+Alt+D", "Ctrl+PageDown", "Super+Shift+4", "Alt+Backspace", "Shift+F24"] {
            let key = Shortcut::parse(text).unwrap();
            assert_eq!(Shortcut::parse(&key.to_string()), Some(key));
        }
        for text in ["Ctrl+Alt+Delete", "Win+L", "Alt+F4", "Ctrl+Shift+Escape", "D", "Ctrl+", "Ctrl+A+B", "Alt+F12", "Ctrl+F25"] {
            assert!(Shortcut::parse(text).is_none(), "{text}");
        }
    }

    #[test]
    fn conflict_retains_previous_id_and_disable_only_changes_target() {
        let keys = defaults();
        let manager = Hotkeys::new(HWND::default(), true, &keys);
        assert!(manager.replace(4, keys[0], &keys).is_err());
        assert_eq!(manager.index(5), Some(4));
        manager.replace(4, None, &keys).unwrap();
        assert!(!manager.available(4));
        assert_eq!(manager.index(4), Some(3));
    }
}
