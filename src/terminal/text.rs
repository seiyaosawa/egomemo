use super::TerminalOptions;
use crate::native::{ns, string, Id, Owned, Range, Size};
use objc::declare::ClassDecl;
use objc::runtime::{Class, Object, Sel, BOOL, NO, YES};
use objc::{class, msg_send, sel, sel_impl};
use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr;
use std::sync::OnceLock;
use vt100::Color;

const INPUT: &str = "egomemoTerminalInput";
const MAX_INPUT: usize = 1024 * 1024;

#[derive(Default)]
pub(super) struct Input {
    pub(super) pending: Vec<u8>,
    pub(super) scroll: isize,
    pub(super) application_cursor: bool,
    pub(super) bracketed_paste: bool,
}

impl Input {
    fn write(&mut self, bytes: &[u8]) {
        if self.pending.len() + bytes.len() <= MAX_INPUT {
            self.pending.extend_from_slice(bytes);
        }
    }
}

pub(super) struct Console {
    pub(super) scroll_view: Owned,
    pub(super) text_view: Id,
    pub(super) input: Box<RefCell<Input>>,
    fonts: [Owned; 4],
    theme: Theme,
    cell: Size,
}

struct Theme {
    light: bool,
    cursor: Cursor,
    foreground: Owned,
    background: Owned,
    accent: Owned,
}

#[derive(Clone, Copy, PartialEq)]
enum Cursor {
    Block,
    Bar,
    Underline,
}

impl Console {
    pub(super) unsafe fn new(options: &TerminalOptions<'_>) -> Self {
        let scroll = Owned::take(msg_send![class!(NSScrollView), new]);
        let text: Id = msg_send![terminal_text_class(), new];
        let input = Box::new(RefCell::new(Input::default()));
        (*text).set_ivar(
            INPUT,
            (&*input as *const RefCell<Input>)
                .cast::<c_void>()
                .cast_mut(),
        );
        let _: () = msg_send![*scroll, setBorderType: 0usize];
        let _: () = msg_send![*scroll, setDocumentView: text];
        let _: () = msg_send![text, release];
        let _: () = msg_send![text, setAccessibilityLabel: ns("Terminal pane")];
        let _: () = msg_send![text, setEditable: NO];
        let _: () = msg_send![text, setSelectable: YES];
        let _: () = msg_send![text, setRichText: YES];
        let _: () = msg_send![text, setTextContainerInset: Size { width: 5.0, height: 4.0 }];
        let _: () = msg_send![text, setAutoresizingMask: 18usize];
        let container: Id = msg_send![text, textContainer];
        let _: () = msg_send![container, setLineFragmentPadding: 0.0f64];
        let _: () = msg_send![container, setWidthTracksTextView: NO];
        let _: () = msg_send![container, setHeightTracksTextView: NO];
        let _: () = msg_send![container, setContainerSize: Size { width: 1_000_000.0, height: 1_000_000.0 }];

        let size = options.size.clamp(9.0, 36.0);
        let mut normal: Id = msg_send![class!(NSFont), fontWithName: ns(options.font) size: size];
        if normal.is_null() {
            normal = msg_send![class!(NSFont), monospacedSystemFontOfSize: size weight: 0.0f64];
        }
        let manager: Id = msg_send![class!(NSFontManager), sharedFontManager];
        let fonts: [Id; 4] = [
            normal,
            msg_send![manager, convertFont: normal toHaveTrait: 2usize],
            msg_send![manager, convertFont: normal toHaveTrait: 1usize],
            msg_send![manager, convertFont: normal toHaveTrait: 3usize],
        ];
        let fonts = fonts.map(|font| Owned::retain(if font.is_null() { normal } else { font }));
        let _: () = msg_send![text, setFont: normal];
        let manager: Id = msg_send![text, layoutManager];
        let height: f64 = msg_send![manager, defaultLineHeightForFont: normal];
        let glyph: u32 = msg_send![normal, glyphWithName: ns("M")];
        let advancement: Size = msg_send![normal, advancementForGlyph: glyph];
        let cell = Size {
            width: if advancement.width > 0.0 {
                advancement.width
            } else {
                size * 0.61
            },
            height: height.max(size),
        };
        let theme = Theme::new(options);
        let _: () = msg_send![*scroll, setBackgroundColor: *theme.background];
        let _: () = msg_send![text, setBackgroundColor: *theme.background];
        let _: () = msg_send![text, setTextColor: *theme.foreground];
        Self {
            scroll_view: scroll,
            text_view: text,
            input,
            fonts,
            theme,
            cell,
        }
    }

    pub(super) unsafe fn size(&self) -> Option<(u16, u16)> {
        let window: Id = msg_send![*self.scroll_view, window];
        let size: Size = msg_send![*self.scroll_view, contentSize];
        if window.is_null() || size.width < 20.0 || size.height < 20.0 {
            return None;
        }
        let rows = ((size.height - 8.0) / self.cell.height)
            .floor()
            .clamp(1.0, 250.0) as u16;
        let cols = ((size.width - 10.0) / self.cell.width)
            .floor()
            .clamp(2.0, 400.0) as u16;
        Some((rows, cols))
    }

    pub(super) unsafe fn render(&self, screen: &vt100::Screen, exited: bool) {
        let buffer = Owned::take(msg_send![class!(NSMutableAttributedString), new]);
        let (rows, cols) = screen.size();
        let show_cursor = !screen.hide_cursor() && screen.scrollback() == 0 && !exited;
        let (cursor_row, cursor_col) = screen.cursor_position();
        let cursor_col = cursor_col.min(cols - 1);
        let mut previous = Style::default();
        let mut run = String::new();
        for row in 0..rows {
            let cursor_in_row = show_cursor && row == cursor_row;
            let last_meaningful = (0..cols).rev().find(|&col| {
                screen.cell(row, col).is_some_and(|cell| {
                    cell.has_contents() || cell.bgcolor() != Color::Default || cell.inverse()
                })
            });
            let end = if cursor_in_row {
                last_meaningful.unwrap_or_default().max(cursor_col) + 1
            } else {
                last_meaningful.map_or(0, |col| col + 1)
            };
            for col in 0..end {
                let Some(cell) = screen.cell(row, col) else {
                    continue;
                };
                if cell.is_wide_continuation() {
                    continue;
                }
                let cursor = cursor_in_row
                    && (col == cursor_col || (cell.is_wide() && col + 1 == cursor_col));
                let style = Style::new(cell, cursor.then_some(self.theme.cursor));
                if previous != style {
                    self.append(*buffer, &run, previous);
                    run.clear();
                    previous = style;
                }
                if cell.has_contents() {
                    run.push_str(&cell.contents());
                } else if cursor && self.theme.cursor == Cursor::Bar {
                    run.push('▏');
                } else {
                    run.push(' ');
                }
            }
            if row + 1 < rows {
                if previous != Style::default() {
                    self.append(*buffer, &run, previous);
                    run.clear();
                    previous = Style::default();
                }
                run.push('\n');
            }
        }
        self.append(*buffer, &run, previous);
        if exited {
            self.append(*buffer, "\n[Process exited]", Style::default());
        }
        let storage: Id = msg_send![self.text_view, textStorage];
        let selection: Range = msg_send![self.text_view, selectedRange];
        let _: () = msg_send![storage, setAttributedString: *buffer];
        let length: usize = msg_send![storage, length];
        if selection.length > 0 && selection.location.saturating_add(selection.length) <= length {
            let _: () = msg_send![self.text_view, setSelectedRange: selection];
        }
        if exited {
            let _: () = msg_send![self.text_view, scrollRangeToVisible: Range { location: length, length: 0 }];
        }
    }

    unsafe fn append(&self, target: Id, text: &str, style: Style) {
        if text.is_empty() {
            return;
        }
        let mut foreground = self.theme.color(style.foreground, *self.theme.foreground);
        let mut background = self.theme.color(style.background, *self.theme.background);
        if style.inverse {
            std::mem::swap(&mut foreground, &mut background);
        }
        if style.cursor == Some(Cursor::Block) {
            foreground = *self.theme.background;
            background = *self.theme.accent;
        }
        let attributes: Id = msg_send![class!(NSMutableDictionary), dictionary];
        let font = *self.fonts[usize::from(style.bold) + usize::from(style.italic) * 2];
        let _: () = msg_send![attributes, setObject: font forKey: ns("NSFont")];
        let _: () = msg_send![attributes, setObject: foreground forKey: ns("NSColor")];
        let _: () = msg_send![attributes, setObject: background forKey: ns("NSBackgroundColor")];
        if style.underline || style.cursor == Some(Cursor::Underline) {
            let line: Id = msg_send![class!(NSNumber), numberWithInt: 1i32];
            let _: () = msg_send![attributes, setObject: line forKey: ns("NSUnderline")];
        }
        let part: Id = msg_send![class!(NSAttributedString), alloc];
        let part: Id = msg_send![part, initWithString: ns(text) attributes: attributes];
        let _: () = msg_send![target, appendAttributedString: part];
        let _: () = msg_send![part, release];
    }
}

impl Drop for Console {
    fn drop(&mut self) {
        unsafe {
            (*self.text_view).set_ivar(INPUT, ptr::null_mut::<c_void>());
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Style {
    foreground: Color,
    background: Color,
    bold: bool,
    italic: bool,
    underline: bool,
    inverse: bool,
    cursor: Option<Cursor>,
}

impl Style {
    fn new(cell: &vt100::Cell, cursor: Option<Cursor>) -> Self {
        Self {
            foreground: cell.fgcolor(),
            background: cell.bgcolor(),
            bold: cell.bold(),
            italic: cell.italic(),
            underline: cell.underline(),
            inverse: cell.inverse(),
            cursor,
        }
    }
}

impl Theme {
    unsafe fn new(options: &TerminalOptions<'_>) -> Self {
        let (foreground, background, accent) = if options.light {
            ([39, 45, 59], [244, 246, 250], [49, 92, 183])
        } else {
            ([212, 216, 224], [19, 21, 25], [130, 170, 255])
        };
        Self {
            light: options.light,
            cursor: match options.cursor {
                "block" => Cursor::Block,
                "underline" => Cursor::Underline,
                _ => Cursor::Bar,
            },
            foreground: Owned::retain(rgb(foreground)),
            background: Owned::retain(rgb(background)),
            accent: Owned::retain(rgb(accent)),
        }
    }

    unsafe fn color(&self, color: Color, default: Id) -> Id {
        const DARK: [[u8; 3]; 16] = [
            [40, 44, 52],
            [224, 108, 117],
            [152, 195, 121],
            [229, 192, 123],
            [97, 175, 239],
            [198, 120, 221],
            [86, 182, 194],
            [215, 218, 224],
            [92, 99, 112],
            [255, 138, 147],
            [174, 220, 144],
            [255, 222, 149],
            [139, 198, 255],
            [218, 154, 246],
            [133, 213, 222],
            [255, 255, 255],
        ];
        const LIGHT: [[u8; 3]; 16] = [
            [30, 30, 30],
            [166, 38, 57],
            [48, 110, 26],
            [126, 83, 14],
            [33, 88, 169],
            [128, 48, 153],
            [19, 112, 128],
            [90, 95, 104],
            [80, 85, 95],
            [185, 44, 67],
            [56, 118, 17],
            [149, 90, 0],
            [46, 106, 189],
            [144, 57, 177],
            [22, 121, 136],
            [245, 245, 245],
        ];
        match color {
            Color::Default => default,
            Color::Rgb(red, green, blue) => rgb([red, green, blue]),
            Color::Idx(n @ 0..=15) => rgb(if self.light {
                LIGHT[n as usize]
            } else {
                DARK[n as usize]
            }),
            Color::Idx(n @ 16..=231) => {
                let level = [0, 95, 135, 175, 215, 255];
                let index = usize::from(n - 16);
                rgb([level[index / 36], level[index / 6 % 6], level[index % 6]])
            }
            Color::Idx(n) => rgb([8 + (n - 232) * 10; 3]),
        }
    }
}

unsafe fn rgb([red, green, blue]: [u8; 3]) -> Id {
    msg_send![class!(NSColor), colorWithSRGBRed: f64::from(red) / 255.0
        green: f64::from(green) / 255.0 blue: f64::from(blue) / 255.0 alpha: 1.0f64]
}

unsafe fn string_bytes(value: Id) -> Vec<u8> {
    if value.is_null() {
        return Vec::new();
    }
    let attributed: BOOL = msg_send![value, isKindOfClass: class!(NSAttributedString)];
    let value: Id = if attributed == YES {
        msg_send![value, string]
    } else {
        value
    };
    string(value).into_bytes()
}

unsafe fn input(object: &Object) -> Option<&RefCell<Input>> {
    let value: *mut c_void = *object.get_ivar(INPUT);
    value.cast::<RefCell<Input>>().as_ref()
}

fn terminal_text_class() -> &'static Class {
    static SUBCLASS: OnceLock<&'static Class> = OnceLock::new();
    SUBCLASS.get_or_init(|| {
        let mut class = ClassDecl::new("EgomemoTerminalTextView", class!(NSTextView)).unwrap();
        class.add_ivar::<*mut c_void>(INPUT);
        unsafe {
            class.add_method(sel!(keyDown:), key_down as extern "C" fn(&Object, Sel, Id));
            class.add_method(
                sel!(performKeyEquivalent:),
                perform_key_equivalent as extern "C" fn(&Object, Sel, Id) -> BOOL,
            );
            class.add_method(
                sel!(insertText:),
                insert_text as extern "C" fn(&Object, Sel, Id),
            );
            class.add_method(
                sel!(insertText:replacementRange:),
                insert_text_at as extern "C" fn(&Object, Sel, Id, Range),
            );
            class.add_method(sel!(paste:), paste as extern "C" fn(&Object, Sel, Id));
            class.add_method(
                sel!(scrollWheel:),
                scroll_wheel as extern "C" fn(&Object, Sel, Id),
            );
            class.add_method(
                sel!(doCommandBySelector:),
                command as extern "C" fn(&Object, Sel, Sel),
            );
            class.add_method(
                sel!(validateUserInterfaceItem:),
                validate_item as extern "C" fn(&Object, Sel, Id) -> BOOL,
            );
        }
        class.register()
    })
}

extern "C" fn key_down(object: &Object, _: Sel, event: Id) {
    unsafe {
        let Some(input) = input(object) else { return };
        let flags: usize = msg_send![event, modifierFlags];
        let key: u16 = msg_send![event, keyCode];
        if flags & (1 << 20) != 0 {
            let _: () = msg_send![super(object, class!(NSTextView)), keyDown: event];
            return;
        }
        let application_cursor = input.borrow().application_cursor;
        if let Some(bytes) = physical_key(key, flags, application_cursor) {
            input.borrow_mut().write(bytes);
            return;
        }
        if flags & (1 << 18) != 0 {
            let chars: Id = msg_send![event, characters];
            let bytes = string_bytes(chars);
            if bytes.iter().all(u8::is_ascii_control) {
                input.borrow_mut().write(&bytes);
                return;
            }
        }
        let events: Id = msg_send![class!(NSArray), arrayWithObject: event];
        let _: () = msg_send![object, interpretKeyEvents: events];
    }
}

fn physical_key(key: u16, flags: usize, application: bool) -> Option<&'static [u8]> {
    let shift = flags & (1 << 17) != 0;
    let option = flags & (1 << 19) != 0;
    let control = flags & (1 << 18) != 0;
    Some(match key {
        36 | 76 => b"\r",
        48 if shift => b"\x1b[Z",
        48 => b"\t",
        51 if option => b"\x1b\x7f",
        51 => b"\x7f",
        53 => b"\x1b",
        115 if application => b"\x1bOH",
        115 => b"\x1b[H",
        119 if application => b"\x1bOF",
        119 => b"\x1b[F",
        116 => b"\x1b[5~",
        117 => b"\x1b[3~",
        121 => b"\x1b[6~",
        123 if option => b"\x1bb",
        124 if option => b"\x1bf",
        123 if control => b"\x1b[1;5D",
        124 if control => b"\x1b[1;5C",
        125 if control => b"\x1b[1;5B",
        126 if control => b"\x1b[1;5A",
        123 if application => b"\x1bOD",
        124 if application => b"\x1bOC",
        125 if application => b"\x1bOB",
        126 if application => b"\x1bOA",
        123 => b"\x1b[D",
        124 => b"\x1b[C",
        125 => b"\x1b[B",
        126 => b"\x1b[A",
        122 => b"\x1bOP",
        120 => b"\x1bOQ",
        99 => b"\x1bOR",
        118 => b"\x1bOS",
        96 => b"\x1b[15~",
        97 => b"\x1b[17~",
        98 => b"\x1b[18~",
        100 => b"\x1b[19~",
        101 => b"\x1b[20~",
        109 => b"\x1b[21~",
        103 => b"\x1b[23~",
        111 => b"\x1b[24~",
        _ => return None,
    })
}

extern "C" fn perform_key_equivalent(object: &Object, _: Sel, event: Id) -> BOOL {
    unsafe {
        let flags: usize = msg_send![event, modifierFlags];
        let key: u16 = msg_send![event, keyCode];
        let window: Id = msg_send![object, window];
        if window.is_null() {
            return NO;
        }
        let responder: Id = msg_send![window, firstResponder];
        if flags & (1 << 20) != 0 && key == 9 && ptr::eq(responder, object) {
            paste(object, sel!(paste:), ptr::null_mut());
            return YES;
        }
        msg_send![super(object, class!(NSTextView)), performKeyEquivalent: event]
    }
}

extern "C" fn insert_text(object: &Object, _: Sel, value: Id) {
    unsafe {
        if let Some(input) = input(object) {
            input.borrow_mut().write(&string_bytes(value));
        }
    }
}

extern "C" fn insert_text_at(object: &Object, _: Sel, value: Id, _: Range) {
    insert_text(object, sel!(insertText:), value);
}

extern "C" fn paste(object: &Object, _: Sel, _: Id) {
    unsafe {
        let Some(input) = input(object) else { return };
        let board: Id = msg_send![class!(NSPasteboard), generalPasteboard];
        if board.is_null() {
            return;
        }
        let value: Id = msg_send![board, stringForType: ns("public.utf8-plain-text")];
        let bytes = string_bytes(value);
        if bytes.is_empty() {
            return;
        }
        let mut input = input.borrow_mut();
        if input.bracketed_paste {
            let mut framed = b"\x1b[200~".to_vec();
            framed.extend(bytes.into_iter().filter(|byte| *byte != 0x1b));
            framed.extend_from_slice(b"\x1b[201~");
            input.write(&framed);
        } else {
            input.write(&bytes);
        }
    }
}

extern "C" fn validate_item(object: &Object, _: Sel, item: Id) -> BOOL {
    unsafe {
        let action: Sel = msg_send![item, action];
        if action == sel!(paste:) {
            YES
        } else {
            msg_send![super(object, class!(NSTextView)), validateUserInterfaceItem: item]
        }
    }
}

extern "C" fn scroll_wheel(object: &Object, _: Sel, event: Id) {
    unsafe {
        if let Some(input) = input(object) {
            let delta: f64 = msg_send![event, scrollingDeltaY];
            let precise: BOOL = msg_send![event, hasPreciseScrollingDeltas];
            let rows = if precise == YES {
                (delta / 12.0).round()
            } else {
                delta.round()
            };
            input.borrow_mut().scroll += rows.clamp(-200.0, 200.0) as isize;
        }
    }
}

extern "C" fn command(object: &Object, _: Sel, command: Sel) {
    unsafe {
        let data: &[u8] = if command == sel!(insertNewline:) {
            b"\r"
        } else if command == sel!(deleteBackward:) {
            b"\x7f"
        } else if command == sel!(cancelOperation:) {
            b"\x1b"
        } else {
            return;
        };
        if let Some(input) = input(object) {
            input.borrow_mut().write(data);
        }
    }
}
