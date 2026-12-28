// SPDX-License-Identifier: GPL-3.0-only

//! The window's shortcuts: the libcosmic app's defaults, and the user's changes
//! to them from the settings, matched against GPUI's names for keys.

use std::collections::BTreeMap;

use gpui::Keystroke;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum ModifierName {
    Ctrl,
    Shift,
    Alt,
    Super,
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Binding {
    pub modifiers: Vec<ModifierName>,
    pub key: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum KeyBindAction {
    Disable,
    ClearScrollback,
    Copy,
    CopyOrSigint,
    Find,
    PaneFocusDown,
    PaneFocusLeft,
    PaneFocusRight,
    PaneFocusUp,
    PaneSplitHorizontal,
    PaneSplitVertical,
    PaneToggleMaximized,
    Paste,
    PastePrimary,
    PasswordManager,
    SelectAll,
    Settings,
    TabActivate0,
    TabActivate1,
    TabActivate2,
    TabActivate3,
    TabActivate4,
    TabActivate5,
    TabActivate6,
    TabActivate7,
    TabActivate8,
    TabClose,
    TabNew,
    TabNext,
    TabPrev,
    TabMoveLeft,
    TabMoveRight,
    ToggleFullscreen,
    WindowClose,
    WindowNew,
    ZoomIn,
    ZoomOut,
    ZoomReset,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(transparent)]
pub struct Shortcuts(pub BTreeMap<Binding, KeyBindAction>);

/// GPUI's name for a key the settings call `key`.
fn gpui_name(key: &str) -> String {
    match key {
        "ArrowLeft" => "left".into(),
        "ArrowRight" => "right".into(),
        "ArrowUp" => "up".into(),
        "ArrowDown" => "down".into(),
        _ => key.to_lowercase(),
    }
}

/// What Shift makes of a digit on a US keyboard, which is how GPUI names it.
fn shifted(key: &str) -> Option<&'static str> {
    let at = "1234567890"
        .chars()
        .position(|digit| key.chars().eq([digit]))?;
    ["!", "@", "#", "$", "%", "^", "&", "*", "(", ")"]
        .get(at)
        .copied()
}

impl Binding {
    fn matches(&self, keystroke: &Keystroke) -> bool {
        let held = keystroke.modifiers;
        let wants = |name| self.modifiers.contains(&name);
        if held.control != wants(ModifierName::Ctrl)
            || held.alt != wants(ModifierName::Alt)
            || held.platform != wants(ModifierName::Super)
        {
            return false;
        }
        let key = gpui_name(&self.key);
        let shift = wants(ModifierName::Shift);
        // GPUI drops Shift from keys that have no upper case, and reports the
        // symbol it makes of them instead.
        if shift && !held.shift && shifted(&key) == Some(keystroke.key.as_str()) {
            return true;
        }
        let symbol = key.chars().count() == 1 && key.to_uppercase() == key;
        keystroke.key == key && (held.shift == shift || (symbol && !shift))
    }
}

/// The user's bindings, then the built-in ones they left alone.
pub struct KeyMap(Vec<(Binding, KeyBindAction)>);

impl KeyMap {
    pub fn new(custom: &Shortcuts) -> Self {
        let mut bindings = defaults();
        // A custom entry replaces the default on the same keys, or turns it off.
        bindings.extend(custom.0.clone());
        Self(
            bindings
                .into_iter()
                .filter(|(_, action)| *action != KeyBindAction::Disable)
                .collect(),
        )
    }

    pub fn action(&self, keystroke: &Keystroke) -> Option<KeyBindAction> {
        self.0
            .iter()
            .find(|(binding, _)| binding.matches(keystroke))
            .map(|(_, action)| *action)
    }
}

fn defaults() -> BTreeMap<Binding, KeyBindAction> {
    use KeyBindAction as A;
    use ModifierName::{Alt, Ctrl, Shift};

    const CTRL: &[ModifierName] = &[Ctrl];
    const CTRL_SHIFT: &[ModifierName] = &[Ctrl, Shift];
    const CTRL_ALT: &[ModifierName] = &[Ctrl, Alt];

    [
        (CTRL_SHIFT, "A", A::SelectAll),
        (CTRL_SHIFT, "C", A::Copy),
        (CTRL, "C", A::CopyOrSigint),
        (CTRL_SHIFT, "F", A::Find),
        (CTRL_SHIFT, "N", A::WindowNew),
        (CTRL_SHIFT, "Q", A::WindowClose),
        (CTRL_SHIFT, "T", A::TabNew),
        (CTRL_SHIFT, "V", A::Paste),
        (&[Shift], "Insert", A::PastePrimary),
        (CTRL_SHIFT, "W", A::TabClose),
        (CTRL, ",", A::Settings),
        (&[], "F11", A::ToggleFullscreen),
        (CTRL_ALT, "D", A::PaneSplitHorizontal),
        (CTRL_ALT, "R", A::PaneSplitVertical),
        (CTRL_SHIFT, "X", A::PaneToggleMaximized),
        (CTRL, "Tab", A::TabNext),
        (CTRL_SHIFT, "Tab", A::TabPrev),
        (CTRL_SHIFT, "PageUp", A::TabMoveLeft),
        (CTRL_SHIFT, "PageDown", A::TabMoveRight),
        (CTRL_SHIFT, "1", A::TabActivate0),
        (CTRL_SHIFT, "2", A::TabActivate1),
        (CTRL_SHIFT, "3", A::TabActivate2),
        (CTRL_SHIFT, "4", A::TabActivate3),
        (CTRL_SHIFT, "5", A::TabActivate4),
        (CTRL_SHIFT, "6", A::TabActivate5),
        (CTRL_SHIFT, "7", A::TabActivate6),
        (CTRL_SHIFT, "8", A::TabActivate7),
        (CTRL_SHIFT, "9", A::TabActivate8),
        (CTRL, "0", A::ZoomReset),
        (CTRL, "-", A::ZoomOut),
        (CTRL, "=", A::ZoomIn),
        (CTRL, "+", A::ZoomIn),
        (CTRL_SHIFT, "ArrowLeft", A::PaneFocusLeft),
        (CTRL_SHIFT, "H", A::PaneFocusLeft),
        (CTRL_SHIFT, "ArrowDown", A::PaneFocusDown),
        (CTRL_SHIFT, "J", A::PaneFocusDown),
        (CTRL_SHIFT, "ArrowUp", A::PaneFocusUp),
        (CTRL_SHIFT, "K", A::PaneFocusUp),
        (CTRL_SHIFT, "ArrowRight", A::PaneFocusRight),
        (CTRL_SHIFT, "L", A::PaneFocusRight),
        (CTRL_ALT, "L", A::ClearScrollback),
    ]
    .into_iter()
    .map(|(modifiers, key, action)| {
        let binding = Binding {
            modifiers: modifiers.to_vec(),
            key: key.to_owned(),
        };
        (binding, action)
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(keys: &'static str) -> Keystroke {
        Keystroke::parse(keys).expect("a keystroke")
    }

    #[test]
    fn defaults_match_the_names_gpui_reports() {
        let map = KeyMap::new(&Shortcuts::default());
        use KeyBindAction as A;
        assert_eq!(map.action(&press("ctrl-shift-t")), Some(A::TabNew));
        assert_eq!(map.action(&press("ctrl-c")), Some(A::CopyOrSigint));
        assert_eq!(map.action(&press("ctrl-shift-c")), Some(A::Copy));
        // Shift turns 1 into ! and is then not reported.
        assert_eq!(map.action(&press("ctrl-!")), Some(A::TabActivate0));
        assert_eq!(map.action(&press("ctrl-+")), Some(A::ZoomIn));
        assert_eq!(
            map.action(&press("ctrl-shift-left")),
            Some(A::PaneFocusLeft)
        );
        assert_eq!(map.action(&press("f11")), Some(A::ToggleFullscreen));
        assert_eq!(map.action(&press("c")), None);
        assert_eq!(map.action(&press("ctrl-d")), None);
    }

    #[test]
    fn the_users_settings_replace_and_disable_defaults() {
        let binding = |key: &str| Binding {
            modifiers: vec![ModifierName::Ctrl],
            key: key.into(),
        };
        let custom = Shortcuts(BTreeMap::from([
            (binding("C"), KeyBindAction::Disable),
            (binding("-"), KeyBindAction::TabNew),
        ]));
        let map = KeyMap::new(&custom);
        assert_eq!(map.action(&press("ctrl-c")), None);
        assert_eq!(map.action(&press("ctrl--")), Some(KeyBindAction::TabNew));
    }
}
