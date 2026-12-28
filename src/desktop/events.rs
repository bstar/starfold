use super::*;
pub(super) fn modifier_bits(modifiers: Modifiers) -> u8 {
    let mut keys = KeyModifiers::NONE;
    keys.set(KeyModifiers::SHIFT, modifiers.shift);
    keys.set(KeyModifiers::CONTROL, modifiers.ctrl);
    keys.set(KeyModifiers::ALT, modifiers.alt);
    keys.set(KeyModifiers::SUPER, modifiers.mac_cmd);
    keys.bits()
}

pub(super) fn key_code(key: Key, modifiers: Modifiers, has_text: bool) -> Option<String> {
    let name = key.name();
    let code = match key {
        Key::Tab if modifiers.shift => "backtab",
        Key::ArrowDown
        | Key::ArrowLeft
        | Key::ArrowRight
        | Key::ArrowUp
        | Key::Escape
        | Key::Tab
        | Key::Backspace
        | Key::Enter
        | Key::Insert
        | Key::Delete
        | Key::Home
        | Key::End
        | Key::PageUp
        | Key::PageDown => {
            return Some(name.to_ascii_lowercase());
        }
        _ if let Some(number) = name.strip_prefix('F')
            && !number.is_empty()
            && number.bytes().all(|byte| byte.is_ascii_digit()) =>
        {
            return Some(format!("f:{number}"));
        }
        _ if has_text || !(modifiers.ctrl || modifiers.alt || modifiers.mac_cmd) => return None,
        Key::Space => " ",
        Key::Quote => "'",
        Key::Minus => "-",
        _ => key.symbol_or_name(),
    };
    (code.len() == 1).then(|| {
        let code = if modifiers.shift {
            code.to_ascii_uppercase()
        } else {
            code.to_ascii_lowercase()
        };
        format!("char:{code}")
    })
}

pub(super) fn button_index(button: PointerButton) -> Option<u8> {
    match button {
        PointerButton::Primary => Some(0),
        PointerButton::Secondary => Some(1),
        PointerButton::Middle => Some(2),
        PointerButton::Extra1 | PointerButton::Extra2 => None,
    }
}

pub(super) fn pixel(position: Pos2, rect: Rect, viewport: Viewport) -> [u32; 2] {
    let relative = (position - rect.min) / rect.size();
    let axis = |relative: f32, pixels: u32| ((relative * pixels as f32) as u32).min(pixels - 1);
    let x = axis(relative.x, viewport.width);
    let y = axis(relative.y, viewport.height);
    [x, y]
}

pub(super) fn pointer(
    action: &str,
    button: u8,
    position: Pos2,
    rect: Rect,
    viewport: Viewport,
    modifiers: Modifiers,
) -> Input {
    let [x, y] = pixel(position, rect, viewport);
    Input::Pointer {
        action: action.into(),
        button,
        x: (x * u32::from(viewport.columns) / viewport.width) as u16,
        y: (y * u32::from(viewport.rows) / viewport.height) as u16,
        pixel: Some([x, y]),
        modifiers: modifier_bits(modifiers),
    }
}
