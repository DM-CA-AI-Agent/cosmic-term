// SPDX-License-Identifier: GPL-3.0-only

//! The keyboard shortcuts page: what each action is bound to, and changing it.

use cosmic_gpui::{
    Button, ButtonKind, TextInput, TextInputEvent, caption, divider, heading, icon_button,
};
use gpui::{Context, Entity, Keystroke, SharedString, Window, div, prelude::*, px};

use crate::{
    keys::{self, Binding, KeyBindAction, Shortcuts},
    settings::write,
    text::{fill, label, text},
    window::Terminals,
};

/// What the page is in the middle of.
#[derive(Default)]
pub(crate) struct ShortcutsPage {
    /// Made the first time the page is shown.
    search: Option<Entity<TextInput>>,
    /// The action waiting for keys to be pressed.
    capture: Option<KeyBindAction>,
    /// Keys pressed for that action which already do something else.
    taken: Option<(Binding, KeyBindAction)>,
}

fn action_name(action: KeyBindAction) -> SharedString {
    match action.label_id() {
        (id, Some(number)) => fill(id, &[("number", number.to_string())]),
        (id, None) => label(id),
    }
}

impl Terminals {
    fn save_shortcuts(
        &mut self,
        change: impl FnOnce(&mut Shortcuts),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save(
            |config, handler| {
                let mut shortcuts = config.shortcuts_custom.clone();
                change(&mut shortcuts);
                let field = &mut config.shortcuts_custom;
                write(handler, "shortcuts_custom", field, shortcuts)
            },
            window,
            cx,
        );
        cx.notify();
    }

    fn capture(
        &mut self,
        action: Option<KeyBindAction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.shortcuts.capture = action;
        self.shortcuts.taken = None;
        // The keys have to reach the window, not the search field.
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Takes a key press for the shortcut being set. `false` if none is.
    pub(crate) fn capture_key(
        &mut self,
        keystroke: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(action) = self.shortcuts.capture else {
            return false;
        };
        if keystroke.key == "escape" && !keystroke.modifiers.modified() {
            self.capture(None, window, cx);
            return true;
        }
        // Nothing more is taken while the question about the last keys stands.
        if self.shortcuts.taken.is_some() {
            return true;
        }
        let Some(binding) = keys::binding_from(keystroke) else {
            return true;
        };
        match keys::action_for(&self.config.shortcuts_custom, &binding) {
            Some(existing) if existing != action => {
                self.shortcuts.taken = Some((binding, existing));
                cx.notify();
            }
            Some(_) => self.capture(None, window, cx),
            None => {
                self.capture(None, window, cx);
                self.save_shortcuts(|all| keys::assign(all, binding, action), window, cx);
            }
        }
        true
    }

    pub(crate) fn prepare_shortcuts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.shortcuts.capture = None;
        self.shortcuts.taken = None;
        if self.shortcuts.search.is_none() {
            let search = cx.new(|cx| TextInput::new(text("type-to-search"), cx));
            cx.subscribe_in(&search, window, |_, _, event: &TextInputEvent, _, cx| {
                if *event == TextInputEvent::Changed {
                    cx.notify();
                }
            })
            .detach();
            self.shortcuts.search = Some(search);
        }
    }

    /// The question asked when the keys pressed already do something else.
    fn taken_row(&self, action: KeyBindAction, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let (binding, existing) = self.shortcuts.taken.clone()?;
        let question = fill(
            "shortcut-replace-body",
            &[
                ("binding", binding.to_string()),
                ("existing", action_name(existing).to_string()),
                ("new_action", action_name(action).to_string()),
            ],
        );
        let this = cx.weak_entity();
        let replace = Button::new("replace-shortcut", text("replace"))
            .kind(ButtonKind::Suggested)
            .on_click(move |_, window, cx| {
                let binding = binding.clone();
                let _ = this.update(cx, |this, cx| {
                    this.capture(None, window, cx);
                    this.save_shortcuts(|all| keys::assign(all, binding, action), window, cx);
                });
            });
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(question)
                .child(replace),
        )
    }

    fn shortcut_action(&self, action: KeyBindAction, cx: &mut Context<Self>) -> gpui::Div {
        let id = action as u64;
        let (bindings, changed) = keys::bindings_for(&self.config.shortcuts_custom, action);
        let reset = changed.then(|| {
            icon_button(("reset-shortcut", id), "edit-undo-symbolic", "\u{21ba}", cx).on_click(
                cx.listener(move |this, _, window, cx| {
                    this.capture(None, window, cx);
                    this.save_shortcuts(|all| keys::reset(all, action), window, cx);
                }),
            )
        });
        let add = icon_button(("add-shortcut", id), "list-add-symbolic", "+", cx).on_click(
            cx.listener(move |this, _, window, cx| this.capture(Some(action), window, cx)),
        );
        let mut rows = div().flex().flex_col().child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(div().min_w_0().child(action_name(action)))
                .child(div().flex().flex_none().children(reset).child(add)),
        );
        if bindings.is_empty() {
            rows = rows.child(div().pl(px(16.0)).child(caption(text("no-shortcuts"))));
        }
        for (at, binding) in bindings.into_iter().enumerate() {
            let shown = binding.to_string();
            let delete = icon_button(
                ("remove-shortcut", id * 64 + at as u64),
                "edit-delete-symbolic",
                "\u{d7}",
                cx,
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.capture(None, window, cx);
                this.save_shortcuts(|all| keys::remove(all, &binding), window, cx);
            }));
            rows = rows.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pl(px(16.0))
                    .child(caption(shown))
                    .child(delete),
            );
        }
        if self.shortcuts.capture == Some(action) {
            let cancel = Button::new("cancel-shortcut", text("cancel"))
                .kind(ButtonKind::Text)
                .on_click({
                    let this = cx.weak_entity();
                    move |_, window, cx| {
                        let _ = this.update(cx, |this, cx| this.capture(None, window, cx));
                    }
                });
            let asked = self
                .taken_row(action, cx)
                .unwrap_or_else(|| div().child(text("shortcut-capture-hint")));
            rows = rows.child(div().pl(px(16.0)).child(asked).child(cancel));
        }
        rows
    }

    pub(crate) fn shortcut_rows(&self, cx: &mut Context<Self>) -> gpui::Div {
        let search = self.shortcuts.search.clone();
        let wanted = search
            .as_ref()
            .map_or_else(String::new, |input| input.read(cx).text().to_lowercase());
        let mut page = div().flex().flex_col().gap(px(8.0)).children(search);
        for (title, actions) in keys::groups() {
            let actions: Vec<_> = actions
                .iter()
                .copied()
                // There is no password manager to open here yet.
                .filter(|action| *action != KeyBindAction::PasswordManager)
                .filter(|action| action_name(*action).to_lowercase().contains(&wanted))
                .collect();
            if actions.is_empty() {
                continue;
            }
            page = page.child(divider(cx)).child(heading(text(title)));
            for action in actions {
                page = page.child(self.shortcut_action(action, cx));
            }
        }
        page
    }
}
