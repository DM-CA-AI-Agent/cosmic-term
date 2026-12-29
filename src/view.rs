// SPDX-License-Identifier: GPL-3.0-only

//! A pane's grid: it sizes the shell to the room it gets, paints the cells with
//! GPUI's own text system, and turns the mouse into selections or reports.

use alacritty_terminal::{
    index::Side,
    term::TermMode,
    vte::ansi::{CursorShape, Rgb},
};
use cosmic_gpui::{CosmicTheme, rgba};
use gpui::{
    App, Bounds, Context, ElementInputHandler, EntityInputHandler, Font, FontStyle, FontWeight,
    Hsla, Pixels, Point, StrikethroughStyle, TextAlign, TextRun, UTF16Selection, UnderlineStyle,
    Window, canvas, fill, font, outline, point, prelude::*, px, size,
};
use std::ops::Range;

use crate::{
    terminal::{Palette, Screen, Size, Style, Underline, screen},
    window::Terminals,
};

/// Room between the edge of a pane and its grid.
const PADDING: f32 = 4.0;
pub const SCROLLBAR: f32 = 8.0;

/// Where a pane's grid was last drawn, to make sense of the mouse.
#[derive(Clone, Copy, Default)]
pub struct Layout {
    pub bounds: Bounds<Pixels>,
    pub cell: gpui::Size<Pixels>,
}

impl Layout {
    fn origin(&self) -> Point<Pixels> {
        self.bounds.origin + point(px(PADDING), px(PADDING))
    }

    /// The column and row under `position`, and which half of the cell.
    pub fn cell_at(&self, position: Point<Pixels>) -> (usize, usize, Side) {
        let at = position - self.origin();
        let column = (f32::from(at.x) / f32::from(self.cell.width).max(1.0)).max(0.0);
        let row = (f32::from(at.y) / f32::from(self.cell.height).max(1.0)).max(0.0);
        let side = if column.fract() < 0.5 {
            Side::Left
        } else {
            Side::Right
        };
        (column as usize, row as usize, side)
    }
}

/// What [`Terminals::lay_out`] found for one frame.
pub struct Frame {
    screen: Screen,
    /// The cells of the link Ctrl is held over.
    link: Vec<(usize, usize, usize)>,
    layout: Layout,
    font: Font,
    font_size: Pixels,
}

fn color(rgb: Rgb) -> Hsla {
    gpui::rgb(u32::from(rgb.r) << 16 | u32::from(rgb.g) << 8 | u32::from(rgb.b)).into()
}

fn theme_rgb(color: gpui::Rgba) -> Rgb {
    let byte = |channel: f32| (channel.clamp(0.0, 1.0) * 255.0).round() as u8;
    Rgb {
        r: byte(color.r),
        g: byte(color.g),
        b: byte(color.b),
    }
}

impl Terminals {
    /// The desktop's text and background colors.
    pub(crate) fn theme_colors(cx: &App) -> (Rgb, Rgb) {
        let background = CosmicTheme::get(cx).background(false);
        (
            theme_rgb(rgba(background.on)),
            theme_rgb(rgba(background.base)),
        )
    }

    fn lay_out(
        &mut self,
        pane: u64,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Frame> {
        let (font_size, line_height) = self.config.metrics(self.zoom);
        let font = font(self.font_family.clone());
        let font_id = window.text_system().resolve_font(&font);
        let width = window
            .text_system()
            .advance(font_id, px(font_size), '0')
            .map_or(px(font_size * 0.6), |advance| advance.width);
        let cell = size(width, px(line_height));
        let layout = Layout { bounds, cell };
        self.layouts.insert(pane, layout);

        let id = self.active_in(pane)?;
        let scheme = self.scheme(id, cx);
        let (foreground, background) = Self::theme_colors(cx);
        let focused = pane == self.focused && window.is_window_active();
        let bright_bold = self.config.use_bright_bold;
        let room = |total: Pixels, taken: f32, one: Pixels| {
            (((f32::from(total) - taken) / f32::from(one)).floor() as usize).max(2)
        };
        let columns = room(bounds.size.width, 2.0 * PADDING + SCROLLBAR, cell.width);
        let lines = room(bounds.size.height, 2.0 * PADDING, cell.height);

        let tab = self.tabs.get_mut(&id)?;
        tab.terminal.resize(Size {
            columns,
            lines,
            cell_width: f32::from(cell.width).round() as u16,
            cell_height: line_height as u16,
        });
        tab.terminal.ack_wakeup();
        // Found afresh each frame, so it stays right when the text scrolls.
        let link = match self.pointer {
            Some(position) if self.control && bounds.contains(&position) => {
                let (column, row, _) = layout.cell_at(position);
                tab.terminal.link_cells(column, row)
            }
            _ => Vec::new(),
        };
        let palette = Palette {
            scheme: &scheme,
            foreground,
            background,
        };
        let screen = screen(&tab.terminal.term.lock(), palette, focused, bright_bold);
        Some(Frame {
            screen,
            link,
            layout,
            font,
            font_size: px(font_size),
        })
    }

    fn text_run(&self, frame: &Frame, style: Style, length: usize) -> TextRun {
        let mut font = frame.font.clone();
        font.weight = FontWeight(f32::from(if style.bold {
            self.config.bold_font_weight
        } else {
            self.config.font_weight
        }));
        if style.italic {
            font.style = FontStyle::Italic;
        }
        TextRun {
            len: length,
            font,
            color: color(style.foreground),
            background_color: None,
            underline: matches!(style.underline, Underline::Single | Underline::Curly).then(|| {
                UnderlineStyle {
                    thickness: px(1.0),
                    color: Some(color(style.underline_color)),
                    wavy: style.underline == Underline::Curly,
                }
            }),
            strikethrough: style.strikeout.then(|| StrikethroughStyle {
                thickness: px(1.0),
                color: Some(color(style.foreground)),
            }),
        }
    }

    fn paint(&mut self, pane: u64, frame: Frame, window: &mut Window, cx: &mut App) {
        let Layout { bounds, cell } = frame.layout;
        let origin = frame.layout.origin();
        let at = |column: usize, row: usize| {
            origin + point(cell.width * column as f32, cell.height * row as f32)
        };
        for (row, spans) in frame.screen.rows.iter().enumerate() {
            for span in spans {
                let start = at(span.column, row);
                let width = cell.width * span.cells as f32;
                if let Some(background) = span.style.background {
                    let area = Bounds::new(start, size(width, cell.height));
                    window.paint_quad(fill(area, color(background)));
                }
                if span.style.underline == Underline::Double {
                    for up in [4.0, 1.0] {
                        let line = Bounds::new(
                            start + point(px(0.0), cell.height - px(up)),
                            size(width, px(1.0)),
                        );
                        window.paint_quad(fill(line, color(span.style.underline_color)));
                    }
                }
                let decorated = span.style.underline != Underline::None || span.style.strikeout;
                if !decorated && span.text.chars().all(|c| c == ' ') {
                    continue;
                }
                let run = self.text_run(&frame, span.style, span.text.len());
                let line = window.text_system().shape_line(
                    span.text.clone().into(),
                    frame.font_size,
                    &[run],
                    Some(cell.width),
                );
                if let Err(error) =
                    line.paint(start, cell.height, TextAlign::Left, None, window, cx)
                {
                    log::error!("cannot draw the text: {error}");
                }
            }
        }

        let ink = color(Self::theme_colors(cx).0);
        for &(row, from, to) in &frame.link {
            let line = Bounds::new(
                at(from, row) + point(px(0.0), cell.height - px(2.0)),
                size(cell.width * (to - from) as f32, px(1.0)),
            );
            window.paint_quad(fill(line, ink));
        }

        if let Some(cursor) = &frame.screen.cursor {
            let start = at(cursor.column, cursor.row);
            let ink = color(cursor.color);
            match cursor.shape {
                CursorShape::Beam => {
                    window.paint_quad(fill(Bounds::new(start, size(px(2.0), cell.height)), ink));
                }
                CursorShape::Underline => {
                    let start = start + point(px(0.0), cell.height - px(2.0));
                    window.paint_quad(fill(Bounds::new(start, size(cell.width, px(2.0))), ink));
                }
                _ => window.paint_quad(outline(
                    Bounds::new(start, cell),
                    ink,
                    gpui::BorderStyle::Solid,
                )),
            }
        }

        if let Some((start, end)) = frame.screen.scrollbar {
            let height = bounds.size.height;
            let thumb = Bounds::new(
                point(
                    bounds.right() - px(SCROLLBAR - 2.0),
                    bounds.origin.y + height * start,
                ),
                size(px(SCROLLBAR - 4.0), (height * (end - start)).max(px(8.0))),
            );
            let ink: Hsla = rgba(CosmicTheme::get(cx).background(false).on).into();
            window.paint_quad(fill(thumb, ink.opacity(0.35)).corner_radii(px(2.0)));
        }

        // What the input method is composing, which the shell has not seen yet.
        if pane == self.focused
            && !self.preedit.is_empty()
            && let Some(start) = self.cursor_origin()
        {
            let (foreground, background) = Self::theme_colors(cx);
            let style = Style {
                foreground,
                background: None,
                bold: false,
                italic: false,
                underline: Underline::Single,
                underline_color: foreground,
                strikeout: false,
            };
            let run = self.text_run(&frame, style, self.preedit.len());
            let line = window.text_system().shape_line(
                self.preedit.clone().into(),
                frame.font_size,
                &[run],
                None,
            );
            let plate = Bounds::new(start, size(line.width, cell.height));
            window.paint_quad(fill(plate, color(background)));
            if let Err(error) = line.paint(start, cell.height, TextAlign::Left, None, window, cx) {
                log::error!("cannot draw the composed text: {error}");
            }
        }
    }

    /// The top left of the focused shell's cursor, in window coordinates.
    fn cursor_origin(&self) -> Option<Point<Pixels>> {
        let layout = self.layouts.get(&self.focused)?;
        let tab = self.tabs.get(&self.active_in(self.focused)?)?;
        let term = tab.terminal.term.lock();
        let cursor = term.grid().cursor.point;
        let row = cursor.line.0 + term.grid().display_offset() as i32;
        Some(
            layout.origin()
                + point(
                    layout.cell.width * cursor.column.0 as f32,
                    layout.cell.height * row as f32,
                ),
        )
    }

    pub(crate) fn grid(&self, pane: u64, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let view = cx.entity();
        let prepare = view.clone();
        let focus = (pane == self.focused).then(|| self.focus.clone());
        canvas(
            move |bounds, window, cx| {
                prepare.update(cx, |this, cx| this.lay_out(pane, bounds, window, cx))
            },
            move |bounds, frame, window, cx| {
                if let Some(focus) = &focus {
                    window.handle_input(focus, ElementInputHandler::new(bounds, view.clone()), cx);
                }
                if let Some(frame) = frame {
                    view.update(cx, |this, cx| this.paint(pane, frame, window, cx));
                }
            },
        )
        .size_full()
    }

    /// Whether the program in `pane` asked to hear about the mouse.
    pub(crate) fn mode_of(&self, pane: u64) -> TermMode {
        self.active_in(pane)
            .and_then(|id| self.tabs.get(&id))
            .map_or(TermMode::empty(), |tab| tab.terminal.mode())
    }
}

/// Typing. The grid is not offered to the input method, only the place to put
/// what it composes.
impl EntityInputHandler for Terminals {
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: 0..0,
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        (!self.preedit.is_empty()).then(|| 0..self.preedit.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let composed = std::mem::take(&mut self.preedit);
        self.type_text(&composed, cx);
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.preedit.clear();
        self.type_text(text, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.preedit = text.to_owned();
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let cell = self.layouts.get(&self.focused)?.cell;
        self.cursor_origin()
            .map(|origin| Bounds::new(origin, size(px(1.0), cell.height)))
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}
