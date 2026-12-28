// SPDX-License-Identifier: GPL-3.0-only

//! The profiles in the settings panel: named commands, folders and color schemes.

use std::collections::BTreeMap;

use cosmic_gpui::{
    Button, ButtonKind, TextInput, TextInputEvent, caption, divider, heading, switch,
};
use gpui::{Context, Entity, IntoElement, Subscription, Window, div, prelude::*, px};

use crate::{
    config::{ColorSchemeKind, Profile, ProfileId},
    settings::{row, write},
    text::{label, text},
    window::Terminals,
};

/// A part of a profile that is typed.
#[derive(Clone, Copy, Debug)]
enum Field {
    Name,
    Command,
    Directory,
    TabTitle,
}

const FIELDS: [(Field, &str); 4] = [
    (Field::Name, "name"),
    (Field::Command, "command-line"),
    (Field::Directory, "working-directory"),
    (Field::TabTitle, "tab-title"),
];

impl Field {
    fn of(self, profile: &mut Profile) -> &mut String {
        match self {
            Self::Name => &mut profile.name,
            Self::Command => &mut profile.command,
            Self::Directory => &mut profile.working_directory,
            Self::TabTitle => &mut profile.tab_title,
        }
    }
}

/// The profile that is open for editing, with its text fields.
pub(crate) struct ProfileEditor {
    id: ProfileId,
    inputs: Vec<(&'static str, Entity<TextInput>)>,
    _changes: Vec<Subscription>,
}

/// Adds a new profile after the last one.
fn add(profiles: &mut BTreeMap<ProfileId, Profile>) -> ProfileId {
    let id = profiles
        .last_key_value()
        .map_or_else(ProfileId::default, |(last, _)| ProfileId(last.0 + 1));
    profiles.insert(id, Profile::default());
    id
}

impl Terminals {
    fn save_profiles(
        &mut self,
        change: impl FnOnce(&mut BTreeMap<ProfileId, Profile>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save(
            |config, handler| {
                let mut profiles = config.profiles.clone();
                change(&mut profiles);
                if profiles == config.profiles {
                    return Ok(());
                }
                write(handler, "profiles", &mut config.profiles, profiles)
            },
            window,
            cx,
        );
    }

    fn edit_profile(&mut self, id: ProfileId, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .profile_editor
            .as_ref()
            .is_some_and(|open| open.id == id)
        {
            self.profile_editor = None;
            cx.notify();
            return;
        }
        let Some(mut profile) = self.config.profiles.get(&id).cloned() else {
            return;
        };
        let mut inputs = Vec::new();
        let mut changes = Vec::new();
        for (field, name) in FIELDS {
            let value = field.of(&mut profile).clone();
            let input = cx.new(|cx| {
                let mut input = TextInput::new(label(name), cx).keep_text_on_escape();
                input.set_text(&value, cx);
                input
            });
            changes.push(cx.subscribe_in(
                &input,
                window,
                move |this, input, event: &TextInputEvent, window, cx| {
                    if *event != TextInputEvent::Changed {
                        return;
                    }
                    let value = input.read(cx).text().to_owned();
                    this.save_profiles(
                        |profiles| {
                            if let Some(profile) = profiles.get_mut(&id) {
                                *field.of(profile) = value;
                            }
                        },
                        window,
                        cx,
                    );
                },
            ));
            inputs.push((name, input));
        }
        self.profile_editor = Some(ProfileEditor {
            id,
            inputs,
            _changes: changes,
        });
        cx.notify();
    }

    fn new_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut id = None;
        self.save_profiles(|profiles| id = Some(add(profiles)), window, cx);
        if let Some(id) = id {
            self.profile_editor = None;
            self.edit_profile(id, window, cx);
        }
    }

    fn remove_profile(&mut self, id: ProfileId, window: &mut Window, cx: &mut Context<Self>) {
        // Its tabs stay open, on the settings of no profile.
        for tab in self.tabs.values_mut() {
            if tab.profile == Some(id) {
                tab.profile = None;
            }
        }
        if self.config.default_profile == Some(id) {
            self.save(
                |config, handler| {
                    write(
                        handler,
                        "default_profile",
                        &mut config.default_profile,
                        None,
                    )
                },
                window,
                cx,
            );
        }
        self.save_profiles(
            |profiles| {
                profiles.remove(&id);
            },
            window,
            cx,
        );
        self.profile_editor = None;
    }

    /// The fields and switches of the open profile.
    fn profile_fields(&self, editor: &ProfileEditor, cx: &mut Context<Self>) -> gpui::Div {
        let id = editor.id;
        let Some(profile) = self.config.profiles.get(&id) else {
            return div();
        };
        let fields = editor.inputs.iter().fold(
            div().flex().flex_col().gap(px(4.0)).pl(px(8.0)),
            |fields, (name, input)| fields.child(caption(label(name))).child(input.clone()),
        );
        let scheme = |name: &'static str, kind, current: &String, cx: &mut Context<Self>| {
            let save = match kind {
                ColorSchemeKind::Dark => |profile: &mut Profile, value| {
                    profile.syntax_theme_dark = value;
                },
                ColorSchemeKind::Light => |profile: &mut Profile, value| {
                    profile.syntax_theme_light = value;
                },
            };
            let values = self.scheme_names(kind);
            let labels = values.clone();
            let selected = values.iter().position(|value| value == current);
            let this = cx.weak_entity();
            cosmic_gpui::Dropdown::new(name, labels, selected, move |index, window, cx| {
                let Some(value) = values.get(*index).cloned() else {
                    return;
                };
                // It fails only once the window has gone.
                let _ = this.update(cx, |this, cx| {
                    this.save_profiles(
                        |profiles| {
                            if let Some(profile) = profiles.get_mut(&id) {
                                save(profile, value);
                            }
                        },
                        window,
                        cx,
                    );
                    window.focus(&this.focus, cx);
                });
            })
        };
        let dark = scheme(
            "profile-dark",
            ColorSchemeKind::Dark,
            &profile.syntax_theme_dark,
            cx,
        );
        let light = scheme(
            "profile-light",
            ColorSchemeKind::Light,
            &profile.syntax_theme_light,
            cx,
        );
        let hold = switch("profile-hold", profile.drain_on_exit, cx).on_click(cx.listener(
            move |this, _, window, cx| {
                this.save_profiles(
                    |profiles| {
                        if let Some(profile) = profiles.get_mut(&id) {
                            profile.drain_on_exit = !profile.drain_on_exit;
                        }
                    },
                    window,
                    cx,
                );
                window.focus(&this.focus, cx);
            },
        ));
        let is_default = self.config.default_profile == Some(id);
        let default = switch("profile-default", is_default, cx).on_click(cx.listener(
            move |this, _, window, cx| {
                let value = (!is_default).then_some(id);
                this.save(
                    |config, handler| {
                        write(
                            handler,
                            "default_profile",
                            &mut config.default_profile,
                            value,
                        )
                    },
                    window,
                    cx,
                );
                window.focus(&this.focus, cx);
            },
        ));
        fields
            .child(row("syntax-dark", dark))
            .child(row("syntax-light", light))
            .child(row("hold", hold))
            .child(row("make-default", default))
    }

    pub(crate) fn profile_rows(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mut rows = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(divider(cx))
            .child(heading(text("profiles")));
        for (name, id) in self.config.profile_names() {
            let open = self.profile_editor.as_ref().filter(|open| open.id == id);
            let edit = Button::new(("edit-profile", id.0), name)
                .kind(ButtonKind::Text)
                .selected(open.is_some())
                .on_click({
                    let this = cx.weak_entity();
                    move |_, window, cx| {
                        let _ = this.update(cx, |this, cx| this.edit_profile(id, window, cx));
                    }
                });
            let remove = Button::new(("remove-profile", id.0), "\u{d7}")
                .kind(ButtonKind::Text)
                .on_click({
                    let this = cx.weak_entity();
                    move |_, window, cx| {
                        let _ = this.update(cx, |this, cx| this.remove_profile(id, window, cx));
                    }
                });
            rows = rows.child(
                div()
                    .flex()
                    .justify_between()
                    .child(div().min_w_0().overflow_hidden().child(edit))
                    .child(remove),
            );
            if let Some(editor) = open {
                rows = rows.child(self.profile_fields(editor, cx));
            }
        }
        let this = cx.weak_entity();
        rows.child(Button::new("add-profile", text("add-profile")).on_click(
            move |_, window, cx| {
                let _ = this.update(cx, |this, cx| this.new_profile(window, cx));
            },
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_profile_never_takes_the_place_of_another() {
        let mut profiles = BTreeMap::new();
        assert_eq!(add(&mut profiles), ProfileId(0));
        assert_eq!(add(&mut profiles), ProfileId(1));
        profiles.remove(&ProfileId(0));
        assert_eq!(add(&mut profiles), ProfileId(2));
        assert_eq!(profiles.len(), 2);
    }
}
