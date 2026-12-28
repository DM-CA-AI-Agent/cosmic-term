// SPDX-License-Identifier: GPL-3.0-only

//! The user's color schemes in the settings panel: import, export and delete.

use std::{collections::BTreeMap, fs, io::Read, path::Path};

use cosmic_gpui::{Button, ButtonKind, caption, divider, heading};
use gpui::{Context, IntoElement, PathPromptOptions, Window, div, prelude::*, px};

use crate::{
    config::{ColorScheme, ColorSchemeId, ColorSchemeKind},
    settings::write,
    text::{label, text},
    window::Terminals,
};

/// Far more than a scheme needs, so that a wrong file is not read into memory.
const LIMIT: u64 = 64 * 1024;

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
                        .child(div().flex().flex_none().child(export).child(delete)),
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
