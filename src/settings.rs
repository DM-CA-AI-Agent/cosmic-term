// SPDX-License-Identifier: GPL-3.0-only

//! The settings panel down the right of the window.

use cosmic_config::{Config as Handler, ConfigSet};
use cosmic_gpui::{
    CosmicTheme, Dropdown, about, divider, heading, icon_button, rgba, scroll, switch,
};
use gpui::{AnyElement, Context, IntoElement, SharedString, Window, div, font, prelude::*, px};

use crate::{
    config::{APP_ID, AppTheme, CONFIG_VERSION, ColorSchemeKind, Config},
    text::{label, text},
    window::Terminals,
};

const WIDTH: f32 = 320.0;
const REPOSITORY: &str = "https://github.com/pop-os/cosmic-term";

/// What the panel down the right shows.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Panel {
    Settings,
    Shortcuts,
    Passwords,
    About,
}
const ZOOM_STEPS: [u16; 6] = [25, 50, 75, 100, 150, 200];

type Outcome = Result<(), cosmic_config::Error>;

/// Writes one setting. Only its own key is written, so that a key that could not be
/// read is not replaced with a default.
pub(crate) fn write<T: serde::Serialize>(
    handler: &Handler,
    key: &str,
    field: &mut T,
    value: T,
) -> Outcome {
    handler.set(key, &value)?;
    *field = value;
    Ok(())
}

/// The installed families whose narrow and wide letters take the same room.
pub(crate) fn fixed_width_fonts(window: &Window) -> Vec<String> {
    let system = window.text_system();
    let size = px(16.0);
    let mut names = system.all_font_names();
    names.retain(|name| {
        let id = system.resolve_font(&font(name.clone()));
        match (system.advance(id, size, 'i'), system.advance(id, size, 'M')) {
            (Ok(narrow), Ok(wide)) => narrow.width > px(0.0) && narrow.width == wide.width,
            _ => false,
        }
    });
    names.sort();
    names.dedup();
    names
}

/// One setting, named on the left.
pub(crate) fn row(id: &str, control: impl IntoElement) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .min_h(px(36.0))
        .child(div().min_w_0().child(label(id)))
        .child(control)
}

impl Terminals {
    /// A change made by clicking: typing then goes on in the terminal, not in the
    /// control just used.
    fn change(
        &mut self,
        change: impl FnOnce(&mut Config, &Handler) -> Outcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save(change, window, cx);
        window.focus(&self.focus, cx);
    }

    pub(crate) fn save(
        &mut self,
        change: impl FnOnce(&mut Config, &Handler) -> Outcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut config = self.config.clone();
        let written =
            Handler::new(APP_ID, CONFIG_VERSION).and_then(|handler| change(&mut config, &handler));
        if let Err(error) = written {
            log::error!("cannot save the setting: {error}");
        }
        self.apply_config(config, window, cx);
    }

    /// A dropdown over `values` that saves the chosen one.
    fn choice<T: Clone + PartialEq + 'static>(
        &self,
        id: &'static str,
        values: Vec<T>,
        name: impl Fn(&T) -> String,
        current: &T,
        save: fn(&mut Config, &Handler, T) -> Outcome,
        cx: &mut Context<Self>,
    ) -> Dropdown {
        let labels = values.iter().map(name).collect();
        let selected = values.iter().position(|value| value == current);
        let this = cx.weak_entity();
        Dropdown::new(id, labels, selected, move |index, window, cx| {
            let Some(value) = values.get(*index).cloned() else {
                return;
            };
            // It fails only once the window has gone.
            let _ = this.update(cx, |this, cx| {
                this.change(|config, handler| save(config, handler, value), window, cx);
            });
        })
    }

    fn toggle(
        &self,
        id: &'static str,
        on: bool,
        save: fn(&mut Config, &Handler) -> Outcome,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        switch(id, on, cx).on_click(cx.listener(move |this, _, window, cx| {
            this.change(save, window, cx);
        }))
    }

    /// The color schemes of one lightness, by name.
    pub(crate) fn scheme_names(&self, kind: ColorSchemeKind) -> Vec<String> {
        let mut names: Vec<String> = self
            .themes
            .keys()
            .filter(|(_, of)| *of == kind)
            .map(|(name, _)| name.clone())
            .collect();
        names.sort_by_key(|name| name.to_lowercase());
        names
    }

    fn settings_rows(&self, cx: &mut Context<Self>) -> gpui::Div {
        let config = self.config.clone();
        let theme = self.choice(
            "app-theme",
            vec![AppTheme::System, AppTheme::Dark, AppTheme::Light],
            |theme| {
                let id = match theme {
                    AppTheme::System => "match-desktop",
                    AppTheme::Dark => "dark",
                    AppTheme::Light => "light",
                };
                text(id).to_string()
            },
            &config.app_theme,
            |config, handler, value| write(handler, "app_theme", &mut config.app_theme, value),
            cx,
        );
        let dark = self.choice(
            "syntax-dark",
            self.scheme_names(ColorSchemeKind::Dark),
            String::clone,
            &config.syntax_theme_dark,
            |config, handler, value| {
                write(
                    handler,
                    "syntax_theme_dark",
                    &mut config.syntax_theme_dark,
                    value,
                )
            },
            cx,
        );
        let light = self.choice(
            "syntax-light",
            self.scheme_names(ColorSchemeKind::Light),
            String::clone,
            &config.syntax_theme_light,
            |config, handler, value| {
                write(
                    handler,
                    "syntax_theme_light",
                    &mut config.syntax_theme_light,
                    value,
                )
            },
            cx,
        );
        let zoom = self.choice(
            "zoom-step",
            ZOOM_STEPS.to_vec(),
            |step| format!("{}px", f32::from(*step) / 100.0),
            &config.font_size_zoom_step_mul_100,
            |config, handler, value| {
                let field = &mut config.font_size_zoom_step_mul_100;
                write(handler, "font_size_zoom_step_mul_100", field, value)
            },
            cx,
        );
        let opacity = self.choice(
            "opacity",
            (0..=100).step_by(5).collect(),
            |opacity| format!("{opacity}%"),
            &config.opacity,
            |config, handler, value| write(handler, "opacity", &mut config.opacity, value),
            cx,
        );
        let family = self.choice(
            "font",
            self.fixed_width.clone(),
            String::clone,
            // The set family may not be installed: name the one in use.
            &self.font_family.to_string(),
            |config, handler, value| write(handler, "font_name", &mut config.font_name, value),
            cx,
        );
        let size = self.choice(
            "font-size",
            (4..=32).collect(),
            |size| format!("{size}px"),
            &config.font_size,
            |config, handler, value| write(handler, "font_size", &mut config.font_size, value),
            cx,
        );
        let weights: Vec<u16> = (1..=9).map(|hundreds| hundreds * 100).collect();
        let weight = self.choice(
            "font-weight",
            weights.clone(),
            u16::to_string,
            &config.font_weight,
            |config, handler, value| write(handler, "font_weight", &mut config.font_weight, value),
            cx,
        );
        let bold = self.choice(
            "bold-weight",
            weights,
            u16::to_string,
            &config.bold_font_weight,
            |config, handler, value| {
                write(
                    handler,
                    "bold_font_weight",
                    &mut config.bold_font_weight,
                    value,
                )
            },
            cx,
        );
        let bright = self.toggle(
            "bright-bold",
            config.use_bright_bold,
            |config, handler| {
                let value = !config.use_bright_bold;
                write(
                    handler,
                    "use_bright_bold",
                    &mut config.use_bright_bold,
                    value,
                )
            },
            cx,
        );
        let follow = self.toggle(
            "follow-mouse",
            config.focus_follow_mouse,
            |config, handler| {
                let value = !config.focus_follow_mouse;
                write(
                    handler,
                    "focus_follow_mouse",
                    &mut config.focus_follow_mouse,
                    value,
                )
            },
            cx,
        );
        let borders = self.toggle(
            "pane-borders",
            config.show_pane_borders,
            |config, handler| {
                let value = !config.show_pane_borders;
                write(
                    handler,
                    "show_pane_borders",
                    &mut config.show_pane_borders,
                    value,
                )
            },
            cx,
        );
        let header = self.toggle(
            "headerbar",
            config.show_headerbar,
            |config, handler| {
                let value = !config.show_headerbar;
                write(handler, "show_headerbar", &mut config.show_headerbar, value)
            },
            cx,
        );
        let inherit = self.toggle(
            "inherit-directory",
            config.tab_new_inherit_working_directory,
            |config, handler| {
                let value = !config.tab_new_inherit_working_directory;
                let field = &mut config.tab_new_inherit_working_directory;
                write(handler, "tab_new_inherit_working_directory", field, value)
            },
            cx,
        );
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(heading(text("appearance")))
            .child(row("theme", theme))
            .child(row("syntax-dark", dark))
            .child(row("syntax-light", light))
            .child(row("default-zoom-step", zoom))
            .child(row("opacity", opacity))
            .child(divider(cx))
            .child(heading(text("font")))
            .child(row("default-font", family))
            .child(row("default-font-size", size))
            .child(row("default-font-weight", weight))
            .child(row("default-bold-font-weight", bold))
            .child(row("use-bright-bold", bright))
            .child(divider(cx))
            .child(heading(text("splits")))
            .child(row("focus-follow-mouse", follow))
            .child(row("show-pane-borders", borders))
            .child(divider(cx))
            .child(heading(text("advanced")))
            .child(row("show-headerbar", header))
            .child(row("tab-new-inherit-working-directory", inherit))
            .child(self.profile_rows(cx))
            .child(self.scheme_rows(cx))
    }

    pub(crate) fn toggle_panel(
        &mut self,
        panel: Panel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.panel = (self.panel != Some(panel)).then_some(panel);
        self.renaming = None;
        if self.panel == Some(Panel::Settings) && self.fixed_width.is_empty() {
            self.fixed_width = fixed_width_fonts(window);
        }
        // Keys are not left being waited for once the page is put away.
        self.prepare_shortcuts(window, cx);
        self.reset_passwords(self.panel == Some(Panel::Passwords), cx);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub(crate) fn side_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let panel = self.panel?;
        let border = rgba(CosmicTheme::get(cx).primary(false).divider);
        let (title, content): (SharedString, AnyElement) = match panel {
            Panel::Settings => (
                text("settings"),
                scroll("settings", self.settings_rows(cx))
                    .flex_1()
                    .into_any_element(),
            ),
            Panel::Shortcuts => (
                text("keyboard-shortcuts"),
                scroll("shortcuts", self.shortcut_rows(cx))
                    .flex_1()
                    .into_any_element(),
            ),
            Panel::Passwords => (
                text("passwords-title"),
                scroll("passwords", self.password_rows(cx))
                    .flex_1()
                    .into_any_element(),
            ),
            Panel::About => (
                label("menu-about"),
                about(
                    APP_ID,
                    text("cosmic-terminal"),
                    env!("CARGO_PKG_VERSION"),
                    "GPL-3.0-only",
                    [
                        (text("repository"), REPOSITORY.to_owned()),
                        (text("support"), format!("{REPOSITORY}/issues")),
                    ],
                    cx,
                )
                .into_any_element(),
            ),
        };
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .child(heading(title))
            .child(
                icon_button("close-panel", "window-close-symbolic", "\u{d7}", cx).on_click(
                    cx.listener(move |this, _, window, cx| this.toggle_panel(panel, window, cx)),
                ),
            );
        Some(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .w(px(WIDTH))
                .min_h_0()
                .gap(px(8.0))
                .p(px(12.0))
                .border_l_1()
                .border_color(border)
                .child(header)
                .child(content)
                .into_any_element(),
        )
    }
}
