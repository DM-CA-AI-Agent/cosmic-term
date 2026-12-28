// SPDX-License-Identifier: GPL-3.0-only

//! `cosmic-term-gpui [-w dir] [--no-daemon] [-e command args…]`

mod config;
mod input;
mod keys;
mod panes;
mod passwords;
mod profiles;
mod schemes;
mod settings;
mod shortcuts;
mod terminal;
#[path = "../../src/terminal_theme.rs"]
mod terminal_theme;
mod text;
mod view;
mod window;

use std::{ffi::OsString, io::IsTerminal, path::PathBuf};

use alacritty_terminal::tty;
use cosmic_gpui::{CosmicTheme, Mode};
use gpui::{
    App, AppContext as _, Bounds, WindowBackgroundAppearance, WindowBounds, WindowOptions, px, size,
};

use crate::config::{APP_ID, AppTheme, Config};

const HELP: &str = "COSMIC Terminal

Usage: cosmic-term-gpui [options] [-e command [arguments]]

  -w, --working-directory <dir>  Start the shell in this directory
  -e, --command, --              Run the rest of the line instead of the shell
      --no-daemon                Stay attached to the terminal that started this
  -h, --help                     Show this help
  -V, --version                  Show the version";

#[derive(Debug, Default, PartialEq)]
struct Arguments {
    working_directory: Option<PathBuf>,
    command: Vec<String>,
    stay: bool,
}

/// `None` when only the help or the version was asked for.
fn arguments(line: impl IntoIterator<Item = OsString>) -> Result<Option<Arguments>, String> {
    let raw = clap_lex::RawArgs::new(line);
    let mut cursor = raw.cursor();
    raw.next_os(&mut cursor); // The program's own name.
    let mut out = Arguments::default();
    while let Some(argument) = raw.next_os(&mut cursor) {
        match argument.to_str() {
            Some("-h" | "--help") => {
                println!("{HELP}");
                return Ok(None);
            }
            Some("-V" | "--version") => {
                println!("cosmic-term-gpui {}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            Some("-w" | "--working-directory") => {
                let directory = raw
                    .next_os(&mut cursor)
                    .ok_or("missing the directory after --working-directory")?;
                out.working_directory = Some(directory.into());
            }
            Some("--no-daemon") => out.stay = true,
            Some("-e" | "--command" | "--") => break,
            _ => log::warn!("ignored argument {argument:?}"),
        }
    }
    while let Some(argument) = raw.next_os(&mut cursor) {
        out.command.push(argument.to_string_lossy().into_owned());
    }
    Ok(Some(out))
}

/// Draws in the chosen theme, or in the desktop's.
pub(crate) fn follow_theme(theme: AppTheme, cx: &mut App) {
    let mode = match theme {
        AppTheme::System => Mode::System,
        AppTheme::Dark => Mode::Dark,
        AppTheme::Light => Mode::Light,
    };
    CosmicTheme::set_mode(mode, cx);
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    let arguments = match arguments(std::env::args_os()) {
        Ok(Some(arguments)) => arguments,
        Ok(None) => return,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    // Give the shell that started us its prompt back.
    if !arguments.stay && std::io::stdin().is_terminal() {
        match fork::daemon(true, true) {
            Ok(fork::Fork::Child) => {}
            Ok(fork::Fork::Parent(_)) => std::process::exit(0),
            Err(error) => {
                eprintln!("cannot detach: {error}");
                std::process::exit(1);
            }
        }
    }

    tty::setup_env();
    // SAFETY: no other thread has been started yet.
    unsafe {
        std::env::set_var("TERM", "xterm-256color");
        std::env::set_var("COLORTERM", "truecolor");
    }

    let mut words = arguments.command.into_iter();
    let startup = tty::Options {
        shell: words
            .next()
            .map(|program| tty::Shell::new(program, words.collect())),
        working_directory: arguments.working_directory,
        ..tty::Options::default()
    };

    gpui_platform::application().run(move |cx: &mut App| {
        let config = Config::load();
        follow_theme(config.app_theme, cx);
        CosmicTheme::follow_changes(cx);
        text::localize();
        window::bind_keys(cx);

        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(800.0), px(600.0)),
                cx,
            ))),
            window_min_size: Some(size(px(360.0), px(180.0))),
            window_background: if config.opacity < 100 {
                WindowBackgroundAppearance::Transparent
            } else {
                WindowBackgroundAppearance::Opaque
            },
            app_id: Some(APP_ID.into()),
            ..Default::default()
        };
        let opened = cx.open_window(options, |window, cx| {
            cx.new(|cx| window::Terminals::new(config, startup, window, cx))
        });
        // Without a window there is nothing to close, so quit instead of lingering.
        cx.spawn(async move |cx| {
            if let Err(error) = opened.await {
                log::error!("failed to open the window: {error:#}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        cx.activate(true);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_after_the_command_flag_belongs_to_the_command() {
        let line = ["term", "-w", "/tmp", "-e", "ls", "-w", "--help"].map(OsString::from);
        assert_eq!(
            arguments(line).unwrap().unwrap(),
            Arguments {
                working_directory: Some("/tmp".into()),
                command: vec!["ls".into(), "-w".into(), "--help".into()],
                stay: false,
            }
        );
        assert!(arguments(["term", "-w"].map(OsString::from)).is_err());
    }
}
