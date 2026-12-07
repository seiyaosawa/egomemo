use objc::runtime::{Class, Object};
use std::{ffi::CStr, ops::Deref, path::PathBuf, ptr::null_mut};

pub type Id = *mut Object;

#[link(name = "AppKit", kind = "framework")]
extern "C" {}

#[link(name = "Foundation", kind = "framework")]
extern "C" {}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Size {
    pub width: f64,
    pub height: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub origin: Point,
    pub size: Size,
}

impl Rect {
    pub fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            origin: Point { x, y },
            size: Size { width, height },
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Range {
    pub location: usize,
    pub length: usize,
}

pub unsafe fn ns(text: &str) -> Id {
    let string: Id = msg_send![class!(NSString), alloc];
    let string: Id =
        msg_send![string, initWithBytes: text.as_ptr() length: text.len() encoding: 4_usize];
    msg_send![string, autorelease]
}

pub unsafe fn string(object: Id) -> String {
    if object.is_null() {
        return String::new();
    }
    let bytes: *const u8 = msg_send![object, UTF8String];
    let len: usize = msg_send![object, lengthOfBytesUsingEncoding: 4_usize];
    if bytes.is_null() {
        return String::new();
    }
    String::from_utf8_lossy(std::slice::from_raw_parts(bytes, len)).into_owned()
}

pub struct Owned(Id);

impl Owned {
    pub unsafe fn take(object: Id) -> Self {
        assert!(!object.is_null());
        Self(object)
    }

    pub unsafe fn retain(object: Id) -> Self {
        Self::take(msg_send![object, retain])
    }
}

impl Deref for Owned {
    type Target = Id;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        unsafe {
            let _: () = msg_send![self.0, release];
        }
    }
}

pub unsafe fn view(class: &Class, frame: Rect) -> Owned {
    let object: Id = msg_send![class, alloc];
    Owned::take(msg_send![object, initWithFrame: frame])
}

pub unsafe fn set_frame(view: Id, frame: Rect, mask: usize) {
    let _: () = msg_send![view, setFrame: frame];
    let _: () = msg_send![view, setAutoresizingMask: mask];
}

pub unsafe fn add(parent: Id, child: Id) {
    let _: () = msg_send![parent, addSubview: child];
}

pub unsafe fn label(title: &str, frame: Rect) -> Owned {
    let label: Id = msg_send![class!(NSTextField), labelWithString: ns(title)];
    let label = Owned::retain(label);
    let _: () = msg_send![*label, setLineBreakMode: 4_usize];
    set_frame(*label, frame, 0);
    label
}

pub unsafe fn button(target: Id, title: &str, tag: isize, frame: Rect) -> Owned {
    let button: Id = msg_send![class!(NSButton), buttonWithTitle: ns(title) target: target action: sel!(perform:)];
    let button = Owned::retain(button);
    let _: () = msg_send![*button, setTag: tag];
    let _: () = msg_send![*button, setBezelStyle: 11_usize];
    let _: () = msg_send![*button, setControlSize: 1_usize];
    set_frame(*button, frame, 0);
    button
}

pub unsafe fn color(hex: &str) -> Option<Id> {
    let value = u32::from_str_radix(hex.strip_prefix('#')?, 16).ok()?;
    if hex.len() != 7 {
        return None;
    }
    let channel = |shift| ((value >> shift) & 255_u32) as f64 / 255.0;
    Some(
        msg_send![class!(NSColor), colorWithSRGBRed: channel(16) green: channel(8) blue: channel(0) alpha: 1.0_f64],
    )
}

pub unsafe fn panel_files(folders: bool, multiple: bool) -> Vec<PathBuf> {
    let panel: Id = msg_send![class!(NSOpenPanel), openPanel];
    let _: () = msg_send![panel, setCanChooseFiles: !folders];
    let _: () = msg_send![panel, setCanChooseDirectories: folders];
    let _: () = msg_send![panel, setAllowsMultipleSelection: multiple];
    let response: isize = msg_send![panel, runModal];
    if response != 1 {
        return Vec::new();
    }
    let urls: Id = msg_send![panel, URLs];
    paths(urls)
}

pub unsafe fn paths(urls: Id) -> Vec<PathBuf> {
    let count: usize = msg_send![urls, count];
    (0..count)
        .filter_map(|index| {
            let url: Id = msg_send![urls, objectAtIndex: index];
            let path: *const std::ffi::c_char = msg_send![url, fileSystemRepresentation];
            if path.is_null() {
                return None;
            }
            use std::os::unix::ffi::OsStrExt;
            Some(PathBuf::from(std::ffi::OsStr::from_bytes(
                CStr::from_ptr(path).to_bytes(),
            )))
        })
        .collect()
}

pub unsafe fn clipboard() -> Id {
    msg_send![class!(NSPasteboard), generalPasteboard]
}

pub unsafe fn copy(text: &str) {
    let clipboard = clipboard();
    let _: isize = msg_send![clipboard, clearContents];
    let _: bool = msg_send![clipboard, setString: ns(text) forType: ns("public.utf8-plain-text")];
}

pub unsafe fn message(title: &str, reason: &str) {
    dialog(title, reason, &["OK"], null_mut());
}

pub unsafe fn dialog(title: &str, reason: &str, buttons: &[&str], accessory: Id) -> isize {
    let alert = Owned::take(msg_send![class!(NSAlert), new]);
    let _: () = msg_send![*alert, setMessageText: ns(title)];
    let _: () = msg_send![*alert, setInformativeText: ns(reason)];
    if !accessory.is_null() {
        let _: () = msg_send![*alert, setAccessoryView: accessory];
    }
    for title in buttons {
        let _: Id = msg_send![*alert, addButtonWithTitle: ns(title)];
    }
    let result: isize = msg_send![*alert, runModal];
    result - 1000
}

pub unsafe fn ask(title: &str, value: &str) -> Option<String> {
    ask_for(title, "", value, false)
}

pub unsafe fn ask_for(title: &str, help: &str, value: &str, multiline: bool) -> Option<String> {
    let field = view(
        class!(NSTextField),
        Rect::new(0.0, 0.0, 420.0, if multiline { 135.0 } else { 24.0 }),
    );
    let _: () = msg_send![*field, setStringValue: ns(value)];
    let _: () = msg_send![*field, setUsesSingleLineMode: !multiline];
    let _: () = msg_send![*field, setMaximumNumberOfLines: if multiline { 0_isize } else { 1 }];
    (dialog(title, help, &["OK", "Cancel"], *field) == 0).then(|| {
        let text: Id = msg_send![*field, stringValue];
        string(text)
    })
}

pub unsafe fn choose(title: &str, choices: &[String]) -> Option<usize> {
    let popup = view(class!(NSPopUpButton), Rect::new(0.0, 0.0, 475.0, 28.0));
    for choice in choices {
        let _: () = msg_send![*popup, addItemWithTitle: ns(choice)];
    }
    if !choices.is_empty() && dialog(title, "", &["OK", "Cancel"], *popup) == 0 {
        let choice: isize = msg_send![*popup, indexOfSelectedItem];
        usize::try_from(choice).ok()
    } else {
        None
    }
}

unsafe impl objc::Encode for Range {
    fn encode() -> objc::Encoding {
        unsafe { objc::Encoding::from_str("{_NSRange=QQ}") }
    }
}

pub unsafe fn clip_to_bounds(view: Id) {
    let supported: bool = msg_send![view, respondsToSelector: sel!(setClipsToBounds:)];
    if supported {
        let _: () = msg_send![view, setClipsToBounds: true];
    }
}
