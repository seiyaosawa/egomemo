mod gutter;
mod palette;

use crate::{
    library::Settings,
    native::{self, Id, Owned, Range, Rect, Size},
    workspace::Mode,
};
use objc::{
    declare::ClassDecl,
    runtime::{Class, Object, Sel},
};
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use std::sync::OnceLock;

pub struct Editor {
    pub scroll: Owned,
    pub text: Id,
    pub mode: Mode,
}

pub fn byte_index(text: &str, utf16: usize) -> usize {
    let mut position = 0;
    for (at, character) in text.char_indices() {
        if position >= utf16 {
            return at;
        }
        position += character.len_utf16();
    }
    text.len()
}

fn editor_class() -> &'static Class {
    static CLASS: OnceLock<&'static Class> = OnceLock::new();
    CLASS.get_or_init(|| unsafe {
        let class = class!(NSTextView);
        let mut declaration = ClassDecl::new("MemoWorkspaceEditor", class).unwrap();
        declaration.add_method(sel!(paste:), paste as extern "C" fn(&mut Object, Sel, Id));
        declaration.add_method(
            sel!(didChangeText),
            updated as extern "C" fn(&mut Object, Sel),
        );
        declaration.register()
    })
}

extern "C" fn paste(this: &mut Object, _: Sel, sender: Id) {
    unsafe {
        let clipboard = native::clipboard();
        let text: Id = msg_send![clipboard, stringForType: native::ns("public.utf8-plain-text")];
        if !text.is_null() && crate::paste_note_link(this, &native::string(text)) {
            return;
        }
        let _: () = msg_send![super(this, class!(NSTextView)), paste: sender];
    }
}

extern "C" fn updated(this: &mut Object, _: Sel) {
    unsafe {
        let editor = std::ptr::from_mut(this);
        let scroll: Id = msg_send![editor, enclosingScrollView];
        if !scroll.is_null() {
            let ruler: bool = msg_send![scroll, hasVerticalRuler];
            if ruler {
                let content: Id = msg_send![editor, string];
                gutter::refresh(editor, &native::string(content));
            }
        }
        let _: () = msg_send![super(this, class!(NSTextView)), didChangeText];
    }
}

impl Editor {
    pub unsafe fn new(
        frame: Rect,
        delegate: Id,
        mode: Mode,
        value: &str,
        settings: &Settings,
    ) -> Self {
        let scroll = native::view(class!(NSScrollView), frame);
        let _: () = msg_send![*scroll, setHasVerticalScroller: true];
        let _: () = msg_send![*scroll, setHasHorizontalScroller: !settings.wrap];
        let _: () = msg_send![*scroll, setAutohidesScrollers: true];
        let _: () = msg_send![*scroll, setBorderType: 0_usize];
        let text = native::view(editor_class(), frame);
        let _: () = msg_send![*text, setString: native::ns(value)];
        let _: () = msg_send![*text, setRichText: false];
        let _: () = msg_send![*text, setAllowsUndo: true];
        let _: () = msg_send![*text, setAutomaticQuoteSubstitutionEnabled: false];
        let _: () = msg_send![*text, setAutomaticDashSubstitutionEnabled: false];
        let _: () = msg_send![*text, setAutomaticTextReplacementEnabled: false];
        let _: () = msg_send![*text, setAutomaticSpellingCorrectionEnabled: false];
        let _: () = msg_send![*text, setContinuousSpellCheckingEnabled: false];
        let _: () = msg_send![*text, setDelegate: delegate];
        let _: () = msg_send![*text, setVerticallyResizable: true];
        let _: () = msg_send![*text, setHorizontallyResizable: !settings.wrap];
        let _: () = msg_send![*text, setMaxSize: Size { width: 1.0e7, height: 1.0e7 }];
        let _: () = msg_send![*text, setTextContainerInset: Size { width: 14.0, height: 16.0 }];
        let _: () = msg_send![*text, setAutoresizingMask: if settings.wrap { 2_usize } else { 0 }];
        let container: Id = msg_send![*text, textContainer];
        let _: () = msg_send![container, setWidthTracksTextView: settings.wrap];
        if !settings.wrap {
            let _: () =
                msg_send![container, setContainerSize: Size { width: 1.0e7, height: 1.0e7 }];
        }
        let _: () = msg_send![*scroll, setDocumentView: *text];
        if mode == Mode::Source && settings.line_numbers {
            gutter::install(*scroll, *text, value);
        }
        let editor = Self {
            scroll,
            text: *text,
            mode,
        };
        editor.style(value, settings);
        editor
    }

    pub unsafe fn content(&self) -> String {
        let text: Id = msg_send![self.text, string];
        native::string(text)
    }

    pub unsafe fn selection(&self) -> Range {
        msg_send![self.text, selectedRange]
    }

    pub unsafe fn select(&self, range: Range, reveal: bool) {
        let _: () = msg_send![self.text, setSelectedRange: range];
        if reveal {
            let _: () = msg_send![self.text, scrollRangeToVisible: range];
        }
    }

    pub unsafe fn set_content(&self, value: &str, settings: &Settings) {
        if self.content() == value {
            return;
        }
        let selection = self.selection();
        let _: () = msg_send![self.text, setString: native::ns(value)];
        gutter::refresh(self.text, value);
        self.style(value, settings);
        let length = value.encode_utf16().count();
        let location = selection.location.min(length);
        self.select(
            Range {
                location,
                length: selection.length.min(length - location),
            },
            false,
        );
    }

    pub unsafe fn style(&self, value: &str, settings: &Settings) {
        let size = settings.editor_size as f64;
        let family = native::ns(&settings.editor_font);
        let mut font: Id = msg_send![class!(NSFont), fontWithName: family size: size];
        if font.is_null() {
            font = if self.mode == Mode::Source {
                msg_send![class!(NSFont), monospacedSystemFontOfSize: size weight: 0.0_f64]
            } else {
                msg_send![class!(NSFont), systemFontOfSize: size]
            };
        }
        let text_color = setting_color(settings, "text");
        let background = setting_color(settings, "background");
        let accent = setting_color(settings, "accent");
        let _: () = msg_send![self.text, setFont: font];
        let _: () = msg_send![self.text, setTextColor: text_color];
        let _: () = msg_send![self.text, setInsertionPointColor: accent];
        let _: () = msg_send![self.text, setBackgroundColor: background];
        let _: () = msg_send![*self.scroll, setBackgroundColor: background];
        let storage: Id = msg_send![self.text, textStorage];
        let length = value.encode_utf16().count();
        let full = Range {
            location: 0,
            length,
        };
        let paragraph = Owned::take(msg_send![class!(NSMutableParagraphStyle), new]);
        let _: () = msg_send![*paragraph, setLineHeightMultiple: settings.line_height];
        let _: () =
            msg_send![*paragraph, setDefaultTabInterval: size * 0.60 * settings.tab_size as f64];
        let _: () = msg_send![storage, beginEditing];
        let _: () = msg_send![storage, addAttribute: native::ns("NSParagraphStyle") value: *paragraph range: full];
        if self.mode == Mode::Rich {
            let secondary: Id = msg_send![class!(NSColor), secondaryLabelColor];
            let manager: Id = msg_send![class!(NSFontManager), sharedFontManager];
            let bold: Id = msg_send![manager, convertFont: font toHaveTrait: 2_usize];
            let italic: Id = msg_send![manager, convertFont: font toHaveTrait: 1_usize];
            let mono: Id =
                msg_send![class!(NSFont), monospacedSystemFontOfSize: size weight: 0.0_f64];
            let underline: Id = msg_send![class!(NSNumber), numberWithInt: 1_i32];
            let mut offsets = Utf16Offsets::new(value);
            for (event, span) in Parser::new_ext(value, Options::all()).into_offset_iter() {
                let style = match event {
                    Event::Start(Tag::Heading { level, .. }) => {
                        let scale = match level {
                            HeadingLevel::H1 => 1.6,
                            HeadingLevel::H2 => 1.35,
                            _ => 1.18,
                        };
                        let heading: Id =
                            msg_send![manager, convertFont: bold toSize: size * scale];
                        Some(("NSFont", heading))
                    }
                    Event::Start(Tag::Strong) => Some(("NSFont", bold)),
                    Event::Start(Tag::Emphasis) => Some(("NSFont", italic)),
                    Event::Start(Tag::Strikethrough) => Some(("NSStrikethrough", underline)),
                    Event::Start(Tag::Link { .. }) | Event::Code(_) => Some(("NSColor", accent)),
                    Event::Start(Tag::CodeBlock(_)) => Some(("NSFont", mono)),
                    Event::Start(Tag::BlockQuote(_)) | Event::End(TagEnd::BlockQuote(_)) => {
                        Some(("NSColor", secondary))
                    }
                    _ => None,
                };
                if let Some((attribute, object)) = style {
                    let start = offsets.at(span.start);
                    let end = offsets.at(span.end);
                    let range = Range {
                        location: start,
                        length: end - start,
                    };
                    let _: () = msg_send![storage, addAttribute: native::ns(attribute) value: object range: range];
                }
            }
        }
        let _: () = msg_send![storage, endEditing];
    }
}

struct Utf16Offsets<'a> {
    text: &'a str,
    samples: Vec<(usize, usize)>,
}

impl<'a> Utf16Offsets<'a> {
    fn new(text: &'a str) -> Self {
        let mut samples = vec![(0, 0)];
        let mut count = 0;
        for (at, character) in text.char_indices() {
            if at >= samples.last().unwrap().0 + 256 {
                samples.push((at, count));
            }
            count += character.len_utf16();
        }
        Self { text, samples }
    }

    fn at(&mut self, at: usize) -> usize {
        let (byte, count) =
            self.samples[self.samples.partition_point(|&(start, _)| start <= at) - 1];
        count + self.text[byte..at].encode_utf16().count()
    }
}

pub unsafe fn setting_color(settings: &Settings, key: &str) -> Id {
    palette::color(settings, key)
}
