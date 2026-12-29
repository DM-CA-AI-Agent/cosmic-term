// SPDX-License-Identifier: GPL-3.0-only

//! The password manager: passwords kept in the desktop's keyring, typed into the
//! terminal on request.

use cosmic_gpui::{Button, ButtonKind, TextInput, TextInputEvent, caption, divider, icon_button};
use gpui::{Context, Entity, Focusable, Subscription, Task, Window, div, prelude::*, px};
use zeroize::Zeroizing;

use crate::{text::text, window::Terminals};

/// A password on its way between the keyring and the terminal. Wiped when dropped.
type Secret = Zeroizing<String>;

/// The entries in the keyring, under the attributes earlier releases used.
mod store {
    use std::collections::HashMap;

    use secret_service::{Collection, EncryptionType, Item, SecretService};
    use zeroize::Zeroizing;

    use super::Secret;

    const APPLICATION: &str = "com.system76.CosmicTerm";

    fn attributes(identifier: Option<&str>) -> HashMap<&str, &str> {
        let mut attributes = HashMap::from([("application", APPLICATION)]);
        if let Some(identifier) = identifier {
            attributes.insert("identifier", identifier);
        }
        attributes
    }

    async fn connect() -> Result<SecretService<'static>, String> {
        SecretService::connect(EncryptionType::Dh)
            .await
            .map_err(|error| error.to_string())
    }

    async fn collection<'a>(service: &'a SecretService<'a>) -> Result<Collection<'a>, String> {
        let collection = service
            .get_default_collection()
            .await
            .map_err(|error| error.to_string())?;
        collection
            .ensure_unlocked()
            .await
            .map_err(|error| error.to_string())?;
        Ok(collection)
    }

    async fn find<'a>(
        collection: &'a Collection<'a>,
        identifier: &str,
    ) -> Result<Option<Item<'a>>, String> {
        let items = collection
            .search_items(attributes(Some(identifier)))
            .await
            .map_err(|error| error.to_string())?;
        Ok(items.into_iter().next())
    }

    pub async fn list() -> Result<Vec<String>, String> {
        let service = connect().await?;
        let collection = collection(&service).await?;
        let items = collection
            .search_items(attributes(None))
            .await
            .map_err(|error| error.to_string())?;
        let mut names = Vec::new();
        for item in items {
            if let Ok(mut attributes) = item.get_attributes().await
                && let Some(name) = attributes.remove("identifier")
            {
                names.push(name);
            }
        }
        names.sort();
        Ok(names)
    }

    pub async fn get(identifier: String) -> Result<Secret, String> {
        let service = connect().await?;
        let collection = collection(&service).await?;
        let item = find(&collection, &identifier)
            .await?
            .ok_or_else(|| format!("no password is saved as {identifier}"))?;
        let secret = Zeroizing::new(item.get_secret().await.map_err(|error| error.to_string())?);
        let secret = std::str::from_utf8(&secret).map_err(|error| error.to_string())?;
        Ok(Zeroizing::new(secret.to_owned()))
    }

    /// Writes `secret` as `identifier`, which replaces what was called `before`.
    pub async fn put(
        before: Option<String>,
        identifier: String,
        secret: Secret,
    ) -> Result<(), String> {
        let service = connect().await?;
        let collection = collection(&service).await?;
        // Renaming must not write over another entry without being asked.
        if before.as_deref() != Some(identifier.as_str())
            && find(&collection, &identifier).await?.is_some()
        {
            return Err(format!("a password is already saved as {identifier}"));
        }
        collection
            .create_item(
                &format!("CosmicTerm - {identifier}"),
                attributes(Some(&identifier)),
                secret.as_bytes(),
                true,
                "text/plain",
            )
            .await
            .map_err(|error| error.to_string())?;
        // The old name goes only once the new one is safely written.
        if let Some(before) = before
            && before != identifier
            && let Some(item) = find(&collection, &before).await?
        {
            item.delete().await.map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    pub async fn delete(identifier: String) -> Result<(), String> {
        let service = connect().await?;
        let collection = collection(&service).await?;
        if let Some(item) = find(&collection, &identifier).await? {
            item.delete().await.map_err(|error| error.to_string())?;
        }
        Ok(())
    }
}

/// The entry open for editing.
struct Editing {
    /// Its name in the keyring, if it is there yet.
    saved_as: Option<String>,
    name: Entity<TextInput>,
    secret: Entity<TextInput>,
    _submitted: [Subscription; 2],
}

#[derive(Default)]
pub(crate) struct Passwords {
    names: Vec<String>,
    editing: Option<Editing>,
    /// The entry whose removal is waiting to be confirmed.
    removing: Option<String>,
    error: Option<String>,
    /// The tab a password goes into: the one in use when the page was opened.
    target: Option<u64>,
    /// What is being asked of the keyring. Dropping it gives up on the answer.
    pending: Option<Task<()>>,
}

impl Terminals {
    /// Starts or ends a visit to the page. Nothing secret outlives it.
    pub(crate) fn reset_passwords(&mut self, open: bool, cx: &mut Context<Self>) {
        self.passwords = Passwords::default();
        if open {
            self.passwords.target = self.active_in(self.focused);
            self.reload_passwords(cx);
        }
    }

    /// Asks the keyring for something off the main thread, then hands the answer
    /// to `done`.
    fn ask_keyring<T: Send + 'static>(
        &mut self,
        request: impl Future<Output = Result<T, String>> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let request = cx.background_spawn(request);
        self.passwords.error = None;
        self.passwords.pending = Some(cx.spawn_in(window, async move |this, cx| {
            let answer = request.await;
            // It fails only once the window has gone.
            let _ = this.update_in(cx, |this, window, cx| {
                match answer {
                    Ok(value) => done(this, value, window, cx),
                    Err(error) => {
                        log::warn!("keyring: {error}");
                        this.passwords.error = Some(error);
                    }
                }
                cx.notify();
            });
        }));
    }

    fn reload_passwords(&mut self, cx: &mut Context<Self>) {
        let request = cx.background_spawn(store::list());
        self.passwords.pending = Some(cx.spawn(async move |this, cx| {
            let answer = request.await;
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(names) => this.passwords.names = names,
                    Err(error) => this.passwords.error = Some(error),
                }
                cx.notify();
            });
        }));
    }

    fn paste_password(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.passwords.target;
        self.ask_keyring(
            store::get(name),
            move |this, secret, window, cx| {
                // Only ever into the tab the page was opened from.
                if let Some(tab) = target.and_then(|id| this.tabs.get_mut(&id)) {
                    tab.terminal.paste(&secret);
                    this.toggle_panel(crate::settings::Panel::Passwords, window, cx);
                }
            },
            window,
            cx,
        );
    }

    fn edit_password(
        &mut self,
        saved_as: Option<String>,
        secret: Secret,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = cx.new(|cx| {
            let mut input = TextInput::new(text("password-input-description"), cx);
            input.set_text(saved_as.as_deref().unwrap_or_default(), cx);
            input
        });
        let password = cx.new(|cx| {
            let mut input = TextInput::password(text("password-input"), cx);
            input.set_text(&secret, cx);
            input
        });
        let submitted = [&name, &password].map(|input| {
            cx.subscribe_in(
                input,
                window,
                |this, _, event: &TextInputEvent, window, cx| {
                    if *event == TextInputEvent::Submitted {
                        this.save_password(window, cx);
                    }
                },
            )
        });
        window.focus(&name.focus_handle(cx), cx);
        self.passwords.editing = Some(Editing {
            saved_as,
            name,
            secret: password,
            _submitted: submitted,
        });
        cx.notify();
    }

    fn save_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editing) = &self.passwords.editing else {
            return;
        };
        let name = editing.name.read(cx).text().trim().to_owned();
        if name.is_empty() {
            return;
        }
        let secret = Zeroizing::new(editing.secret.read(cx).text().to_owned());
        self.ask_keyring(
            store::put(editing.saved_as.clone(), name, secret),
            |this, (), window, cx| {
                this.passwords.editing = None;
                window.focus(&this.focus, cx);
                this.reload_passwords(cx);
            },
            window,
            cx,
        );
    }

    fn password_editor(&self, editing: &Editing, cx: &mut Context<Self>) -> gpui::Div {
        let shown = editing.secret.read(cx).is_revealed();
        let secret = editing.secret.clone();
        let reveal = icon_button(
            "reveal-password",
            if shown {
                "view-conceal-symbolic"
            } else {
                "view-reveal-symbolic"
            },
            "\u{25c9}",
            cx,
        )
        .on_click(move |_, _, cx| {
            secret.update(cx, |input, cx| input.set_revealed(!shown, cx));
        });
        let save = Button::new("save-password", text("save"))
            .kind(ButtonKind::Suggested)
            .on_click({
                let this = cx.weak_entity();
                move |_, window, cx| {
                    let _ = this.update(cx, |this, cx| this.save_password(window, cx));
                }
            });
        let cancel = Button::new("cancel-password", text("cancel"))
            .kind(ButtonKind::Text)
            .on_click({
                let this = cx.weak_entity();
                move |_, window, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.passwords.editing = None;
                        this.passwords.error = None;
                        window.focus(&this.focus, cx);
                        cx.notify();
                    });
                }
            });
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(caption(text("password-input-description")))
            .child(editing.name.clone())
            .child(caption(text("password-input")))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(div().flex_1().min_w_0().child(editing.secret.clone()))
                    .child(reveal),
            )
            .child(div().flex().gap(px(8.0)).child(save).child(cancel))
    }

    fn password_entry(&self, at: usize, name: String, cx: &mut Context<Self>) -> gpui::Div {
        let paste = Button::new(("paste-password", at), name.clone())
            .kind(ButtonKind::Text)
            .on_click({
                let this = cx.weak_entity();
                let name = name.clone();
                move |_, window, cx| {
                    let name = name.clone();
                    let _ = this.update(cx, |this, cx| this.paste_password(name, window, cx));
                }
            });
        let edit = icon_button(("edit-password", at), "edit-symbolic", "\u{270e}", cx).on_click({
            let name = name.clone();
            cx.listener(move |this, _, window, cx| {
                this.passwords.removing = None;
                let saved_as = name.clone();
                this.ask_keyring(
                    store::get(saved_as.clone()),
                    move |this, secret, window, cx| {
                        this.edit_password(Some(saved_as), secret, window, cx);
                    },
                    window,
                    cx,
                );
            })
        });
        let remove = icon_button(
            ("remove-password", at),
            "edit-delete-symbolic",
            "\u{d7}",
            cx,
        )
        .on_click({
            let name = name.clone();
            cx.listener(move |this, _, _, cx| {
                this.passwords.removing = Some(name.clone());
                cx.notify();
            })
        });
        let mut entry = div().flex().flex_col().child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(div().min_w_0().child(paste))
                .child(div().flex().flex_none().child(edit).child(remove)),
        );
        if self.passwords.removing.as_ref() == Some(&name) {
            let confirm = Button::new("confirm-remove-password", text("delete"))
                .kind(ButtonKind::Destructive)
                .on_click({
                    let this = cx.weak_entity();
                    move |_, window, cx| {
                        let name = name.clone();
                        let _ = this.update(cx, |this, cx| {
                            this.passwords.removing = None;
                            this.ask_keyring(
                                store::delete(name),
                                |this, (), _, cx| this.reload_passwords(cx),
                                window,
                                cx,
                            );
                        });
                    }
                });
            entry = entry.child(confirm);
        }
        entry
    }

    pub(crate) fn password_rows(&self, cx: &mut Context<Self>) -> gpui::Div {
        let mut page = div().flex().flex_col().gap(px(8.0));
        if let Some(error) = &self.passwords.error {
            page = page.child(caption(error.clone()));
        }
        if let Some(editing) = &self.passwords.editing {
            return page.child(self.password_editor(editing, cx));
        }
        for (at, name) in self.passwords.names.clone().into_iter().enumerate() {
            page = page.child(self.password_entry(at, name, cx));
        }
        let add = Button::new("add-password", text("add-password")).on_click({
            let this = cx.weak_entity();
            move |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.edit_password(None, Secret::default(), window, cx);
                });
            }
        });
        page.child(divider(cx)).child(add)
    }
}
