// SPDX-License-Identifier: GPL-3.0-only

//! The window: panes and their tabs, menus, shortcuts, the find bar and the mouse.

use std::{collections::HashMap, process::Stdio};

use alacritty_terminal::{
    event::Event,
    grid::Scroll,
    selection::SelectionType,
    term::{ClipboardType, TermMode, color::Colors},
    tty,
};
use cosmic_gpui::{
    Button as PushButton, CosmicTheme, MenuEntry, MenuState, TextInput, TextInputEvent,
    context_menu, header_bar, icon_button, menu_bar, resize_edges, rgba, window_frame,
};
use futures::{StreamExt, channel::mpsc};
use gpui::{
    Action, AnyElement, App, ClipboardItem, ClipboardKind, Context, DragMoveEvent, Empty, Entity,
    ExternalPaths, FocusHandle, Focusable, KeyBinding, KeyDownEvent, ModifiersChangedEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, ScrollEvent, SharedString,
    Subscription, Window, WindowBackgroundAppearance, actions, div, prelude::*, px, relative,
};

use crate::{
    config::{COSMIC_THEME_DARK, COSMIC_THEME_LIGHT, ColorSchemeKind, Config, ProfileId},
    input::{self, Button, MouseEncoding, MouseKind},
    keys::{KeyBindAction, KeyMap},
    panes::{Toward, Tree, move_item},
    passwords::Passwords,
    profiles::ProfileEditor,
    schemes::Renaming,
    settings::Panel,
    shortcuts::ShortcutsPage,
    terminal::{Palette, Terminal, dropped_text},
    terminal_theme::terminal_themes,
    text::{label, text},
    view::{Layout, SCROLLBAR},
};

/// Around the find bar.
const FIND: &str = "TerminalFind";

/// Something the menus and shortcuts can ask for.
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = terminal, no_json)]
struct Run(KeyBindAction);

/// A new tab with a profile's command and colors.
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = terminal, no_json)]
struct OpenProfile(u64);

actions!(terminal_find, [FindNext, FindPrevious, CloseFind]);
actions!(
    terminal_link,
    [OpenLink, ShowAbout, ShowShortcuts, CopyLink]
);

pub fn bind_keys(cx: &mut App) {
    let find = Some(FIND);
    cx.bind_keys([
        KeyBinding::new("escape", CloseFind, find),
        KeyBinding::new("shift-enter", FindPrevious, find),
    ]);
}

pub struct Tab {
    pub terminal: Terminal,
    title: SharedString,
    /// Set by the profile; the program cannot rename such a tab.
    title_override: Option<SharedString>,
    pub(crate) profile: Option<ProfileId>,
}

/// The tabs sharing one pane.
struct Pane {
    tabs: Vec<u64>,
    active: usize,
}

/// What the held mouse button is doing.
#[derive(Clone, Copy)]
enum Drag {
    Select(u64),
    Report(u64, Button),
    Scrollbar(u64),
}

struct Find {
    input: Entity<TextInput>,
    failed: bool,
    _submitted: Subscription,
}

/// The space between two panes, which is also what resizes them.
const DIVIDER: f32 = 4.0;

/// The divider being dragged, by the way to its split.
struct DraggedDivider(Vec<bool>);

/// A tab being dragged along its pane's tab bar, and what it looks like on the way.
#[derive(Clone)]
struct DraggedTab {
    pane: u64,
    id: u64,
    title: SharedString,
}

impl Render for DraggedTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = CosmicTheme::get(cx);
        div()
            .px(px(10.0))
            .py(px(2.0))
            .rounded(px(8.0))
            .bg(rgba(theme.background(false).component.hover))
            .child(self.title.clone())
    }
}

pub struct Terminals {
    pub(crate) config: Config,
    pub(crate) themes: HashMap<(String, ColorSchemeKind), Colors>,
    keys: KeyMap,
    pub(crate) tabs: HashMap<u64, Tab>,
    panes: HashMap<u64, Pane>,
    tree: Tree,
    pub(crate) focused: u64,
    maximized: bool,
    pub(crate) zoom: i8,
    pub(crate) font_family: SharedString,
    pub(crate) layouts: HashMap<u64, Layout>,
    pub(crate) focus: FocusHandle,
    pub(crate) preedit: String,
    next_id: u64,
    events: mpsc::UnboundedSender<(u64, Event)>,
    /// The terminal that was last told it has the keyboard.
    told: Option<u64>,
    drag: Option<Drag>,
    /// Where the mouse was last seen, and whether Ctrl is held.
    pub(crate) pointer: Option<gpui::Point<Pixels>>,
    pub(crate) control: bool,
    /// The link the context menu was opened on.
    menu_link: Option<String>,
    scrolled: gpui::Point<f32>,
    find: Option<Find>,
    menu: Entity<MenuState>,
    context: Entity<MenuState>,
    error: Option<SharedString>,
    pub(crate) panel: Option<Panel>,
    /// Found the first time the settings are opened.
    pub(crate) fixed_width: Vec<String>,
    pub(crate) profile_editor: Option<ProfileEditor>,
    pub(crate) scheme_errors: Vec<String>,
    pub(crate) renaming: Option<Renaming>,
    pub(crate) shortcuts: ShortcutsPage,
    pub(crate) passwords: Passwords,
}

/// The set font, or else the first fixed-width family that is installed.
fn pick_font(wanted: &str, window: &Window) -> SharedString {
    let installed = window.text_system().all_font_names();
    [
        wanted,
        "Noto Sans Mono",
        "DejaVu Sans Mono",
        "Liberation Mono",
    ]
    .into_iter()
    .find(|name| installed.iter().any(|installed| installed == name))
    .unwrap_or("monospace")
    .to_owned()
    .into()
}

/// The built-in color schemes and the ones the user imported.
fn themes(config: &Config) -> HashMap<(String, ColorSchemeKind), Colors> {
    let mut themes = terminal_themes();
    for kind in [ColorSchemeKind::Dark, ColorSchemeKind::Light] {
        for (name, id) in config.color_scheme_names(kind) {
            if let Some(scheme) = config.color_schemes(kind).get(&id) {
                themes.insert((name, kind), Colors::from(scheme));
            }
        }
    }
    themes
}

impl Terminals {
    /// Takes on settings that changed while the window was open.
    pub(crate) fn apply_config(
        &mut self,
        config: Config,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if config == self.config {
            return;
        }
        self.themes = themes(&config);
        self.keys = KeyMap::new(&config.shortcuts_custom);
        self.font_family = pick_font(&config.font_name, window);
        window.set_background_appearance(if config.opacity < 100 {
            WindowBackgroundAppearance::Transparent
        } else {
            WindowBackgroundAppearance::Opaque
        });
        crate::follow_theme(config.app_theme, cx);
        self.config = config;
        cx.notify();
    }

    pub fn new(
        config: Config,
        startup: tty::Options,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let menu = cx.new(|_| MenuState::default());
        let context = cx.new(|_| MenuState::default());
        cx.observe(&menu, |_, _, cx| cx.notify()).detach();
        cx.observe(&context, |_, _, cx| cx.notify()).detach();
        cx.observe_global::<CosmicTheme>(|_, cx| cx.notify())
            .detach();
        cx.observe_window_activation(window, |_, _, cx| cx.notify())
            .detach();

        let (events, mut incoming) = mpsc::unbounded();
        cx.spawn_in(window, async move |this, cx| {
            while let Some((id, event)) = incoming.next().await {
                let handled = this.update_in(cx, |this, window, cx| {
                    this.on_event(id, event, window, cx);
                });
                if handled.is_err() {
                    break;
                }
            }
        })
        .detach();

        if let Some((watcher, mut changes)) = Config::watch() {
            cx.spawn_in(window, async move |this, cx| {
                // The settings are watched for as long as the watcher lives.
                let _watcher = watcher;
                while changes.next().await.is_some() {
                    let reloaded = this.update_in(cx, |this, window, cx| {
                        this.apply_config(Config::load(), window, cx);
                    });
                    if reloaded.is_err() {
                        break;
                    }
                }
            })
            .detach();
        }

        let mut this = Self {
            keys: KeyMap::new(&config.shortcuts_custom),
            themes: themes(&config),
            tabs: HashMap::new(),
            panes: HashMap::from([(
                0,
                Pane {
                    tabs: Vec::new(),
                    active: 0,
                },
            )]),
            tree: Tree::Pane(0),
            focused: 0,
            maximized: false,
            zoom: 0,
            font_family: pick_font(&config.font_name, window),
            layouts: HashMap::new(),
            focus: cx.focus_handle(),
            preedit: String::new(),
            next_id: 1,
            events,
            told: None,
            drag: None,
            pointer: None,
            control: false,
            menu_link: None,
            scrolled: Default::default(),
            find: None,
            panel: None,
            fixed_width: Vec::new(),
            profile_editor: None,
            shortcuts: ShortcutsPage::default(),
            passwords: Passwords::default(),
            scheme_errors: Vec::new(),
            renaming: None,
            menu,
            context,
            error: None,
            config,
        };
        let profile = this.config.default_profile;
        this.open_tab(profile, startup, cx);
        window.focus(&this.focus, cx);
        this
    }

    pub(crate) fn active_in(&self, pane: u64) -> Option<u64> {
        let pane = self.panes.get(&pane)?;
        pane.tabs.get(pane.active).copied()
    }

    fn current(&self) -> Option<&Tab> {
        self.tabs.get(&self.active_in(self.focused)?)
    }

    fn current_mut(&mut self) -> Option<&mut Tab> {
        let id = self.active_in(self.focused)?;
        self.tabs.get_mut(&id)
    }

    fn new_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    /// The colors of the tab `id`, in the theme's lightness.
    pub(crate) fn scheme(&self, id: u64, cx: &App) -> Colors {
        let (kind, builtin) = if CosmicTheme::get(cx).is_dark {
            (ColorSchemeKind::Dark, COSMIC_THEME_DARK)
        } else {
            (ColorSchemeKind::Light, COSMIC_THEME_LIGHT)
        };
        let profile = self.tabs.get(&id).and_then(|tab| tab.profile);
        let name = self.config.syntax_theme(kind, profile);
        *self
            .themes
            .get(&name)
            .unwrap_or_else(|| &self.themes[&(builtin.to_owned(), kind)])
    }

    /// Where a new shell starts, with the profile's settings filling the gaps.
    fn options(&self, profile: Option<ProfileId>, mut options: tty::Options) -> tty::Options {
        if options.working_directory.is_none() && self.config.tab_new_inherit_working_directory {
            options.working_directory = self
                .current()
                .and_then(|tab| tab.terminal.working_directory());
        }
        let Some(profile) = profile.and_then(|id| self.config.profiles.get(&id)) else {
            return options;
        };
        if options.shell.is_none()
            && let Some(mut words) = shlex::split(&profile.command)
            && !words.is_empty()
        {
            let program = words.remove(0);
            options.shell = Some(tty::Shell::new(program, words));
        }
        if options.working_directory.is_none() && !profile.working_directory.is_empty() {
            options.working_directory = Some(profile.working_directory.clone().into());
        }
        options.drain_on_exit |= profile.drain_on_exit;
        options
    }

    /// Opens a shell in a new tab of the focused pane.
    fn open_tab(
        &mut self,
        profile: Option<ProfileId>,
        start: tty::Options,
        cx: &mut Context<Self>,
    ) {
        let options = self.options(profile, start);
        let id = self.new_id();
        let terminal = match Terminal::new(id, self.events.clone(), &options) {
            Ok(terminal) => terminal,
            Err(error) => {
                log::error!("cannot start the shell: {error}");
                self.error = Some(error.to_string().into());
                cx.notify();
                return;
            }
        };
        let title_override: Option<SharedString> = profile
            .and_then(|id| self.config.profiles.get(&id))
            .filter(|profile| !profile.tab_title.is_empty())
            .map(|profile| profile.tab_title.clone().into());
        let title = title_override
            .clone()
            .unwrap_or_else(|| text("new-terminal"));
        self.tabs.insert(
            id,
            Tab {
                terminal,
                title,
                title_override,
                profile,
            },
        );
        if let Some(pane) = self.panes.get_mut(&self.focused) {
            pane.tabs.push(id);
            pane.active = pane.tabs.len() - 1;
        }
        self.error = None;
        cx.notify();
    }

    /// Closes a tab, then the pane it leaves empty, then the window.
    fn close_tab(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.tabs.remove(&id);
        let Some((&pane_id, pane)) = self
            .panes
            .iter_mut()
            .find(|(_, pane)| pane.tabs.contains(&id))
        else {
            return;
        };
        let at = pane.tabs.iter().position(|tab| *tab == id).unwrap_or(0);
        pane.tabs.remove(at);
        if at < pane.active || pane.active >= pane.tabs.len() {
            pane.active = pane.active.saturating_sub(1);
        }
        if pane.tabs.is_empty() {
            if self.panes.len() == 1 {
                window.remove_window();
                return;
            }
            self.panes.remove(&pane_id);
            self.layouts.remove(&pane_id);
            self.tree.remove(pane_id);
            self.maximized = false;
            if self.focused == pane_id {
                self.focused = self.tree.panes()[0];
            }
        }
        cx.notify();
    }

    fn split(&mut self, side_by_side: bool, cx: &mut Context<Self>) {
        // Read where the current shell is before the focus moves to the new pane.
        let mut start = tty::Options::default();
        if self.config.tab_new_inherit_working_directory {
            start.working_directory = self
                .current()
                .and_then(|tab| tab.terminal.working_directory());
        }
        let profile = self.current().and_then(|tab| tab.profile);
        let pane = self.new_id();
        let old = self.focused;
        self.panes.insert(
            pane,
            Pane {
                tabs: Vec::new(),
                active: 0,
            },
        );
        self.tree.split(old, pane, side_by_side);
        self.focused = pane;
        self.maximized = false;
        self.open_tab(profile, start, cx);
        // The shell did not start, so there is nothing to show in a new pane.
        if self.active_in(pane).is_none() {
            self.panes.remove(&pane);
            self.tree.remove(pane);
            self.focused = old;
        }
    }

    fn focus_pane(&mut self, toward: Toward, cx: &mut Context<Self>) {
        if let Some(pane) = self.tree.neighbor(self.focused, toward) {
            self.focused = pane;
            cx.notify();
        }
    }

    fn select_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(pane) = self.panes.get_mut(&self.focused)
            && index < pane.tabs.len()
        {
            pane.active = index;
            cx.notify();
        }
    }

    /// Moves to, or with `carry` moves, the tab `step` places along.
    fn reorder_tab(&mut self, dragged: &DraggedTab, onto: u64, at: u64, cx: &mut Context<Self>) {
        let Some(pane) = self.panes.get_mut(&onto) else {
            return;
        };
        let place = |id| pane.tabs.iter().position(|tab| *tab == id);
        let (Some(from), Some(to)) = (place(dragged.id), place(at)) else {
            return;
        };
        let shown = pane.tabs.get(pane.active).copied();
        move_item(&mut pane.tabs, from, to);
        if let Some(active) = pane.tabs.iter().position(|tab| Some(*tab) == shown) {
            pane.active = active;
        }
        cx.notify();
    }

    fn step_tab(&mut self, step: isize, carry: bool, cx: &mut Context<Self>) {
        let Some(pane) = self.panes.get_mut(&self.focused) else {
            return;
        };
        if pane.tabs.len() < 2 {
            return;
        }
        let next = (pane.active as isize + step).rem_euclid(pane.tabs.len() as isize) as usize;
        if carry {
            pane.tabs.swap(pane.active, next);
        }
        pane.active = next;
        cx.notify();
    }

    fn new_window(&mut self) {
        let directory = self
            .current()
            .filter(|_| self.config.tab_new_inherit_working_directory)
            .and_then(|tab| tab.terminal.working_directory());
        let spawned = std::env::current_exe().and_then(|program| {
            let mut command = std::process::Command::new(program);
            if let Some(directory) = directory {
                command.arg("--working-directory").arg(directory);
            }
            command.stdin(Stdio::null()).spawn()
        });
        match spawned {
            // Collect it when it ends, so it does not linger as a zombie.
            Ok(mut child) => {
                std::thread::spawn(move || child.wait());
            }
            Err(error) => log::error!("cannot open a new window: {error}"),
        }
    }

    fn copy(&mut self, cx: &mut Context<Self>) -> bool {
        let selected = self.current().and_then(|tab| tab.terminal.selected_text());
        let copied = selected.is_some();
        if let Some(selected) = selected {
            cx.write_clipboard(ClipboardKind::Standard, ClipboardItem::new_string(selected));
        }
        copied
    }

    fn paste(&mut self, kind: ClipboardKind, cx: &mut Context<Self>) {
        let Some(item) = cx.read_clipboard(kind) else {
            return;
        };
        if let Some(value) = item.text()
            && let Some(tab) = self.current()
        {
            tab.terminal.paste(&value);
            cx.notify();
        }
    }

    fn run(&mut self, action: KeyBindAction, window: &mut Window, cx: &mut Context<Self>) {
        use KeyBindAction as A;
        match action {
            A::Copy | A::CopyOrSigint => {
                self.copy(cx);
            }
            A::Paste => self.paste(ClipboardKind::Standard, cx),
            A::PastePrimary => self.paste(ClipboardKind::Primary, cx),
            A::SelectAll => {
                if let Some(tab) = self.current() {
                    tab.terminal.select_all();
                }
            }
            A::ClearScrollback => {
                if let Some(tab) = self.current() {
                    tab.terminal.clear_scrollback();
                }
            }
            A::Find => self.open_find(window, cx),
            A::TabNew => {
                let profile = self.config.default_profile;
                self.open_tab(profile, tty::Options::default(), cx);
            }
            A::TabClose => {
                if let Some(id) = self.active_in(self.focused) {
                    self.close_tab(id, window, cx);
                }
            }
            A::TabNext => self.step_tab(1, false, cx),
            A::TabPrev => self.step_tab(-1, false, cx),
            A::TabMoveRight => self.step_tab(1, true, cx),
            A::TabMoveLeft => self.step_tab(-1, true, cx),
            A::TabActivate0 => self.select_tab(0, cx),
            A::TabActivate1 => self.select_tab(1, cx),
            A::TabActivate2 => self.select_tab(2, cx),
            A::TabActivate3 => self.select_tab(3, cx),
            A::TabActivate4 => self.select_tab(4, cx),
            A::TabActivate5 => self.select_tab(5, cx),
            A::TabActivate6 => self.select_tab(6, cx),
            A::TabActivate7 => self.select_tab(7, cx),
            // The ninth shortcut means the last tab.
            A::TabActivate8 => {
                let last = self.panes.get(&self.focused).map_or(0, |p| p.tabs.len());
                self.select_tab(last.saturating_sub(1), cx);
            }
            A::PaneSplitHorizontal => self.split(false, cx),
            A::PaneSplitVertical => self.split(true, cx),
            A::PaneToggleMaximized => self.maximized = !self.maximized && self.panes.len() > 1,
            A::PaneFocusLeft => self.focus_pane(Toward::Left, cx),
            A::PaneFocusRight => self.focus_pane(Toward::Right, cx),
            A::PaneFocusUp => self.focus_pane(Toward::Up, cx),
            A::PaneFocusDown => self.focus_pane(Toward::Down, cx),
            A::ToggleFullscreen => window.toggle_fullscreen(),
            A::WindowClose => window.remove_window(),
            A::WindowNew => self.new_window(),
            A::ZoomIn => self.zoom = self.zoom.saturating_add(1).min(40),
            A::ZoomOut => self.zoom = self.zoom.saturating_sub(1).max(-12),
            A::ZoomReset => self.zoom = 0,
            A::Settings => self.toggle_panel(Panel::Settings, window, cx),
            A::PasswordManager => self.toggle_panel(Panel::Passwords, window, cx),
            A::Disable => {}
        }
        cx.notify();
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        if self.capture_key(keystroke, window, cx) {
            cx.stop_propagation();
            return;
        }
        // Escape puts an open menu away, and the shell does not hear of it.
        if keystroke.key == "escape" {
            let menus = [self.menu.clone(), self.context.clone()];
            if let Some(open) = menus.into_iter().find(|menu| menu.read(cx).is_open()) {
                open.update(cx, |menu, cx| menu.close(cx));
                cx.stop_propagation();
                return;
            }
        }
        if let Some(action) = self.keys.action(keystroke) {
            // With nothing selected, "copy or interrupt" interrupts.
            if action != KeyBindAction::CopyOrSigint || self.copy(cx) {
                if action == KeyBindAction::CopyOrSigint {
                    if let Some(tab) = self.current() {
                        tab.terminal.clear_selection();
                    }
                    cx.notify();
                } else {
                    self.run(action, window, cx);
                }
                cx.stop_propagation();
                return;
            }
        }
        let Some(tab) = self.current() else {
            return;
        };
        let held = keystroke.modifiers;
        if held.shift && !held.control && !held.alt {
            let scroll = match keystroke.key.as_str() {
                "pageup" => Some(Scroll::PageUp),
                "pagedown" => Some(Scroll::PageDown),
                "home" => Some(Scroll::Top),
                "end" => Some(Scroll::Bottom),
                _ => None,
            };
            if let Some(scroll) = scroll {
                tab.terminal.scroll(scroll);
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }
        // Escape first puts a selection away.
        if keystroke.key == "escape" && tab.terminal.clear_selection() {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let app_cursor = tab.terminal.mode().contains(TermMode::APP_CURSOR);
        if let Some(bytes) = input::key_bytes(keystroke, app_cursor) {
            tab.terminal.type_bytes(bytes);
            cx.stop_propagation();
            cx.notify();
        }
    }

    pub(crate) fn type_text(&mut self, typed: &str, cx: &mut Context<Self>) {
        if typed.is_empty() {
            return;
        }
        if let Some(tab) = self.current() {
            tab.terminal.type_bytes(typed.as_bytes().to_vec());
            cx.notify();
        }
    }

    fn on_event(&mut self, id: u64, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(&id) else {
            return;
        };
        match event {
            Event::Wakeup | Event::MouseCursorDirty => cx.notify(),
            Event::Title(title) => {
                if tab.title_override.is_none() {
                    tab.title = title.into();
                    cx.notify();
                }
            }
            Event::ResetTitle => {
                tab.title = tab
                    .title_override
                    .clone()
                    .unwrap_or_else(|| text("new-terminal"));
                cx.notify();
            }
            Event::PtyWrite(reply) => tab.terminal.send(reply.into_bytes()),
            Event::TextAreaSizeRequest(format) => {
                let reply = format(tab.terminal.size().into());
                tab.terminal.send(reply.into_bytes());
            }
            Event::ColorRequest(index, format) => {
                let scheme = self.scheme(id, cx);
                let (foreground, background) = Self::theme_colors(cx);
                let palette = Palette {
                    scheme: &scheme,
                    foreground,
                    background,
                };
                if let Some(tab) = self.tabs.get(&id) {
                    let color = palette.get(tab.terminal.term.lock().colors(), index);
                    tab.terminal.send(format(color).into_bytes());
                }
            }
            // A program may set the clipboard. It may not read it: alacritty
            // only asks for a read when configured to, and this does not.
            Event::ClipboardStore(kind, data) => {
                let kind = match kind {
                    ClipboardType::Clipboard => ClipboardKind::Standard,
                    ClipboardType::Selection => ClipboardKind::Primary,
                };
                cx.write_clipboard(kind, ClipboardItem::new_string(data));
            }
            Event::Exit => self.close_tab(id, window, cx),
            Event::ClipboardLoad(..)
            | Event::Bell
            | Event::CursorBlinkingChange
            | Event::ChildExit(_) => {}
        }
    }

    fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.is_none() {
            let input =
                cx.new(|cx| TextInput::new(text("find-placeholder"), cx).keep_text_on_escape());
            let submitted = cx.subscribe(&input, |this, _, event, cx| {
                if matches!(event, TextInputEvent::Submitted) {
                    this.find_in_current(true, cx);
                }
            });
            self.find = Some(Find {
                input,
                failed: false,
                _submitted: submitted,
            });
        }
        if let Some(find) = &self.find {
            let focus = find.input.focus_handle(cx);
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn find_in_current(&mut self, forwards: bool, cx: &mut Context<Self>) {
        let Some(pattern) = self
            .find
            .as_ref()
            .map(|find| find.input.read(cx).text().to_owned())
            .filter(|pattern| !pattern.is_empty())
        else {
            return;
        };
        let found = self
            .current_mut()
            .is_some_and(|tab| tab.terminal.find(&pattern, forwards));
        if let Some(find) = &mut self.find {
            find.failed = !found;
        }
        cx.notify();
    }

    /// Tells the mouse's doings to the program in `pane`.
    fn report(
        &self,
        pane: u64,
        kind: MouseKind,
        button: Button,
        held: gpui::Modifiers,
        column: usize,
        row: usize,
    ) {
        let Some(tab) = self.active_in(pane).and_then(|id| self.tabs.get(&id)) else {
            return;
        };
        let mode = tab.terminal.mode();
        let encoding = if mode.contains(TermMode::SGR_MOUSE) {
            MouseEncoding::Sgr
        } else if mode.contains(TermMode::UTF8_MOUSE) {
            MouseEncoding::Utf8
        } else {
            MouseEncoding::Normal
        };
        let size = tab.terminal.size();
        let column = column.min(size.columns - 1);
        let row = row.min(size.lines - 1);
        if let Some(bytes) = input::mouse_bytes(encoding, kind, button, held, column, row) {
            tab.terminal.send(bytes);
        }
    }

    fn pointer_down(
        &mut self,
        pane: u64,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focused = pane;
        window.focus(&self.focus, cx);
        cx.notify();
        let Some(layout) = self.layouts.get(&pane).copied() else {
            return;
        };
        let (column, row, side) = layout.cell_at(event.position);
        let held = event.modifiers;

        if event.button == MouseButton::Left
            && event.position.x >= layout.bounds.right() - px(SCROLLBAR)
        {
            self.drag = Some(Drag::Scrollbar(pane));
            self.scroll_to(pane, event.position.y);
            return;
        }
        let button = match event.button {
            MouseButton::Left => Button::Left,
            MouseButton::Middle => Button::Middle,
            MouseButton::Right => Button::Right,
            _ => return,
        };
        // Shift keeps the mouse for this window when a program has asked for it.
        if self.mode_of(pane).intersects(TermMode::MOUSE_MODE) && !held.shift {
            self.report(pane, MouseKind::Press, button, held, column, row);
            self.drag = Some(Drag::Report(pane, button));
            return;
        }
        match button {
            Button::Right => {
                self.menu_link = self.current_mut().and_then(|tab| {
                    let point = tab.terminal.point(column, row);
                    tab.terminal.link_at(point)
                });
                self.context
                    .update(cx, |menu, cx| menu.open_at(event.position, window, cx));
            }
            Button::Middle => self.paste(ClipboardKind::Primary, cx),
            _ => {
                let Some(tab) = self.current_mut() else {
                    return;
                };
                let point = tab.terminal.point(column, row);
                if held.control
                    && let Some(link) = tab.terminal.link_at(point)
                {
                    cx.open_url(&link);
                    return;
                }
                if held.shift {
                    tab.terminal.extend_selection(point, side);
                } else {
                    let kind = match event.click_count {
                        1 => SelectionType::Simple,
                        2 => SelectionType::Semantic,
                        _ => SelectionType::Lines,
                    };
                    tab.terminal.start_selection(kind, point, side);
                }
                self.drag = Some(Drag::Select(pane));
            }
        }
    }

    fn scroll_to(&self, pane: u64, y: gpui::Pixels) {
        if let Some(layout) = self.layouts.get(&pane)
            && let Some(tab) = self.active_in(pane).and_then(|id| self.tabs.get(&id))
        {
            let ratio = (y - layout.bounds.origin.y) / layout.bounds.size.height;
            tab.terminal.scroll_to(ratio);
        }
    }

    fn pointer_moved(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let held = event.modifiers.control;
        // Only Ctrl shows anything under the pointer, so only then redraw.
        if held || self.control {
            cx.notify();
        }
        self.pointer = Some(event.position);
        self.control = held;
        let Some(drag) = self.drag else {
            return;
        };
        if event.pressed_button.is_none() {
            self.drag = None;
            return;
        }
        match drag {
            Drag::Scrollbar(pane) => self.scroll_to(pane, event.position.y),
            Drag::Report(pane, button) => {
                let wanted = TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION;
                if let Some(layout) = self.layouts.get(&pane)
                    && self.mode_of(pane).intersects(wanted)
                {
                    let (column, row, _) = layout.cell_at(event.position);
                    self.report(pane, MouseKind::Drag, button, event.modifiers, column, row);
                }
            }
            Drag::Select(pane) => {
                if let Some(layout) = self.layouts.get(&pane).copied()
                    && let Some(tab) = self.active_in(pane).and_then(|id| self.tabs.get(&id))
                {
                    // Dragging past an edge brings more of the history along.
                    if event.position.y < layout.bounds.top() {
                        tab.terminal.scroll(Scroll::Delta(1));
                    } else if event.position.y > layout.bounds.bottom() {
                        tab.terminal.scroll(Scroll::Delta(-1));
                    }
                    let (column, row, side) = layout.cell_at(event.position);
                    let point = tab.terminal.point(column, row);
                    tab.terminal.extend_selection(point, side);
                }
            }
        }
        cx.notify();
    }

    fn pointer_up(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        match self.drag.take() {
            Some(Drag::Report(pane, button)) => {
                if let Some(layout) = self.layouts.get(&pane) {
                    let (column, row, _) = layout.cell_at(event.position);
                    let held = event.modifiers;
                    self.report(pane, MouseKind::Release, button, held, column, row);
                }
            }
            // What is selected can be pasted with the middle button.
            Some(Drag::Select(pane)) => {
                if let Some(selected) = self
                    .active_in(pane)
                    .and_then(|id| self.tabs.get(&id))
                    .and_then(|tab| tab.terminal.selected_text())
                {
                    cx.write_clipboard(ClipboardKind::Primary, ClipboardItem::new_string(selected));
                }
            }
            _ => {}
        }
    }

    fn wheel(&mut self, pane: u64, event: &ScrollEvent, cx: &mut Context<Self>) {
        let Some(layout) = self.layouts.get(&pane).copied() else {
            return;
        };
        let delta = event
            .delta
            .pixel_delta(layout.cell.height, layout.bounds.size);
        // Keep what does not add up to a whole cell for the next event.
        self.scrolled.x += delta.x / layout.cell.width;
        self.scrolled.y += delta.y / layout.cell.height;
        let columns = self.scrolled.x.trunc() as i32;
        let lines = self.scrolled.y.trunc() as i32;
        self.scrolled.x -= columns as f32;
        self.scrolled.y -= lines as f32;
        let mode = self.mode_of(pane);
        let count = lines.unsigned_abs();
        if mode.intersects(TermMode::MOUSE_MODE) && !event.modifiers.shift {
            let (column, row, _) = layout.cell_at(event.position);
            let held = event.modifiers;
            for (turned, ahead, behind) in [
                (lines, Button::WheelUp, Button::WheelDown),
                (columns, Button::WheelLeft, Button::WheelRight),
            ] {
                let button = if turned > 0 { ahead } else { behind };
                for _ in 0..turned.unsigned_abs() {
                    self.report(pane, MouseKind::Press, button, held, column, row);
                }
            }
        } else if lines == 0 {
            return;
        } else if let Some(tab) = self.active_in(pane).and_then(|id| self.tabs.get(&id)) {
            // Full-screen programs have no history, so give them arrow keys.
            if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
                let arrow: &[u8] = match (lines > 0, mode.contains(TermMode::APP_CURSOR)) {
                    (true, true) => b"\x1bOA",
                    (true, false) => b"\x1b[A",
                    (false, true) => b"\x1bOB",
                    (false, false) => b"\x1b[B",
                };
                tab.terminal.send(arrow.repeat(count as usize));
            } else {
                tab.terminal.scroll(Scroll::Delta(lines));
            }
        }
        cx.notify();
    }

    /// Lets the program know when its terminal gains or loses the keyboard.
    fn report_focus(&mut self, window: &Window) {
        let now = window
            .is_window_active()
            .then(|| self.active_in(self.focused))
            .flatten();
        if now == self.told {
            return;
        }
        for (id, bytes) in [(self.told, b"\x1b[O"), (now, b"\x1b[I")] {
            if let Some(tab) = id.and_then(|id| self.tabs.get(&id))
                && tab.terminal.mode().contains(TermMode::FOCUS_IN_OUT)
            {
                tab.terminal.send(&bytes[..]);
            }
        }
        self.told = now;
    }

    fn edit_entries() -> Vec<MenuEntry> {
        use KeyBindAction as A;
        vec![
            MenuEntry::new(label("copy"), Run(A::Copy)),
            MenuEntry::new(label("paste"), Run(A::Paste)),
            MenuEntry::new(label("select-all"), Run(A::SelectAll)),
        ]
    }

    fn context_entries(&self) -> Vec<MenuEntry> {
        use KeyBindAction as A;
        let mut entries = Vec::new();
        if self.menu_link.is_some() {
            entries.extend([
                MenuEntry::new(label("open-link"), OpenLink),
                MenuEntry::new(label("copy-link"), CopyLink),
                MenuEntry::Divider,
            ]);
        }
        entries.extend(Self::edit_entries());
        entries.extend([
            MenuEntry::Divider,
            MenuEntry::new(label("split-horizontal"), Run(A::PaneSplitHorizontal)),
            MenuEntry::new(label("split-vertical"), Run(A::PaneSplitVertical)),
            MenuEntry::new(label("new-tab"), Run(A::TabNew)),
            MenuEntry::new(label("close-tab"), Run(A::TabClose)),
            MenuEntry::Divider,
            MenuEntry::new(label("menu-settings"), Run(A::Settings)),
        ]);
        entries
    }

    fn menus(&self) -> Vec<(SharedString, Vec<MenuEntry>)> {
        use KeyBindAction as A;
        let mut file = vec![
            MenuEntry::new(label("new-tab"), Run(A::TabNew)),
            MenuEntry::new(label("new-window"), Run(A::WindowNew)),
        ];
        let profiles = self.config.profile_names();
        if !profiles.is_empty() {
            file.push(MenuEntry::Divider);
            file.extend(
                profiles
                    .into_iter()
                    .map(|(name, id)| MenuEntry::new(name, OpenProfile(id.0))),
            );
        }
        file.extend([
            MenuEntry::Divider,
            MenuEntry::new(label("close-tab"), Run(A::TabClose)),
            MenuEntry::new(label("quit"), Run(A::WindowClose)),
        ]);
        let mut edit = Self::edit_entries();
        edit.extend([
            MenuEntry::Divider,
            MenuEntry::new(label("find"), Run(A::Find)),
            MenuEntry::new(label("clear-scrollback"), Run(A::ClearScrollback)),
        ]);
        let view = vec![
            MenuEntry::new(label("zoom-in"), Run(A::ZoomIn)),
            MenuEntry::new(label("zoom-reset"), Run(A::ZoomReset)),
            MenuEntry::new(label("zoom-out"), Run(A::ZoomOut)),
            MenuEntry::Divider,
            MenuEntry::new(label("next-tab"), Run(A::TabNext)),
            MenuEntry::new(label("previous-tab"), Run(A::TabPrev)),
            MenuEntry::Divider,
            MenuEntry::new(label("split-horizontal"), Run(A::PaneSplitHorizontal)),
            MenuEntry::new(label("split-vertical"), Run(A::PaneSplitVertical)),
            MenuEntry::new(label("pane-toggle-maximize"), Run(A::PaneToggleMaximized))
                .checked(self.maximized),
            MenuEntry::Divider,
            MenuEntry::new(label("menu-settings"), Run(A::Settings)),
            MenuEntry::new(label("menu-password-manager"), Run(A::PasswordManager)),
            MenuEntry::new(label("menu-keyboard-shortcuts"), ShowShortcuts),
            MenuEntry::new(label("menu-about"), ShowAbout),
        ];
        vec![
            (label("file"), file),
            (label("edit"), edit),
            (label("view"), view),
        ]
    }

    fn tab_bar(&self, pane: u64, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tabs = &self.panes.get(&pane)?.tabs;
        if tabs.len() < 2 {
            return None;
        }
        let theme = CosmicTheme::get(cx);
        let lit = rgba(theme.background(false).component.hover);
        let active = self.active_in(pane);
        let bar = div()
            .flex()
            .flex_none()
            .gap(px(4.0))
            .px(px(4.0))
            .py(px(2.0));
        Some(
            bar.children(tabs.clone().into_iter().enumerate().map(|(index, id)| {
                let title = self
                    .tabs
                    .get(&id)
                    .map(|tab| tab.title.clone())
                    .unwrap_or_default();
                div()
                    .id(("tab", id))
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .max_w(px(220.0))
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .px(px(10.0))
                    .py(px(2.0))
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .when(active == Some(id), |tab| tab.bg(lit))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.focused = pane;
                        this.select_tab(index, cx);
                        window.focus(&this.focus, cx);
                    }))
                    .on_drag(
                        DraggedTab {
                            pane,
                            id,
                            title: title.clone(),
                        },
                        |tab, _, _, cx| cx.new(|_| tab.clone()),
                    )
                    .drag_over::<DraggedTab>(move |style, dragged, _, _| {
                        // A tab stays in its own pane.
                        if dragged.pane == pane {
                            style.bg(lit)
                        } else {
                            style
                        }
                    })
                    .on_drop(cx.listener(move |this, dragged: &DraggedTab, _, cx| {
                        this.reorder_tab(dragged, pane, id, cx);
                    }))
                    .child(div().truncate().child(title))
                    .child(div().id(("close-tab", id)).child("×").on_click(cx.listener(
                        move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.close_tab(id, window, cx);
                        },
                    )))
            }))
            .into_any_element(),
        )
    }

    fn pane(&self, pane: u64, cx: &mut Context<Self>) -> AnyElement {
        let theme = CosmicTheme::get(cx);
        let split = self.panes.len() > 1 && !self.maximized;
        let border = if pane == self.focused {
            rgba(theme.accent.base)
        } else {
            rgba(theme.background(false).divider)
        };
        let area = div()
            .id(("pane", pane))
            .flex_1()
            .min_w_0()
            .min_h_0()
            .cursor_text()
            .on_any_mouse_down(cx.listener(move |this, event, window, cx| {
                this.pointer_down(pane, event, window, cx);
            }))
            .on_scroll(cx.listener(move |this, event, _, cx| this.wheel(pane, event, cx)))
            .on_drop(cx.listener(move |this, files: &ExternalPaths, window, cx| {
                this.focused = pane;
                if let Some(text) = dropped_text(files.paths())
                    && let Some(tab) = this.current()
                {
                    tab.terminal.paste(&text);
                }
                window.focus(&this.focus, cx);
                cx.notify();
            }))
            .when(self.config.focus_follow_mouse, |area| {
                area.on_hover(cx.listener(move |this, hovered, _, cx| {
                    if *hovered {
                        this.focused = pane;
                        cx.notify();
                    }
                }))
            })
            .child(self.grid(pane, cx));
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .when(split && self.config.show_pane_borders, |pane| {
                pane.border_1().border_color(border)
            })
            .children(self.tab_bar(pane, cx))
            .child(area)
            .into_any_element()
    }

    fn layout_of(&self, tree: &Tree, path: &[bool], cx: &mut Context<Self>) -> AnyElement {
        match tree {
            Tree::Pane(pane) => self.pane(*pane, cx),
            Tree::Split {
                side_by_side,
                ratio,
                first,
                second,
            } => {
                let side_by_side = *side_by_side;
                // Splits are told apart by the way to them from the top.
                let number = path
                    .iter()
                    .fold(1u64, |n, &second| n * 2 + u64::from(second));
                let half = |tree: &Tree, share: f32, second: bool, cx: &mut Context<Self>| {
                    let mut down = path.to_vec();
                    down.push(second);
                    div()
                        .flex()
                        .flex_col()
                        .flex_basis(relative(share))
                        .flex_shrink(1.0)
                        .min_w_0()
                        .min_h_0()
                        .child(self.layout_of(tree, &down, cx))
                };
                let divider = div()
                    .id(("divider", number))
                    .flex_none()
                    .map(|divider| {
                        if side_by_side {
                            divider.w(px(DIVIDER)).cursor_col_resize()
                        } else {
                            divider.h(px(DIVIDER)).cursor_row_resize()
                        }
                    })
                    .on_drag(DraggedDivider(path.to_vec()), |_, _, _, cx| {
                        cx.new(|_| Empty)
                    });
                let first = half(first, *ratio, false, cx);
                let second = half(second, 1.0 - *ratio, true, cx);
                let dragged = path.to_vec();
                div()
                    .flex()
                    .when(!side_by_side, |split| split.flex_col())
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .on_drag_move(cx.listener(
                        move |this, event: &DragMoveEvent<DraggedDivider>, _, cx| {
                            if event.drag(cx).0 != dragged {
                                return;
                            }
                            let at = event.event.position - event.bounds.origin;
                            let size = event.bounds.size;
                            let share = if side_by_side {
                                at.x / size.width
                            } else {
                                at.y / size.height
                            };
                            this.tree.resize(&dragged, share);
                            cx.notify();
                        },
                    ))
                    .child(first)
                    .child(divider)
                    .child(second)
                    .into_any_element()
            }
        }
    }

    fn find_bar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let find = self.find.as_ref()?;
        let border = if find.failed {
            rgba(CosmicTheme::get(cx).destructive.base)
        } else {
            gpui::transparent_black().into()
        };
        // The buttons come after the field when Tab is pressed.
        let button =
            |id: &'static str, label: SharedString| PushButton::new(id, label).tab_index(1);
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.0))
                .p(px(6.0))
                .key_context(FIND)
                .on_action(cx.listener(|this, _: &CloseFind, window, cx| {
                    this.close_find(window, cx);
                }))
                .on_action(cx.listener(|this, _: &FindNext, _, cx| {
                    this.find_in_current(true, cx);
                }))
                .on_action(cx.listener(|this, _: &FindPrevious, _, cx| {
                    this.find_in_current(false, cx);
                }))
                .child(
                    div()
                        .flex_1()
                        .rounded(px(18.0))
                        .border_1()
                        .border_color(border)
                        .child(find.input.clone()),
                )
                .child(
                    button("find-previous", text("find-previous"))
                        .on_click(cx.listener(|this, _, _, cx| this.find_in_current(false, cx))),
                )
                .child(
                    button("find-next", text("find-next"))
                        .on_click(cx.listener(|this, _, _, cx| this.find_in_current(true, cx))),
                )
                .child(
                    icon_button("close-find", "window-close-symbolic", "×", cx)
                        .tab_index(1)
                        .on_click(cx.listener(|this, _, window, cx| this.close_find(window, cx))),
                ),
        )
    }
}

impl Focusable for Terminals {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Terminals {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.report_focus(window);
        let title = self
            .current()
            .map(|tab| tab.title.clone())
            .unwrap_or_default();
        window.set_window_title(&title);

        let header = self.config.show_headerbar.then(|| {
            let tools = div().flex().gap(px(4.0)).child(
                icon_button("search", "system-search-symbolic", "\u{1f50d}", cx)
                    .on_click(cx.listener(|this, _, window, cx| this.open_find(window, cx))),
            );
            let menus = menu_bar(&self.menu, self.menus(), window, cx);
            header_bar(title.clone(), menus, tools, window, cx)
        });
        let tree = if self.maximized {
            Tree::Pane(self.focused)
        } else {
            self.tree.clone()
        };
        let shells = div()
            .flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            .child(self.layout_of(&tree, &[], cx));
        let error = self
            .error
            .clone()
            .map(|error| div().flex_none().px(px(8.0)).child(error));

        let body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .on_action(cx.listener(|this, run: &Run, window, cx| this.run(run.0, window, cx)))
            .on_action(cx.listener(|this, open: &OpenProfile, _, cx| {
                this.open_tab(Some(ProfileId(open.0)), tty::Options::default(), cx);
            }))
            .on_action(cx.listener(|this, _: &ShowShortcuts, window, cx| {
                this.toggle_panel(Panel::Shortcuts, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ShowAbout, window, cx| {
                this.toggle_panel(Panel::About, window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenLink, _, cx| {
                if let Some(link) = &this.menu_link {
                    cx.open_url(link);
                }
            }))
            .on_action(cx.listener(|this, _: &CopyLink, _, cx| {
                if let Some(link) = this.menu_link.clone() {
                    cx.write_clipboard(ClipboardKind::Standard, ClipboardItem::new_string(link));
                }
            }))
            .on_modifiers_changed(cx.listener(|this, event: &ModifiersChangedEvent, _, cx| {
                this.control = event.modifiers.control;
                cx.notify();
            }))
            .on_mouse_move(cx.listener(|this, event, _, cx| this.pointer_moved(event, cx)))
            .capture_any_mouse_up(cx.listener(|this, event, _, cx| this.pointer_up(event, cx)))
            .children(header)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(shells)
                    .children(self.side_panel(cx)),
            )
            .children(error)
            .children(self.find_bar(cx));

        let mut ground = rgba(CosmicTheme::get(cx).background(false).base);
        ground.a *= self.config.opacity_ratio();
        window_frame(cx)
            .bg(ground)
            .child(body)
            .children(context_menu(
                &self.context,
                self.context_entries(),
                window,
                cx,
            ))
            .children(resize_edges(window))
    }
}
