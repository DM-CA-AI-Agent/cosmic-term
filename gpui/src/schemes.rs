// SPDX-License-Identifier: GPL-3.0-only

//! The user's color schemes in the settings panel: import, export and delete.

use std::{collections::BTreeMap, fs, io::Read, path::Path};

use cosmic_gpui::{Button, ButtonKind, TextInput, TextInputEvent, caption, divider, heading};
use gpui::{
    Context, Entity, Focusable, IntoElement, PathPromptOptions, Subscription, Window, div,
    prelude::*, px,
};

use crate::{
    config::{ColorScheme, ColorSchemeId, ColorSchemeKind},
    settings::write,
    text::{label, text},
    window::Terminals,
};

/// Far more than a scheme needs, so that a wrong file is not read into memory.
const LIMIT: u64 = 64 * 1024;

/// The color scheme whose name is being typed over.
pub(crate) struct Renaming {
    kind: ColorSchemeKind,
    id: ColorSchemeId,
    input: Entity<TextInput>,
    _submitted: Subscription,
}

/// Gives a scheme a new name. An empty one is not taken.
fn rename(schemes: &mut BTreeMap<ColorSchemeId, ColorScheme>, id: ColorSchemeId, name: &str) {
    let name = name.trim();
    if let Some(scheme) = schemes.get_mut(&id)
        && !name.is_empty()
    {
        scheme.name = name.to_owned();
    }
}

fn read(path: &Path) -> Result<ColorScheme, String> {
    let mut contents = String::new();
    fs::File::open(path)
        .and_then(|file| file.take(LIMIT + 1).read_to_string(&mut contents))
        .map_err(|error| error.to_string())?;
    if contents.len() as u64 > LIMIT {
        return Err("the file is too large for a color scheme".to_owned());
    }
    ron::from_str(&contents).map_err(|error| error.to_string())
}

fn add(schemes: &mut BTreeMap<ColorSchemeId, ColorScheme>, scheme: ColorScheme) {
    let id = schemes
        .last_key_value()
        .map_or_else(ColorSchemeId::default, |(last, _)| {
            ColorSchemeId(last.0 + 1)
        });
    schemes.insert(id, scheme);
}

impl Terminals {
    fn save_schemes(
        &mut self,
        kind: ColorSchemeKind,
        change: impl FnOnce(&mut BTreeMap<ColorSchemeId, ColorScheme>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save(
            |config, handler| {
                let (key, current) = match kind {
                    ColorSchemeKind::Dark => ("color_schemes_dark", &mut config.color_schemes_dark),
                    ColorSchemeKind::Light => {
                        ("color_schemes_light", &mut config.color_schemes_light)
                    }
                };
                let mut schemes = current.clone();
                change(&mut schemes);
                write(handler, key, current, schemes)
            },
            window,
            cx,
        );
    }

    fn start_rename(
        &mut self,
        kind: ColorSchemeKind,
        id: ColorSchemeId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(scheme) = self.config.color_schemes(kind).get(&id) else {
            return;
        };
        let name = scheme.name.clone();
        let input = cx.new(|cx| {
            let mut input = TextInput::new(text("rename"), cx);
            input.set_text(&name, cx);
            input
        });
        let submitted = cx.subscribe_in(
            &input,
            window,
            move |this, input, event: &TextInputEvent, window, cx| {
                if *event != TextInputEvent::Submitted {
                    return;
                }
                let name = input.read(cx).text().to_owned();
                this.renaming = None;
                this.save_schemes(kind, |all| rename(all, id, &name), window, cx);
                window.focus(&this.focus, cx);
                cx.notify();
            },
        );
        window.focus(&input.focus_handle(cx), cx);
        self.renaming = Some(Renaming {
            kind,
            id,
            input,
            _submitted: submitted,
        });
        cx.notify();
    }

    fn import_schemes(
        &mut self,
        kind: ColorSchemeKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(text("import")),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            let read: Vec<_> = paths
                .iter()
                .map(|path| read(path).map_err(|error| format!("{}: {error}", path.display())))
                .collect();
            // It fails only once the window has gone.
            let _ = this.update_in(cx, |this, window, cx| {
                this.scheme_errors.clear();
                let mut schemes = Vec::new();
                for result in read {
                    match result {
                        Ok(scheme) => schemes.push(scheme),
                        Err(error) => this.scheme_errors.push(error),
                    }
                }
                this.save_schemes(
                    kind,
                    |all| schemes.into_iter().for_each(|scheme| add(all, scheme)),
                    window,
                    cx,
                );
                cx.notify();
            });
        })
        .detach();
    }

    fn export_scheme(
        &mut self,
        kind: ColorSchemeKind,
        id: ColorSchemeId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(scheme) = self.config.color_schemes(kind).get(&id).cloned() else {
            return;
        };
        let name = format!("{}.ron", scheme.name.replace(['/', '\0'], "-"));
        let folder = std::env::home_dir().unwrap_or_else(|| "/".into());
        let chosen = cx.prompt_for_new_path(&folder, Some(&name));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = chosen.await else {
                return;
            };
            let written = ron::ser::to_string_pretty(&scheme, ron::ser::PrettyConfig::new())
                .map_err(|error| error.to_string())
                .and_then(|ron| fs::write(&path, ron).map_err(|error| error.to_string()));
            if let Err(error) = written {
                let _ = this.update(cx, |this, cx| {
                    this.scheme_errors = vec![format!("{}: {error}", path.display())];
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn scheme_rows(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mut rows = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(divider(cx))
            .child(heading(label("color-schemes")));
        for (kind, title, key) in [
            (ColorSchemeKind::Dark, "syntax-dark", "dark"),
            (ColorSchemeKind::Light, "syntax-light", "light"),
        ] {
            rows = rows.child(caption(text(title)));
            for (name, id) in self.config.color_scheme_names(kind) {
                if let Some(renaming) = &self.renaming
                    && (renaming.kind, renaming.id) == (kind, id)
                {
                    rows = rows.child(renaming.input.clone());
                    continue;
                }
                let renamed = Button::new(
                    ("rename", id.0 * 2 + u64::from(key == "light")),
                    text("rename"),
                )
                .kind(ButtonKind::Text)
                .on_click({
                    let this = cx.weak_entity();
                    move |_, window, cx| {
                        let _ = this.update(cx, |this, cx| {
                            this.start_rename(kind, id, window, cx);
                        });
                    }
                });
                let export = Button::new((key, id.0 * 2), text("export"))
                    .kind(ButtonKind::Text)
                    .on_click({
                        let this = cx.weak_entity();
                        move |_, window, cx| {
                            let _ = this.update(cx, |this, cx| {
                                this.export_scheme(kind, id, window, cx);
                            });
                        }
                    });
                let delete = Button::new((key, id.0 * 2 + 1), text("delete"))
                    .kind(ButtonKind::Text)
                    .on_click({
                        let this = cx.weak_entity();
                        move |_, window, cx| {
                            let _ = this.update(cx, |this, cx| {
                                this.save_schemes(
                                    kind,
                                    |all| {
                                        all.remove(&id);
                                    },
                                    window,
                                    cx,
                                );
                            });
                        }
                    });
                rows = rows.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(div().min_w_0().truncate().child(name))
                        .child(
                            div()
                                .flex()
                                .flex_none()
                                .child(renamed)
                                .child(export)
                                .child(delete),
                        ),
                );
            }
            let this = cx.weak_entity();
            rows = rows.child(
                Button::new(
                    ("import", u64::from(kind == ColorSchemeKind::Light)),
                    text("import"),
                )
                .on_click(move |_, window, cx| {
                    let _ = this.update(cx, |this, cx| this.import_schemes(kind, window, cx));
                }),
            );
        }
        if !self.scheme_errors.is_empty() {
            rows = rows.child(caption(text("import-errors")));
            rows = rows.children(self.scheme_errors.iter().cloned().map(caption));
        }
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_color_scheme_of_a_sensible_size_is_read() {
        let folder = std::env::temp_dir().join(format!("term-schemes-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let file = |name: &str, contents: &str| {
            let path = folder.join(name);
            fs::write(&path, contents).unwrap();
            path
        };

        let good = file("good.ron", "(name: \"Mine\", foreground: \"#ffffff\")");
        assert_eq!(read(&good).unwrap().name, "Mine");
        assert!(read(&file("unknown.ron", "(command: \"rm\")")).is_err());
        let large = format!("(name: \"{}\")", "a".repeat(LIMIT as usize));
        assert!(read(&file("large.ron", &large)).is_err());
        assert!(read(&folder.join("missing.ron")).is_err());

        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_scheme_keeps_its_name_rather_than_losing_it() {
        let mut schemes = BTreeMap::new();
        add(&mut schemes, ColorScheme::default());
        rename(&mut schemes, ColorSchemeId(0), "  Mine ");
        rename(&mut schemes, ColorSchemeId(0), "   ");
        rename(&mut schemes, ColorSchemeId(9), "Other");
        assert_eq!(schemes[&ColorSchemeId(0)].name, "Mine");
        assert_eq!(schemes.len(), 1);
    }

    #[test]
    fn an_imported_scheme_never_takes_the_place_of_another() {
        let mut schemes = BTreeMap::new();
        add(&mut schemes, ColorScheme::default());
        add(&mut schemes, ColorScheme::default());
        schemes.remove(&ColorSchemeId(0));
        add(&mut schemes, ColorScheme::default());
        assert_eq!(schemes.len(), 2);
        assert!(schemes.contains_key(&ColorSchemeId(2)));
    }
}
