// SPDX-License-Identifier: GPL-3.0-only

//! One shell: the pseudo-terminal, alacritty's grid for what it prints, and the
//! picture of that grid the window draws. Nothing here knows the toolkit.

use std::{
    borrow::Cow,
    io,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use alacritty_terminal::{
    Term,
    event::{Event, EventListener, Notify, OnResize, WindowSize},
    event_loop::{EventLoop, Msg, Notifier},
    grid::{Dimensions, Scroll},
    index::{Boundary, Column, Direction, Line, Point, Side},
    selection::{Selection, SelectionType},
    sync::FairMutex,
    term::{
        Config, TermMode,
        cell::Flags,
        color::Colors,
        search::{RegexIter, RegexSearch},
        viewport_to_point,
    },
    tty,
    vte::ansi::{Color, CursorShape, NamedColor, Rgb},
};
use futures::channel::mpsc::UnboundedSender;

/// Minimum contrast between a fixed cursor color and the cell under it, as in alacritty.
const MIN_CURSOR_CONTRAST: f64 = 1.5;

const URL: &str = "(ipfs:|ipns:|magnet:|mailto:|gemini://|gopher://|https://|http://|news:|file:|git://|ssh:|ftp://)\
                   [^\u{0000}-\u{001F}\u{007F}-\u{009F}<>\"\\s{-}\\^⟨⟩`]+";

/// Carries what the terminal reports, tagged with which terminal it is.
#[derive(Clone)]
pub struct Proxy {
    pub id: u64,
    pub events: UnboundedSender<(u64, Event)>,
    wakeup_pending: Arc<AtomicBool>,
}

impl EventListener for Proxy {
    fn send_event(&self, event: Event) {
        // One wakeup is enough until the window has looked.
        if matches!(event, Event::Wakeup | Event::MouseCursorDirty)
            && self.wakeup_pending.swap(true, Ordering::AcqRel)
        {
            return;
        }
        // It fails only once the window has gone.
        let _ = self.events.unbounded_send((self.id, event));
    }
}

/// The size of the grid, in cells and in the pixels of one cell.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Size {
    pub columns: usize,
    pub lines: usize,
    pub cell_width: u16,
    pub cell_height: u16,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.lines
    }

    fn screen_lines(&self) -> usize {
        self.lines
    }

    fn columns(&self) -> usize {
        self.columns
    }
}

impl From<Size> for WindowSize {
    fn from(size: Size) -> Self {
        Self {
            num_lines: size.lines as u16,
            num_cols: size.columns as u16,
            cell_width: size.cell_width,
            cell_height: size.cell_height,
        }
    }
}

pub struct Terminal {
    pub term: Arc<FairMutex<Term<Proxy>>>,
    notifier: Notifier,
    wakeup_pending: Arc<AtomicBool>,
    shell_pid: u32,
    size: Size,
    url: RegexSearch,
    search: Option<(String, RegexSearch)>,
}

impl Terminal {
    pub fn new(
        id: u64,
        events: UnboundedSender<(u64, Event)>,
        options: &tty::Options,
    ) -> io::Result<Self> {
        let size = Size {
            columns: 80,
            lines: 24,
            cell_width: 8,
            cell_height: 16,
        };
        let wakeup_pending = Arc::new(AtomicBool::new(false));
        let proxy = Proxy {
            id,
            events,
            wakeup_pending: wakeup_pending.clone(),
        };
        let config = Config {
            scrolling_history: 100_000,
            ..Config::default()
        };
        let term = Arc::new(FairMutex::new(Term::new(config, &size, proxy.clone())));
        let pty = tty::new(options, size.into(), 0)?;
        let shell_pid = pty.child().id();
        let event_loop = EventLoop::new(term.clone(), proxy, pty, options.drain_on_exit, false)?;
        let notifier = Notifier(event_loop.channel());
        event_loop.spawn();
        Ok(Self {
            term,
            notifier,
            wakeup_pending,
            shell_pid,
            size,
            url: RegexSearch::new(URL).map_err(|error| io::Error::other(error.to_string()))?,
            search: None,
        })
    }

    pub fn ack_wakeup(&self) {
        self.wakeup_pending.store(false, Ordering::Release);
    }

    pub fn size(&self) -> Size {
        self.size
    }

    pub fn resize(&mut self, size: Size) {
        if size != self.size {
            self.size = size;
            self.notifier.on_resize(size.into());
            self.term.lock().resize(size);
        }
    }

    pub fn mode(&self) -> TermMode {
        *self.term.lock().mode()
    }

    /// Sends bytes to the program.
    pub fn send(&self, input: impl Into<Cow<'static, [u8]>>) {
        self.notifier.notify(input);
    }

    /// Sends what the user typed, and returns to the bottom to see the answer.
    pub fn type_bytes(&self, input: impl Into<Cow<'static, [u8]>>) {
        let mut term = self.term.lock();
        term.selection = None;
        term.scroll_display(Scroll::Bottom);
        drop(term);
        self.send(input);
    }

    pub fn paste(&self, value: &str) {
        if self.mode().contains(TermMode::BRACKETED_PASTE) {
            self.send(&b"\x1b[200~"[..]);
            // An escape in the text could end the bracket early and run the rest.
            self.send(value.replace('\x1b', "").into_bytes());
            self.type_bytes(&b"\x1b[201~"[..]);
        } else {
            // Without brackets a line break is what the Enter key sends.
            self.type_bytes(value.replace("\r\n", "\r").replace('\n', "\r").into_bytes());
        }
    }

    /// The directory the shell is in now.
    pub fn working_directory(&self) -> Option<PathBuf> {
        std::fs::read_link(format!("/proc/{}/cwd", self.shell_pid)).ok()
    }

    pub fn scroll(&self, scroll: Scroll) {
        self.term.lock().scroll_display(scroll);
    }

    /// Scrolls so that the view starts `ratio` of the way down the history.
    pub fn scroll_to(&self, ratio: f32) {
        let mut term = self.term.lock();
        let history = term.grid().history_size();
        let total = history + term.grid().screen_lines();
        let top = (ratio.clamp(0.0, 1.0) * total as f32) as usize;
        let offset = history.saturating_sub(top) as i32;
        let now = term.grid().display_offset() as i32;
        term.scroll_display(Scroll::Delta(offset - now));
    }

    pub fn clear_scrollback(&self) {
        let mut term = self.term.lock();
        term.grid_mut().clear_history();
    }

    /// The cell `column` across and `row` down the view.
    pub fn point(&self, column: usize, row: usize) -> Point {
        let term = self.term.lock();
        let column = column.min(term.columns().saturating_sub(1));
        let row = row.min(term.screen_lines().saturating_sub(1));
        viewport_to_point(
            term.grid().display_offset(),
            Point::new(row, Column(column)),
        )
    }

    pub fn start_selection(&self, kind: SelectionType, point: Point, side: Side) {
        self.term.lock().selection = Some(Selection::new(kind, point, side));
    }

    /// Stretches the selection to `point`, starting one there if there is none.
    pub fn extend_selection(&self, point: Point, side: Side) {
        let mut term = self.term.lock();
        match &mut term.selection {
            Some(selection) => selection.update(point, side),
            None => term.selection = Some(Selection::new(SelectionType::Simple, point, side)),
        }
    }

    pub fn clear_selection(&self) -> bool {
        self.term.lock().selection.take().is_some()
    }

    pub fn selected_text(&self) -> Option<String> {
        self.term
            .lock()
            .selection_to_string()
            .filter(|text| !text.is_empty())
    }

    pub fn select_all(&self) {
        let mut term = self.term.lock();
        let grid = term.grid();
        let start = Point::new(Line(-(grid.history_size() as i32)), Column(0));
        let mut last = grid.bottommost_line();
        while last.0 > 0 && grid[last].is_clear() {
            last.0 -= 1;
        }
        let end = Point::new(last, Column(grid.columns() - 1));
        let mut selection = Selection::new(SelectionType::Lines, start, Side::Left);
        selection.update(end, Side::Right);
        term.selection = Some(selection);
    }

    /// Selects and shows the next match of the pattern. False when the pattern is
    /// not a valid one or matches nothing.
    pub fn find(&mut self, pattern: &str, forwards: bool) -> bool {
        let mut term = self.term.lock();
        if self.search.as_ref().is_none_or(|(last, _)| last != pattern) {
            let Ok(regex) = RegexSearch::new(pattern) else {
                return false;
            };
            self.search = Some((pattern.to_owned(), regex));
            term.selection = None;
        }
        let Some((_, regex)) = &mut self.search else {
            return false;
        };
        let grid = term.grid();
        let selected = term.selection.as_ref().and_then(|s| s.to_range(&term));
        // Start just beyond the last match, or at the far end of the history.
        let origin = match selected {
            Some(range) if forwards => range.end.add(grid, Boundary::None, 1),
            Some(range) => range.start.sub(grid, Boundary::None, 1),
            None if forwards => Point::new(Line(-(grid.history_size() as i32)), Column(0)),
            None => Point::new(grid.bottommost_line(), grid.last_column()),
        };
        let (direction, side) = if forwards {
            (Direction::Right, Side::Left)
        } else {
            (Direction::Left, Side::Right)
        };
        let Some(found) = term.search_next(regex, origin, direction, side, None) else {
            return false;
        };
        term.scroll_to_point(if forwards {
            *found.end()
        } else {
            *found.start()
        });
        let mut selection = Selection::new(SelectionType::Simple, *found.start(), Side::Left);
        selection.update(*found.end(), Side::Right);
        term.selection = Some(selection);
        true
    }

    /// The link under `point`: one the program marked, or an address in the text.
    pub fn link_at(&mut self, point: Point) -> Option<String> {
        let term = self.term.lock();
        link_span(&term, &mut self.url, point).map(|link| link.address)
    }

    /// The rows and columns on screen of the link at the cell (`column`, `row`),
    /// as (row, first column, column after the last).
    pub fn link_cells(&mut self, column: usize, row: usize) -> Vec<(usize, usize, usize)> {
        let point = self.point(column, row);
        let term = self.term.lock();
        link_span(&term, &mut self.url, point).map_or_else(Vec::new, |link| {
            cells_on_screen(
                link.start,
                link.end,
                term.grid().display_offset(),
                term.columns(),
                term.screen_lines(),
            )
        })
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        if let Err(error) = self.notifier.0.send(Msg::Shutdown) {
            log::debug!("the terminal had already stopped: {error}");
        }
    }
}

struct Link {
    address: String,
    start: Point,
    /// The last cell, inclusive.
    end: Point,
}

fn link_span<T>(term: &Term<T>, url: &mut RegexSearch, point: Point) -> Option<Link> {
    if let Some(marked) = term.grid()[point].hyperlink() {
        // The neighbouring cells that carry the same mark.
        let same = |at: Point| term.grid()[at].hyperlink().as_ref() == Some(&marked);
        let first = term.line_search_left(point);
        let last = term.line_search_right(point);
        let (mut start, mut end) = (point, point);
        while start > first && same(start.sub(term, Boundary::Grid, 1)) {
            start = start.sub(term, Boundary::Grid, 1);
        }
        while end < last && same(end.add(term, Boundary::Grid, 1)) {
            end = end.add(term, Boundary::Grid, 1);
        }
        return Some(Link {
            address: marked.uri().to_owned(),
            start,
            end,
        });
    }
    let start = term.line_search_left(point);
    let end = term.line_search_right(point);
    let found = RegexIter::new(start, end, Direction::Right, term, url)
        .find(|found| found.contains(&point))?;
    let text = term.bounds_to_string(*found.start(), *found.end());
    let address = trim_url(&text);
    // The dropped punctuation is all one cell wide.
    let dropped = text.chars().count() - address.chars().count();
    Some(Link {
        address: address.to_owned(),
        start: *found.start(),
        end: found.end().sub(term, Boundary::Grid, dropped),
    })
}

/// Dropped files as they are typed at a shell prompt, quoted. A name with a control
/// character is left out: quoting does not stop the terminal itself from acting on
/// one, so that a file name could interrupt or run something.
pub fn dropped_text(paths: &[PathBuf]) -> Option<String> {
    let names = paths
        .iter()
        .filter_map(|path| path.to_str())
        .filter(|name| !name.chars().any(char::is_control));
    shlex::try_join(names)
        .ok()
        .filter(|joined| !joined.is_empty())
}

#[cfg(test)]
fn link_in_text<T>(term: &Term<T>, url: &mut RegexSearch, point: Point) -> Option<String> {
    link_span(term, url, point).map(|link| link.address)
}

/// The part of the span from `start` to `end` that is on screen, row by row.
fn cells_on_screen(
    start: Point,
    end: Point,
    display_offset: usize,
    columns: usize,
    lines: usize,
) -> Vec<(usize, usize, usize)> {
    (start.line.0..=end.line.0)
        .filter_map(|line| {
            let row = usize::try_from(line + display_offset as i32).ok()?;
            if row >= lines {
                return None;
            }
            let from = if line == start.line.0 {
                start.column.0
            } else {
                0
            };
            let to = if line == end.line.0 {
                end.column.0 + 1
            } else {
                columns
            };
            Some((row, from, to))
        })
        .collect()
}

/// Drops punctuation that more likely belongs to the sentence around an address.
fn trim_url(link: &str) -> &str {
    let mut link = link;
    while let Some(last) = link.chars().last() {
        let unopened = |open| link.matches(open).count() < link.matches(last).count();
        let extra = match last {
            '.' | ',' | ':' | ';' | '?' | '!' | '\'' | '(' | '[' => true,
            ')' => unopened('('),
            ']' => unopened('['),
            _ => false,
        };
        if !extra {
            break;
        }
        link = &link[..link.len() - last.len_utf8()];
    }
    link
}

/// The colors to fall back on when neither the scheme nor the program names one.
#[derive(Clone, Copy)]
pub struct Palette<'a> {
    pub scheme: &'a Colors,
    pub foreground: Rgb,
    pub background: Rgb,
}

impl Palette<'_> {
    /// The color number `index`, as the program set it or else from the scheme.
    pub fn get(&self, set: &Colors, index: usize) -> Rgb {
        set[index].or(self.scheme[index]).unwrap_or({
            if index == NamedColor::Background as usize {
                self.background
            } else {
                self.foreground
            }
        })
    }

    fn resolve(&self, set: &Colors, color: Color) -> Rgb {
        match color {
            Color::Named(named) => self.get(set, named as usize),
            Color::Indexed(index) => self.get(set, index as usize),
            Color::Spec(rgb) => rgb,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Underline {
    None,
    Single,
    Double,
    Curly,
}

/// How a run of cells looks.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Style {
    pub foreground: Rgb,
    /// `None` for the window's own background.
    pub background: Option<Rgb>,
    pub bold: bool,
    pub italic: bool,
    pub underline: Underline,
    pub underline_color: Rgb,
    pub strikeout: bool,
}

/// Cells next to each other that look the same.
#[derive(Debug)]
pub struct Span {
    pub column: usize,
    pub cells: usize,
    pub text: String,
    pub style: Style,
    /// Its text is one character per cell, so more can be joined to it.
    simple: bool,
}

#[derive(Debug)]
pub struct Cursor {
    pub column: usize,
    pub row: usize,
    pub shape: CursorShape,
    pub color: Rgb,
}

#[derive(Debug, Default)]
pub struct Screen {
    pub rows: Vec<Vec<Span>>,
    /// Only the shapes drawn over the text; the filled block is part of the spans.
    pub cursor: Option<Cursor>,
    /// Where the view starts and ends, as fractions of the history.
    pub scrollbar: Option<(f32, f32)>,
}

/// The visible part of the grid as runs of like cells.
pub fn screen<T: EventListener>(
    term: &Term<T>,
    palette: Palette,
    focused: bool,
    bright_bold: bool,
) -> Screen {
    let content = term.renderable_content();
    let offset = content.display_offset as i32;
    let set = content.colors;
    let cursor = content.cursor;
    let block = focused && cursor.shape == CursorShape::Block;
    let selected = content.selection;
    let background = palette.get(set, NamedColor::Background as usize);
    let cursor_color = set[NamedColor::Cursor].or(palette.scheme[NamedColor::Cursor]);

    let mut rows: Vec<Vec<Span>> = (0..term.screen_lines()).map(|_| Vec::new()).collect();
    for indexed in content.display_iter {
        let cell = indexed.cell;
        if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
            continue;
        }
        let Some(row) = rows.get_mut((indexed.point.line.0 + offset) as usize) else {
            continue;
        };

        let mut foreground = cell.fg;
        if let Color::Named(named) = foreground {
            if cell.flags.contains(Flags::DIM) {
                foreground = Color::Named(named.to_dim());
            } else if bright_bold && cell.flags.contains(Flags::BOLD) {
                foreground = Color::Named(named.to_bright());
            }
        }
        let mut fg = palette.resolve(set, foreground);
        let mut bg = palette.resolve(set, cell.bg);
        if cell.flags.contains(Flags::INVERSE) {
            std::mem::swap(&mut fg, &mut bg);
        }
        if cell.flags.contains(Flags::HIDDEN) {
            fg = bg;
        }
        if block && indexed.point == cursor.point {
            match cursor_color {
                Some(color) => (fg, bg) = (bg, color),
                None => std::mem::swap(&mut fg, &mut bg),
            }
            if fg.contrast(bg) < MIN_CURSOR_CONTRAST {
                fg = background;
                bg = palette.get(set, NamedColor::Foreground as usize);
            }
        }
        if selected.is_some_and(|range| range.contains(indexed.point)) {
            std::mem::swap(&mut fg, &mut bg);
        }

        let underline = if cell.flags.contains(Flags::DOUBLE_UNDERLINE) {
            Underline::Double
        } else if cell.flags.contains(Flags::UNDERCURL) {
            Underline::Curly
        } else if cell.flags.intersects(Flags::ALL_UNDERLINES) || cell.hyperlink().is_some() {
            Underline::Single
        } else {
            Underline::None
        };
        let style = Style {
            foreground: fg,
            background: (bg != background).then_some(bg),
            bold: cell.flags.contains(Flags::BOLD),
            italic: cell.flags.contains(Flags::ITALIC),
            underline,
            underline_color: cell
                .underline_color()
                .map_or(fg, |color| palette.resolve(set, color)),
            strikeout: cell.flags.contains(Flags::STRIKEOUT),
        };

        let column = indexed.point.column.0;
        let character = if cell.c == '\t' { ' ' } else { cell.c };
        let wide = cell.flags.contains(Flags::WIDE_CHAR);
        // Wide and combined characters are placed on their own, so that what
        // follows them stays on the grid.
        let simple = !wide && cell.zerowidth().is_none();
        if let Some(last) = row.last_mut()
            && simple
            && last.simple
            && last.style == style
            && last.column + last.cells == column
        {
            last.text.push(character);
            last.cells += 1;
            continue;
        }
        let mut text = String::from(character);
        text.extend(cell.zerowidth().into_iter().flatten());
        row.push(Span {
            column,
            cells: if wide { 2 } else { 1 },
            text,
            style,
            simple,
        });
    }

    let row = (cursor.point.line.0 + offset) as usize;
    let outlined = !block && cursor.shape != CursorShape::Hidden && row < rows.len();
    let cursor = outlined.then(|| Cursor {
        column: cursor.point.column.0,
        row,
        // Without the focus a block is only outlined.
        shape: if cursor.shape == CursorShape::Block {
            CursorShape::HollowBlock
        } else {
            cursor.shape
        },
        color: cursor_color.unwrap_or(palette.foreground),
    });

    let history = term.grid().history_size();
    let scrollbar = (history > 0).then(|| {
        let total = (history + term.screen_lines()) as f32;
        let start = (history - content.display_offset) as f32;
        (start / total, (start + term.screen_lines() as f32) / total)
    });

    Screen {
        rows,
        cursor,
        scrollbar,
    }
}

#[cfg(test)]
mod tests {
    use alacritty_terminal::{event::VoidListener, vte::ansi::Processor};

    use super::*;

    const WHITE: Rgb = Rgb {
        r: 255,
        g: 255,
        b: 255,
    };
    const BLACK: Rgb = Rgb { r: 0, g: 0, b: 0 };

    /// A grid of 20 by 3 that has been sent `bytes`.
    fn term(bytes: &str) -> Term<VoidListener> {
        let size = Size {
            columns: 20,
            lines: 3,
            cell_width: 8,
            cell_height: 16,
        };
        let mut term = Term::new(Config::default(), &size, VoidListener);
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, bytes.as_bytes());
        term
    }

    fn draw(term: &Term<VoidListener>) -> Screen {
        let mut scheme = Colors::default();
        scheme[NamedColor::Red] = Some(Rgb { r: 200, g: 0, b: 0 });
        let palette = Palette {
            scheme: &scheme,
            foreground: WHITE,
            background: BLACK,
        };
        screen(term, palette, true, false)
    }

    #[test]
    fn dropped_files_are_quoted_and_names_that_type_keys_are_left_out() {
        let paths: Vec<PathBuf> = [
            "/a/plain",
            "/a/two words",
            "/a/$(rm)",
            "/a/x\ny",
            "/a/\u{3}",
        ]
        .map(PathBuf::from)
        .to_vec();
        assert_eq!(
            dropped_text(&paths).unwrap(),
            "/a/plain '/a/two words' '/a/$(rm)'"
        );
        assert_eq!(dropped_text(&paths[3..]), None);
    }

    #[test]
    fn like_cells_are_joined_and_wide_ones_stand_alone() {
        let screen = draw(&term("ab\x1b[31mcd\x1b[0m漢e"));
        let runs: Vec<_> = screen.rows[0]
            .iter()
            .map(|span| (span.column, span.cells, span.text.trim_end()))
            .collect();
        assert_eq!(runs[..3], [(0, 2, "ab"), (2, 2, "cd"), (4, 2, "漢")]);
        assert_eq!(runs[3].0, 6);
        assert_eq!(screen.rows[0][1].style.foreground.r, 200);
        assert_eq!(screen.rows[0][0].style.background, None);
        assert_eq!(screen.rows.len(), 3);
    }

    #[test]
    fn the_block_cursor_inverts_its_cell() {
        let screen = draw(&term("x\x1b[1G"));
        assert_eq!(screen.rows[0][0].text, "x");
        assert_eq!(screen.rows[0][0].style.background, Some(WHITE));
        assert_eq!(screen.rows[0][0].style.foreground, BLACK);
        assert!(screen.cursor.is_none());
        assert_eq!(screen.scrollbar, None);
    }

    #[test]
    fn history_gives_a_scrollbar() {
        let screen = draw(&term("1\r\n2\r\n3\r\n4"));
        assert_eq!(screen.scrollbar, Some((0.25, 1.0)));
    }

    #[test]
    fn links_are_found_without_the_punctuation_around_them() {
        assert_eq!(trim_url("https://a.example/x)."), "https://a.example/x");
        assert_eq!(
            trim_url("https://a.example/Rust_(language)"),
            "https://a.example/Rust_(language)"
        );
        let term = term("go to http://x.io.");
        let mut url = RegexSearch::new(URL).unwrap();
        let at = |column| Point::new(Line(0), Column(column));
        assert_eq!(
            link_in_text(&term, &mut url, at(8)).as_deref(),
            Some("http://x.io")
        );
        assert_eq!(link_in_text(&term, &mut url, at(1)), None);
        let link = link_span(&term, &mut url, at(8)).unwrap();
        assert_eq!((link.start, link.end), (at(6), at(16)));
    }

    #[test]
    fn a_wrapped_link_is_underlined_on_each_of_its_rows() {
        let span = |line, column| Point::new(Line(line), Column(column));
        assert_eq!(
            cells_on_screen(span(-1, 6), span(1, 2), 0, 10, 3),
            [(0, 0, 10), (1, 0, 3)]
        );
        // Scrolled back one line, the row above comes into view.
        assert_eq!(
            cells_on_screen(span(-1, 6), span(0, 2), 1, 10, 3),
            [(0, 6, 10), (1, 0, 3)]
        );
    }
}
