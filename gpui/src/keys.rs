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

impl KeyBindAction {
    /// The id of the string that names the action. The tab actions take the
    /// number of the tab as well.
    pub fn label_id(self) -> (&'static str, Option<u8>) {
        use KeyBindAction as A;
        let tab = |number| ("tab-activate", Some(number));
        let id = match self {
            A::Disable => "disable",
            A::ClearScrollback => "clear-scrollback",
            A::Copy => "copy",
            A::CopyOrSigint => "copy-or-sigint",
            A::Find => "find",
            A::PaneFocusDown => "focus-pane-down",
            A::PaneFocusLeft => "focus-pane-left",
            A::PaneFocusRight => "focus-pane-right",
            A::PaneFocusUp => "focus-pane-up",
            A::PaneSplitHorizontal => "split-horizontal",
            A::PaneSplitVertical => "split-vertical",
            A::PaneToggleMaximized => "pane-toggle-maximize",
            A::Paste => "paste",
            A::PastePrimary => "paste-primary",
            A::PasswordManager => "password-manager",
            A::SelectAll => "select-all",
            A::Settings => "settings",
            A::TabActivate0 => return tab(1),
            A::TabActivate1 => return tab(2),
            A::TabActivate2 => return tab(3),
            A::TabActivate3 => return tab(4),
            A::TabActivate4 => return tab(5),
            A::TabActivate5 => return tab(6),
            A::TabActivate6 => return tab(7),
            A::TabActivate7 => return tab(8),
            A::TabActivate8 => return tab(9),
            A::TabClose => "close-tab",
            A::TabNew => "new-tab",
            A::TabNext => "next-tab",
            A::TabPrev => "previous-tab",
            A::TabMoveLeft => "move-tab-left",
            A::TabMoveRight => "move-tab-right",
            A::ToggleFullscreen => "toggle-fullscreen",
            A::WindowClose => "close-window",
            A::WindowNew => "new-window",
            A::ZoomIn => "zoom-in",
            A::ZoomOut => "zoom-out",
            A::ZoomReset => "zoom-reset",
        };
        (id, None)
    }
}

/// The actions as the shortcuts page lists them, under the id of each heading.
pub fn groups() -> [(&'static str, &'static [KeyBindAction]); 6] {
    use KeyBindAction as A;
    [
        (
            "shortcut-group-clipboard",
            &[
                A::SelectAll,
                A::Copy,
                A::CopyOrSigint,
                A::Paste,
                A::PastePrimary,
                A::Find,
            ],
        ),
        (
            "shortcut-group-tabs",
            &[
                A::TabNew,
                A::TabClose,
                A::TabNext,
                A::TabPrev,
                A::TabMoveLeft,
                A::TabMoveRight,
                A::TabActivate0,
                A::TabActivate1,
                A::TabActivate2,
                A::TabActivate3,
                A::TabActivate4,
                A::TabActivate5,
                A::TabActivate6,
                A::TabActivate7,
                A::TabActivate8,
            ],
        ),
        (
            "splits",
            &[
                A::PaneSplitHorizontal,
                A::PaneSplitVertical,
                A::PaneToggleMaximized,
                A::PaneFocusLeft,
                A::PaneFocusRight,
                A::PaneFocusUp,
                A::PaneFocusDown,
            ],
        ),
        (
            "shortcut-group-window",
            &[
                A::WindowNew,
                A::WindowClose,
                A::ToggleFullscreen,
                A::Settings,
            ],
        ),
        (
            "shortcut-group-zoom",
            &[A::ZoomIn, A::ZoomOut, A::ZoomReset],
        ),
        (
            "shortcut-group-other",
            &[A::ClearScrollback, A::PasswordManager],
        ),
    ]
}

/// The keys that do `action`, given the user's changes, and whether those
/// changes touch it.
pub fn bindings_for(custom: &Shortcuts, action: KeyBindAction) -> (Vec<Binding>, bool) {
    let mut bindings = Vec::new();
    let mut changed = false;
    for (binding, default) in defaults() {
        if default != action {
            continue;
        }
        match custom.0.get(&binding) {
            None => bindings.push(binding),
            // Turned off, or listed below with the user's own.
            Some(KeyBindAction::Disable) => changed = true,
            Some(_) => {}
        }
    }
    for (binding, custom) in &custom.0 {
        if *custom == action {
            bindings.push(binding.clone());
            changed = true;
        }
    }
    (bindings, changed)
}

/// What `binding` does at the moment.
pub fn action_for(custom: &Shortcuts, binding: &Binding) -> Option<KeyBindAction> {
    custom
        .0
        .get(binding)
        .copied()
        .or_else(|| defaults().get(binding).copied())
        .filter(|action| *action != KeyBindAction::Disable)
}

pub fn assign(custom: &mut Shortcuts, binding: Binding, action: KeyBindAction) {
    // What is built in needs no entry of its own.
    if defaults().get(&binding) == Some(&action) {
        custom.0.remove(&binding);
    } else {
        custom.0.insert(binding, action);
    }
}

pub fn remove(custom: &mut Shortcuts, binding: &Binding) {
    // A built-in binding has to be turned off; one the user added just goes.
    if defaults().contains_key(binding) {
        custom.0.insert(binding.clone(), KeyBindAction::Disable);
    } else {
        custom.0.remove(binding);
    }
}

/// Puts `action` back on its built-in keys and no others.
pub fn reset(custom: &mut Shortcuts, action: KeyBindAction) {
    let defaults = defaults();
    custom
        .0
        .retain(|binding, assigned| *assigned != action && defaults.get(binding) != Some(&action));
}

/// The settings' name for a key that GPUI calls `key`.
fn settings_name(key: &str) -> String {
    match key {
        "left" => "ArrowLeft".into(),
        "right" => "ArrowRight".into(),
        "up" => "ArrowUp".into(),
        "down" => "ArrowDown".into(),
        "pageup" => "PageUp".into(),
        "pagedown" => "PageDown".into(),
        // The rest of the named keys, and letters, are only capitalised.
        "backspace" | "enter" | "escape" | "insert" | "delete" | "tab" | "home" | "end"
        | "space" => {
            let mut name = key.to_owned();
            name[..1].make_ascii_uppercase();
            name
        }
        _ if key.len() == 1 || key.starts_with('f') => key.to_ascii_uppercase(),
        _ => key.to_owned(),
    }
}

/// The binding a key press stands for, or `None` for a modifier on its own.
pub fn binding_from(keystroke: &Keystroke) -> Option<Binding> {
    let key = keystroke.key.as_str();
    if key.is_empty()
        || matches!(
            key,
            "shift" | "control" | "alt" | "platform" | "super" | "function" | "capslock"
        )
    {
        return None;
    }
    let held = keystroke.modifiers;
    // A shifted digit arrives as its symbol, without Shift.
    let digit = "!@#$%^&*()"
        .chars()
        .position(|symbol| key.chars().eq([symbol]))
        .filter(|_| !held.shift)
        .map(|at| (at + 1) % 10);
    let modifiers = [
        (held.control, ModifierName::Ctrl),
        (held.shift || digit.is_some(), ModifierName::Shift),
        (held.alt, ModifierName::Alt),
        (held.platform, ModifierName::Super),
    ]
    .into_iter()
    .filter_map(|(down, name)| down.then_some(name))
    .collect();
    Some(Binding {
        modifiers,
        key: digit.map_or_else(|| settings_name(key), |digit| digit.to_string()),
    })
}

impl std::fmt::Display for Binding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for name in &self.modifiers {
            write!(f, "{name:?} + ")?;
        }
        f.write_str(&self.key)
    }
}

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
        (CTRL_ALT, "P", A::PasswordManager),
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

    #[test]
    fn a_pressed_shortcut_is_named_as_the_built_in_ones_are() {
        let defaults = defaults();
        let named = |keys| binding_from(&press(keys)).expect("a binding");
        for (keys, action) in [
            ("ctrl-shift-t", KeyBindAction::TabNew),
            ("ctrl-!", KeyBindAction::TabActivate0),
            ("ctrl-shift-left", KeyBindAction::PaneFocusLeft),
            ("ctrl-shift-pageup", KeyBindAction::TabMoveLeft),
            ("ctrl-tab", KeyBindAction::TabNext),
            ("shift-insert", KeyBindAction::PastePrimary),
            ("f11", KeyBindAction::ToggleFullscreen),
        ] {
            assert_eq!(defaults.get(&named(keys)), Some(&action), "{keys}");
        }
        assert_eq!(named("ctrl-shift-t").to_string(), "Ctrl + Shift + T");
    }

    #[test]
    fn shortcuts_can_be_taken_off_moved_and_put_back() {
        use KeyBindAction as A;
        let binding = |keys| binding_from(&press(keys)).expect("a binding");
        let mut custom = Shortcuts::default();

        remove(&mut custom, &binding("ctrl-shift-t"));
        assert_eq!(bindings_for(&custom, A::TabNew), (Vec::new(), true));
        assert_eq!(action_for(&custom, &binding("ctrl-shift-t")), None);

        assign(&mut custom, binding("ctrl-shift-w"), A::TabNew);
        assert_eq!(
            action_for(&custom, &binding("ctrl-shift-w")),
            Some(A::TabNew)
        );
        assert_eq!(bindings_for(&custom, A::TabClose), (Vec::new(), false));

        reset(&mut custom, A::TabNew);
        assert_eq!(custom, Shortcuts::default());

        // Adding a built-in binding leaves nothing to save.
        assign(&mut custom, binding("ctrl-shift-t"), A::TabNew);
        assert_eq!(custom, Shortcuts::default());
    }
}
