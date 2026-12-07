mod lab;
mod pty;
mod text;

pub use lab::TerminalLab;

use crate::native::Id;
use pty::Pty;
use std::io;
use std::path::Path;
use text::Console;

pub struct TerminalOptions<'a> {
    pub font: &'a str,
    pub size: f64,
    pub scrollback: usize,
    pub cursor: &'a str,
    pub light: bool,
}

pub struct Terminal {
    console: Console,
    parser: vt100::Parser,
    pty: Pty,
    dirty: bool,
    exited: bool,
    scrollback: usize,
}

impl Terminal {
    /// Creates the view and launches an interactive shell on the main thread.
    pub unsafe fn new(
        cwd: Option<&Path>,
        shell: &str,
        options: TerminalOptions<'_>,
    ) -> io::Result<Self> {
        let (rows, cols) = (24, 80);
        let scrollback = options.scrollback.clamp(100, 20_000);
        let pty = Pty::new(cwd, shell, rows, cols)?;
        let console = Console::new(&options);
        Ok(Self {
            console,
            parser: vt100::Parser::new(rows, cols, scrollback),
            pty,
            dirty: true,
            exited: false,
            scrollback,
        })
    }

    pub fn view(&self) -> Id {
        *self.console.scroll_view
    }

    pub fn responder(&self) -> Id {
        self.console.text_view
    }

    pub fn running(&self) -> bool {
        self.pty.running()
    }

    /// Drains PTY output even when the view is detached. AppKit calls stay on the main thread.
    pub unsafe fn update(&mut self) {
        let size = self.console.size();
        if let Some((rows, cols)) = size {
            if self.parser.screen().size() != (rows, cols) {
                self.parser.set_size(rows, cols);
                self.pty.resize(rows, cols);
                self.dirty = true;
            }
        }

        let current_offset = self.parser.screen().scrollback();
        {
            let mut input = self.console.input.borrow_mut();
            if !input.pending.is_empty() {
                self.parser.set_scrollback(0);
                self.pty.write(&mut input.pending);
            }
        }
        self.pty.read(|bytes| {
            self.parser.process(bytes);
            self.dirty = true;
        });
        let exited = !self.pty.running();
        self.dirty |= exited != self.exited;
        self.exited = exited;

        let mut input = self.console.input.borrow_mut();
        let screen = self.parser.screen();
        input.application_cursor = screen.application_cursor();
        input.bracketed_paste = screen.bracketed_paste();
        let delta = std::mem::take(&mut input.scroll);
        drop(input);
        if delta != 0 && !self.parser.screen().alternate_screen() {
            let offset = self
                .parser
                .screen()
                .scrollback()
                .saturating_add_signed(delta);
            self.parser.set_scrollback(offset);
        }
        self.dirty |= current_offset != self.parser.screen().scrollback();
        if self.dirty && size.is_some() {
            self.console.render(self.parser.screen(), self.exited);
            self.dirty = false;
        }
    }

    pub fn clear(&mut self) {
        let screen = self.parser.screen();
        if screen.alternate_screen() {
            return;
        }
        self.parser.set_scrollback(0);
        let screen = self.parser.screen();
        let (rows, cols) = screen.size();
        let (row, col) = screen.cursor_position();
        let line = screen.rows_formatted(0, cols).nth(usize::from(row));
        let mut next = vt100::Parser::new(rows, cols, self.scrollback);
        next.process(&screen.input_mode_formatted());
        if let Some(line) = line {
            next.process(&line);
        }
        next.process(format!("\x1b[1;{}H", col.min(cols - 1) + 1).as_bytes());
        next.process(&screen.attributes_formatted());
        if screen.hide_cursor() {
            next.process(b"\x1b[?25l");
        }
        self.parser = next;
        self.dirty = true;
    }
}
