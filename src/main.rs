#![allow(unexpected_cfgs)]

#[macro_use]
extern crate objc;

mod editor;
mod library;
mod native;
mod previews;
mod terminal;
mod ui;
mod workspace;

use crate::{
    library::{Kind, Library},
    native::{Id, Range},
    ui::{App, Command},
};
use objc::{
    declare::ClassDecl,
    runtime::{Object, Sel},
};
use std::{cell::RefCell, path::PathBuf, ptr::null_mut};

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static OPEN_FILES: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
}

fn with_app<T>(use_app: impl FnOnce(&mut App) -> T) -> Option<T> {
    APP.with(|slot| {
        let mut slot = slot.try_borrow_mut().ok()?;
        Some(use_app(slot.as_mut()?))
    })
}

pub fn open_preview_link(path: PathBuf, passage: Option<(usize, String)>) {
    with_app(|app| unsafe {
        let path = if path.is_absolute() {
            path
        } else {
            app.library.root.join(path)
        };
        if app.library.check_file(&path).is_ok() {
            app.open_link(path, passage);
        }
    });
}

pub fn paste_note_link(editor: &mut Object, raw: &str) -> bool {
    let replacement = with_app(|app| unsafe { app.note_link_replacement(editor, raw) }).flatten();
    if let Some(replacement) = replacement {
        unsafe {
            let selection: Range = msg_send![editor, selectedRange];
            let replacement = native::ns(&replacement);
            let _: () = msg_send![editor, insertText: replacement replacementRange: selection];
        }
        true
    } else {
        false
    }
}

extern "C" fn finished(this: &mut Object, _: Sel, _: Id) {
    unsafe {
        if let Err(error) = launch(this as *mut Object) {
            native::message("Memo Workspace", &error.to_string());
            let app: Id = msg_send![class!(NSApplication), sharedApplication];
            let _: () = msg_send![app, terminate: null_mut::<Object>()];
        }
    }
}

unsafe fn launch(delegate: Id) -> std::io::Result<()> {
    let profile = match std::env::var_os("EGOMEMO_PROFILE") {
        Some(profile) => PathBuf::from(profile),
        None => {
            let running: Id = msg_send![class!(NSRunningApplication), runningApplicationsWithBundleIdentifier: native::ns("io.github.seiyaosawa.egomemo")];
            let count: usize = msg_send![running, count];
            if count != 0 {
                return Err(std::io::Error::other("既存の egomemo を終了してから Memo Workspace を開いてください。\nQuit egomemo before opening Memo Workspace."));
            }
            let home = std::env::var_os("HOME")
                .ok_or_else(|| std::io::Error::other("HOME is unavailable"))?;
            PathBuf::from(home).join("Library/Application Support/egomemo")
        }
    };
    let library = Library::open(&profile)?;
    let mut app = App::new(library, delegate);
    app.restore()?;
    APP.with(|slot| *slot.borrow_mut() = Some(app));
    let application: Id = msg_send![class!(NSApplication), sharedApplication];
    let _: () = msg_send![application, activateIgnoringOtherApps: true];
    let _: Id = msg_send![class!(NSTimer), scheduledTimerWithTimeInterval: 0.05_f64 target: delegate selector: sel!(tick:) userInfo: null_mut::<Object>() repeats: true];
    let files = OPEN_FILES.with(|files| std::mem::take(&mut *files.borrow_mut()));
    if !files.is_empty() {
        with_app(|app| app.import_paths(None, &files));
    }
    Ok(())
}

extern "C" fn opened(_: &Object, _: Sel, sender: Id, filenames: Id) {
    unsafe {
        let count: usize = msg_send![filenames, count];
        let files: Vec<_> = (0..count)
            .map(|index| {
                let path: Id = msg_send![filenames, objectAtIndex: index];
                PathBuf::from(native::string(path))
            })
            .filter(|path| path.is_dir() || Kind::of(path) != Kind::Unsupported)
            .collect();
        if with_app(|app| app.import_paths(None, &files)).is_none() {
            OPEN_FILES.with(|queue| queue.borrow_mut().extend(files));
        }
        let _: () = msg_send![sender, replyToOpenOrPrint: 0_usize];
    }
}

extern "C" fn perform(_: &Object, _: Sel, sender: Id) {
    unsafe {
        let tag: isize = msg_send![sender, tag];
        with_app(|app| app.handle_sender(sender, tag));
    }
}

extern "C" fn tick(_: &Object, _: Sel, _: Id) {
    with_app(|app| unsafe {
        let files = OPEN_FILES.with(|queue| std::mem::take(&mut *queue.borrow_mut()));
        if !files.is_empty() {
            app.import_paths(None, &files);
        }
        app.tick();
    });
}

extern "C" fn changed(_: &Object, _: Sel, notification: Id) {
    unsafe {
        let editor: Id = msg_send![notification, object];
        with_app(|app| app.editor_changed(editor));
    }
}

extern "C" fn focussed(_: &Object, _: Sel, notification: Id) {
    unsafe {
        let editor: Id = msg_send![notification, object];
        with_app(|app| app.editor_focussed(editor));
    }
}

extern "C" fn composed(_: &Object, _: Sel, editor: Id, command: Sel) -> bool {
    unsafe { with_app(|app| app.editor_command(editor, command)).unwrap_or(false) }
}

extern "C" fn window_event(_: &Object, _: Sel, notification: Id) {
    unsafe {
        let window: Id = msg_send![notification, object];
        with_app(|app| app.window_changed(window));
    }
}

extern "C" fn window_closing(_: &Object, _: Sel, notification: Id) {
    unsafe {
        let window: Id = msg_send![notification, object];
        with_app(|app| app.window_closing(window));
    }
}

extern "C" fn split_resized(_: &Object, _: Sel, notification: Id) {
    unsafe {
        let split: Id = msg_send![notification, object];
        with_app(|app| app.split_resized(split));
    }
}

extern "C" fn quitting(_: &Object, _: Sel, _: Id) -> usize {
    unsafe { with_app(|app| app.quitting()).unwrap_or(true) as usize }
}

extern "C" fn reopen(_: &Object, _: Sel, _: Id, has_windows: bool) -> bool {
    if !has_windows {
        with_app(|app| unsafe { app.invoke(Command::NewWindow) });
    }
    true
}

fn main() {
    unsafe {
        let pool = native::Owned::take(msg_send![class!(NSAutoreleasePool), new]);
        let app: Id = msg_send![class!(NSApplication), sharedApplication];
        let _: bool = msg_send![app, setActivationPolicy: 0_isize];
        let mut declaration = ClassDecl::new("MemoWorkspaceAppDelegate", class!(NSObject)).unwrap();
        declaration.add_method(
            sel!(applicationDidFinishLaunching:),
            finished as extern "C" fn(&mut Object, Sel, Id),
        );
        declaration.add_method(
            sel!(application:openFiles:),
            opened as extern "C" fn(&Object, Sel, Id, Id),
        );
        declaration.add_method(
            sel!(applicationShouldTerminate:),
            quitting as extern "C" fn(&Object, Sel, Id) -> usize,
        );
        declaration.add_method(
            sel!(applicationShouldHandleReopen:hasVisibleWindows:),
            reopen as extern "C" fn(&Object, Sel, Id, bool) -> bool,
        );
        declaration.add_method(sel!(perform:), perform as extern "C" fn(&Object, Sel, Id));
        declaration.add_method(sel!(tick:), tick as extern "C" fn(&Object, Sel, Id));
        declaration.add_method(
            sel!(textDidChange:),
            changed as extern "C" fn(&Object, Sel, Id),
        );
        declaration.add_method(
            sel!(textDidBeginEditing:),
            focussed as extern "C" fn(&Object, Sel, Id),
        );
        declaration.add_method(
            sel!(textView:doCommandBySelector:),
            composed as extern "C" fn(&Object, Sel, Id, Sel) -> bool,
        );
        declaration.add_method(
            sel!(windowDidMove:),
            window_event as extern "C" fn(&Object, Sel, Id),
        );
        declaration.add_method(
            sel!(windowDidResize:),
            window_event as extern "C" fn(&Object, Sel, Id),
        );
        declaration.add_method(
            sel!(windowWillClose:),
            window_closing as extern "C" fn(&Object, Sel, Id),
        );
        declaration.add_method(
            sel!(splitViewDidResizeSubviews:),
            split_resized as extern "C" fn(&Object, Sel, Id),
        );
        let delegate = native::Owned::take(msg_send![declaration.register(), new]);
        let _: () = msg_send![app, setDelegate: *delegate];
        let _: () = msg_send![app, run];
        drop(delegate);
        drop(pool);
    }
}
