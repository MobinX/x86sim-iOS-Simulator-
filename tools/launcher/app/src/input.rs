//! Keys and the mouse as a device takes them (core share/server.rs `Input`)
use gpui_kit::Modifiers;
use serde_json::{Value, json};

/// The HID usage (keyboard page, US layout) of a key by GPUI's name
pub fn usage(key: &str) -> Option<u32> {
    let c = key.bytes().next()?;
    if key.len() == 1 {
        const SHIFTED: &[u8] = b"!@#$%^&*()";
        const REST: [(&[u8], u32); 11] = [(b"-_", 0x2d), (b"=+", 0x2e), (b"[{", 0x2f), (b"]}", 0x30), (b"\\|", 0x31), (b";:", 0x33), (b"'\"", 0x34), (b"`~", 0x35), (b",<", 0x36), (b".>", 0x37), (b"/?", 0x38)];
        return match c.to_ascii_lowercase() {
            c @ b'a'..=b'z' => Some(4 + (c - b'a') as u32),
            b'0' => Some(0x27),
            c @ b'1'..=b'9' => Some(0x1e + (c - b'1') as u32),
            b' ' => Some(0x2c),
            c => SHIFTED.iter().position(|s| *s == c).map(|i| 0x1e + i as u32).or_else(|| REST.iter().find(|(k, _)| k.contains(&c)).map(|(_, u)| *u)),
        };
    }
    Some(match key {
        "enter" => 0x28,
        "escape" => 0x29,
        "backspace" => 0x2a,
        "tab" => 0x2b,
        "space" => 0x2c,
        "capslock" => 0x39,
        "insert" => 0x49,
        "home" => 0x4a,
        "pageup" => 0x4b,
        "delete" => 0x4c,
        "end" => 0x4d,
        "pagedown" => 0x4e,
        "right" => 0x4f,
        "left" => 0x50,
        "down" => 0x51,
        "up" => 0x52,
        _ => return key.strip_prefix('f').and_then(|n| n.parse::<u32>().ok()).filter(|n| (5..=12).contains(n)).map(|n| 0x3a + n - 1),
    })
}

/// The hardware button a function key is
pub fn button(key: &str, tv: bool) -> Option<&'static str> {
    Some(match (key, tv) {
        ("f1", false) => "home",
        ("f2", false) => "lock",
        ("f1", true) => "tv",
        ("f2", true) => "playpause",
        ("f3", _) => "volup",
        ("f4", _) => "voldown",
        _ => return None,
    })
}

/// The modifiers' usages: Ctrl and Super are the device's Command key
fn mods(m: &Modifiers) -> [(u32, bool); 3] {
    [(0xe3, m.control || m.platform), (0xe1, m.shift), (0xe2, m.alt)]
}

/// The keys held on the device
#[derive(Default)]
pub struct Keys(Vec<u32>);

impl Keys {
    pub fn set(&mut self, usage: u32, down: bool) -> Option<Value> {
        if self.0.contains(&usage) == down {
            return None;
        }
        if down { self.0.push(usage) } else { self.0.retain(|u| *u != usage) }
        Some(json!({"t": "key", "u": usage, "d": down}))
    }
    /// The modifiers go to the device as they are held here
    pub fn sync(&mut self, m: &Modifiers) -> Vec<Value> {
        mods(m).into_iter().filter_map(|(u, d)| self.set(u, d)).collect()
    }
    pub fn release(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.0).into_iter().map(|u| json!({"t": "key", "u": u, "d": false})).collect()
    }
}

/// What a held mouse button does on a device without a mouse of its own
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Drag {
    /// one finger
    One,
    /// two fingers, mirrored round where it began (Alt, as Apple's Simulator)
    Pinch((f32, f32)),
    /// two fingers side by side (Shift)
    Pan,
    /// a Vision Pro's pointer
    Gaze,
    /// a remote's select button
    Select,
}

impl Drag {
    /// The message of this drag at `p`
    pub fn say(self, phase: &str, (x, y): (f32, f32)) -> Vec<Value> {
        let two = |x1: f32, y1: f32, x2: f32, y2: f32| vec![json!({"t": "touch2", "p": phase, "x1": x1, "y1": y1, "x2": x2, "y2": y2})];
        match self {
            Drag::One => vec![json!({"t": "touch", "p": phase, "x": x, "y": y})],
            Drag::Pinch((ax, ay)) => {
                let (dx, dy) = (x - ax + 0.06, y - ay);
                two(ax + dx, ay + dy, ax - dx, ay - dy)
            }
            Drag::Pan => two(x - 0.05, y, x + 0.05, y),
            Drag::Gaze => {
                let at = json!({"t": "pointer", "a": "at", "x": x, "y": y});
                if phase == "move" { vec![at] } else { vec![at, json!({"t": "pointer", "a": phase})] }
            }
            Drag::Select if phase == "move" => vec![],
            Drag::Select => vec![json!({"t": "key", "u": 0x28, "d": phase == "down"})],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_a_us_keyboards() {
        for (k, u) in [("a", 4), ("z", 0x1d), ("1", 0x1e), ("!", 0x1e), ("0", 0x27), (")", 0x27), ("/", 0x38), ("?", 0x38), ("enter", 0x28), ("up", 0x52), ("f5", 0x3e), ("f12", 0x45)] {
            assert_eq!(usage(k), Some(u), "{k}");
        }
        assert_eq!((usage("f1"), usage("ö"), usage("compose")), (None, None, None));
    }

    #[test]
    fn modifiers_go_once_and_are_let_go() {
        let mut k = Keys::default();
        let held = Modifiers { control: true, shift: true, ..Default::default() };
        assert_eq!(k.sync(&held).len(), 2);
        assert!(k.sync(&held).is_empty());
        assert_eq!(k.release().len(), 2);
    }
}
