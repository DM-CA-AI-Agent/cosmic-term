// SPDX-License-Identifier: GPL-3.0-only

//! The terminal's translations, shared with the libcosmic app.

use std::sync::LazyLock;

use gpui::SharedString;
use i18n_embed::{DefaultLocalizer, LanguageLoader, Localizer, fluent::FluentLanguageLoader};
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "../i18n/"]
struct Localizations;

static LOADER: LazyLock<FluentLanguageLoader> = LazyLock::new(|| {
    let language = "en".parse().expect("en is a language tag");
    let loader = FluentLanguageLoader::new("cosmic_term", language);
    if let Err(error) = loader.load_fallback_language(&Localizations) {
        log::error!("cannot load the English strings: {error}");
    }
    loader
});

pub fn localize() {
    let requested = i18n_embed::DesktopLanguageRequester::requested_languages();
    let localizer = DefaultLocalizer::new(&*LOADER, &Localizations);
    if let Err(error) = localizer.select(&requested) {
        log::warn!("cannot load the translations: {error}");
    }
}

/// The translation of `id`, or `id` itself so a missing string is visible.
pub fn text(id: &str) -> SharedString {
    if LOADER.has(id) {
        LOADER.get(id).into()
    } else {
        id.to_owned().into()
    }
}

/// The translation of `id` with its blanks filled in.
pub fn fill(id: &str, values: &[(&str, String)]) -> SharedString {
    let args: std::collections::HashMap<_, _> = values.iter().cloned().collect();
    // Without the invisible marks that Fluent puts around what it fills in.
    LOADER
        .get_args(id, args)
        .replace(['\u{2068}', '\u{2069}'], "")
        .into()
}

/// A menu label without the dots that say a dialog follows.
pub fn label(id: &str) -> SharedString {
    text(id)
        .trim_end_matches(['.', '\u{2026}'])
        .to_owned()
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_label_has_a_translation() {
        // Every literal handed to the functions above, so a new one cannot be missed.
        let ids = ["text(\"", "label(\""]
            .iter()
            .flat_map(|call| {
                [
                    include_str!("window.rs"),
                    include_str!("shortcuts.rs"),
                    include_str!("passwords.rs"),
                ]
                .into_iter()
                .flat_map(move |file| file.split(call).skip(1))
            })
            .filter_map(|rest| rest.split('"').next());
        let mut checked = 0;
        for id in ids {
            assert!(LOADER.has(id), "{id}");
            checked += 1;
        }
        assert!(checked > 15, "found only {checked}");
    }
}
