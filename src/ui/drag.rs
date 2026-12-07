use crate::{
    native::{self, ns, string, view, Id, Owned, Point, Rect},
    workspace::Edge,
};
use objc::{
    declare::ClassDecl,
    runtime::{Class, Object, Protocol, Sel},
};
use std::{ffi::c_void, ptr::null_mut, sync::OnceLock};

const PANE_TYPE: &str = "io.github.seiyaosawa.egomemo.pane";
const FILE_TYPE: &str = "public.file-url";
const INDICATOR: &str = "egomemoDropIndicator";
const START_X: &str = "egomemoDragStartX";
const START_Y: &str = "egomemoDragStartY";
const DRAGGING: &str = "egomemoDragging";
const MOVE: usize = 16;
const COPY: usize = 1;

#[link(name = "AppKit", kind = "framework")]
extern "C" {
    static NSPasteboardURLReadingFileURLsOnlyKey: *mut Object;
}

pub(super) unsafe fn target_view(frame: Rect, pane: &str) -> Owned {
    let holder = view(target_class(), frame);
    set_pane(*holder, pane);
    register(*holder, !pane.is_empty());
    holder
}

pub(super) unsafe fn title(frame: Rect, pane: &str, label: &str) -> Owned {
    let title = view(title_class(), frame);
    let _: () = msg_send![*title, setStringValue: ns(label)];
    let _: () = msg_send![*title, setEditable: false];
    let _: () = msg_send![*title, setSelectable: false];
    let _: () = msg_send![*title, setBezeled: false];
    let _: () = msg_send![*title, setBordered: false];
    let _: () = msg_send![*title, setDrawsBackground: false];
    let _: () = msg_send![*title, setLineBreakMode: 4_usize];
    let _: () = msg_send![*title, setToolTip: ns(label)];
    set_pane(*title, pane);
    register(*title, true);
    title
}

pub(super) unsafe fn set_pane(button: Id, pane: &str) {
    let _: () = msg_send![button, setIdentifier: ns(pane)];
}

pub(super) unsafe fn pane_for(sender: Id) -> Option<String> {
    if sender.is_null() {
        return None;
    }
    let responds: bool = msg_send![sender, respondsToSelector: sel!(identifier)];
    if !responds {
        return None;
    }
    let identifier: Id = msg_send![sender, identifier];
    let pane = string(identifier);
    (!pane.is_empty()).then_some(pane)
}

unsafe fn register(view: Id, panes: bool) {
    let types: Id = msg_send![class!(NSMutableArray), arrayWithObject: ns(FILE_TYPE)];
    if panes {
        let _: () = msg_send![types, addObject: ns(PANE_TYPE)];
    }
    let _: () = msg_send![view, registerForDraggedTypes: types];
}

fn target_class() -> &'static Class {
    static CLASS: OnceLock<&'static Class> = OnceLock::new();
    CLASS.get_or_init(|| {
        let mut class = ClassDecl::new("EgomemoPaneDropView", class!(NSView)).unwrap();
        class.add_ivar::<Id>(INDICATOR);
        unsafe { add_destination(&mut class) };
        class.register()
    })
}

fn title_class() -> &'static Class {
    static CLASS: OnceLock<&'static Class> = OnceLock::new();
    CLASS.get_or_init(|| {
        let mut class = ClassDecl::new("EgomemoPaneTitle", class!(NSTextField)).unwrap();
        class.add_ivar::<f64>(START_X);
        class.add_ivar::<f64>(START_Y);
        class.add_ivar::<bool>(DRAGGING);
        unsafe {
            if let Some(protocol) = Protocol::get("NSDraggingSource") {
                class.add_protocol(protocol);
            }
            add_destination(&mut class);
            class.add_method(
                sel!(mouseDown:),
                mouse_down as extern "C" fn(&mut Object, Sel, Id),
            );
            class.add_method(
                sel!(mouseDragged:),
                mouse_dragged as extern "C" fn(&mut Object, Sel, Id),
            );
            class.add_method(sel!(mouseUp:), mouse_up as extern "C" fn(&Object, Sel, Id));
            class.add_method(
                sel!(draggingSession:sourceOperationMaskForDraggingContext:),
                source_operation as extern "C" fn(&Object, Sel, Id, isize) -> usize,
            );
        }
        class.register()
    })
}

unsafe fn add_destination(class: &mut ClassDecl) {
    if let Some(protocol) = Protocol::get("NSDraggingDestination") {
        class.add_protocol(protocol);
    }
    class.add_method(
        sel!(draggingEntered:),
        dragging as extern "C" fn(&Object, Sel, Id) -> usize,
    );
    class.add_method(
        sel!(draggingUpdated:),
        dragging as extern "C" fn(&Object, Sel, Id) -> usize,
    );
    class.add_method(
        sel!(draggingExited:),
        dragging_done as extern "C" fn(&Object, Sel, Id),
    );
    class.add_method(
        sel!(concludeDragOperation:),
        dragging_done as extern "C" fn(&Object, Sel, Id),
    );
    class.add_method(
        sel!(prepareForDragOperation:),
        prepare as extern "C" fn(&Object, Sel, Id) -> bool,
    );
    class.add_method(
        sel!(performDragOperation:),
        dropped as extern "C" fn(&Object, Sel, Id) -> bool,
    );
}

extern "C" fn mouse_down(object: &mut Object, _: Sel, event: Id) {
    unsafe {
        let point: Point = msg_send![event, locationInWindow];
        object.set_ivar(START_X, point.x);
        object.set_ivar(START_Y, point.y);
        object.set_ivar(DRAGGING, false);
    }
}

extern "C" fn mouse_dragged(object: &mut Object, _: Sel, event: Id) {
    unsafe {
        if *object.get_ivar::<bool>(DRAGGING) {
            return;
        }
        let point: Point = msg_send![event, locationInWindow];
        let dx = point.x - object.get_ivar::<f64>(START_X);
        let dy = point.y - object.get_ivar::<f64>(START_Y);
        if dx.hypot(dy) < 4.0 {
            return;
        }
        let Some(pane) = pane_for(object as Id) else {
            return;
        };
        object.set_ivar(DRAGGING, true);
        let source = object as Id;
        let board = Owned::take(msg_send![class!(NSPasteboardItem), new]);
        let _: bool = msg_send![*board, setString: ns(&pane) forType: ns(PANE_TYPE)];
        let item: Id = msg_send![class!(NSDraggingItem), alloc];
        let item = Owned::take(msg_send![item, initWithPasteboardWriter: *board]);
        let bounds: Rect = msg_send![source, bounds];
        let image = drag_image(source, bounds);
        let image = image.as_ref().map_or(null_mut(), |image| **image);
        let _: () = msg_send![*item, setDraggingFrame: bounds contents: image];
        let items: Id = msg_send![class!(NSArray), arrayWithObject: *item];
        let _: Id =
            msg_send![source, beginDraggingSessionWithItems: items event: event source: source];
    }
}

unsafe fn drag_image(source: Id, bounds: Rect) -> Option<Owned> {
    let bitmap: Id = msg_send![source, bitmapImageRepForCachingDisplayInRect: bounds];
    if bitmap.is_null() {
        return None;
    }
    let _: () = msg_send![source, cacheDisplayInRect: bounds toBitmapImageRep: bitmap];
    let image: Id = msg_send![class!(NSImage), alloc];
    let image = Owned::take(msg_send![image, initWithSize: bounds.size]);
    let _: () = msg_send![*image, addRepresentation: bitmap];
    Some(image)
}

extern "C" fn mouse_up(object: &Object, _: Sel, _: Id) {
    unsafe {
        if *object.get_ivar::<bool>(DRAGGING) {
            return;
        }
        let view = id(object);
        if let Some(pane) = pane_for(view) {
            let window: Id = msg_send![view, window];
            crate::with_app(|app| app.select_pane(window, &pane));
        }
    }
}

extern "C" fn source_operation(_: &Object, _: Sel, _: Id, context: isize) -> usize {
    if context == 1 {
        MOVE
    } else {
        0
    }
}

fn id(object: &Object) -> Id {
    (object as *const Object).cast_mut()
}

unsafe fn holder(object: &Object) -> Id {
    let mut view = id(object);
    while !view.is_null() {
        let is_holder: bool = msg_send![view, isKindOfClass: target_class()];
        if is_holder {
            return view;
        }
        view = msg_send![view, superview];
    }
    null_mut()
}

enum Drop {
    Pane {
        from: String,
        to: String,
        edge: Option<Edge>,
    },
    Files {
        to: String,
        board: Id,
    },
}

unsafe fn incoming(target: Id, info: Id) -> Option<Drop> {
    if target.is_null() || info.is_null() {
        return None;
    }
    let to = pane_for(target).unwrap_or_default();
    let source: Id = msg_send![info, draggingSource];
    let native_title = !source.is_null() && msg_send![source, isKindOfClass: title_class()];
    if native_title {
        let from = pane_for(source)?;
        let window: Id = msg_send![target, window];
        let source_window: Id = msg_send![source, window];
        if from == to || to.is_empty() || source_window != window || window.is_null() {
            return None;
        }
        let point: Point = msg_send![info, draggingLocation];
        let point: Point = msg_send![target, convertPoint: point fromView: null_mut::<Object>()];
        let bounds: Rect = msg_send![target, bounds];
        return Some(Drop::Pane {
            from,
            to,
            edge: drop_edge(point, bounds),
        });
    }
    let board: Id = msg_send![info, draggingPasteboard];
    if board.is_null() {
        return None;
    }
    let (classes, options) = file_reader();
    let files: bool = msg_send![board, canReadObjectForClasses: classes options: options];
    files.then_some(Drop::Files { to, board })
}

unsafe fn file_reader() -> (Id, Id) {
    let classes: Id = msg_send![class!(NSArray), arrayWithObject: class!(NSURL)];
    let yes: Id = msg_send![class!(NSNumber), numberWithBool: true];
    let options: Id = msg_send![class!(NSDictionary), dictionaryWithObject: yes forKey: NSPasteboardURLReadingFileURLsOnlyKey];
    (classes, options)
}

extern "C" fn prepare(object: &Object, _: Sel, info: Id) -> bool {
    unsafe { incoming(holder(object), info).is_some() }
}

extern "C" fn dragging(object: &Object, _: Sel, info: Id) -> usize {
    unsafe {
        let target = holder(object);
        match incoming(target, info) {
            Some(Drop::Pane { edge, .. }) => {
                show_indicator(target, edge);
                MOVE
            }
            Some(Drop::Files { .. }) => {
                show_indicator(target, None);
                COPY
            }
            None => {
                clear_indicator(target);
                0
            }
        }
    }
}

extern "C" fn dragging_done(object: &Object, _: Sel, _: Id) {
    unsafe { clear_indicator(holder(object)) };
}

extern "C" fn dropped(object: &Object, _: Sel, info: Id) -> bool {
    unsafe {
        let target = holder(object);
        clear_indicator(target);
        let Some(drop) = incoming(target, info) else {
            return false;
        };
        let window: Id = msg_send![target, window];
        let _: Id = msg_send![id(object), retain];
        let _: Id = msg_send![id(object), autorelease];
        match drop {
            Drop::Pane { from, to, edge } => {
                crate::with_app(|app| app.drop_pane(window, &from, &to, edge)).is_some()
            }
            Drop::Files { to, board } => {
                let (classes, options) = file_reader();
                let urls: Id = msg_send![board, readObjectsForClasses: classes options: options];
                if urls.is_null() {
                    return false;
                }
                let files = native::paths(urls);
                !files.is_empty()
                    && crate::with_app(|app| app.drop_files(window, &to, &files)).is_some()
            }
        }
    }
}

fn drop_edge(point: Point, bounds: Rect) -> Option<Edge> {
    if bounds.size.width <= 0.0 || bounds.size.height <= 0.0 {
        return None;
    }
    let x = (point.x - bounds.origin.x) / bounds.size.width;
    let y = (point.y - bounds.origin.y) / bounds.size.height;
    [
        (x, Edge::Left),
        (1.0 - x, Edge::Right),
        (y, Edge::Bottom),
        (1.0 - y, Edge::Top),
    ]
    .into_iter()
    .filter(|(distance, _)| *distance < 0.24)
    .min_by(|(left, _), (right, _)| left.total_cmp(right))
    .map(|(_, edge)| edge)
}

unsafe fn show_indicator(target: Id, edge: Option<Edge>) {
    let bounds: Rect = msg_send![target, bounds];
    let (width, height) = (bounds.size.width, bounds.size.height);
    let section = match edge {
        Some(Edge::Left) => Rect::new(0.0, 0.0, width / 2.0, height),
        Some(Edge::Right) => Rect::new(width / 2.0, 0.0, width / 2.0, height),
        Some(Edge::Top) => Rect::new(0.0, height / 2.0, width, height / 2.0),
        Some(Edge::Bottom) => Rect::new(0.0, 0.0, width, height / 2.0),
        None => bounds,
    };
    let frame = Rect::new(
        section.origin.x + 3.0,
        section.origin.y + 3.0,
        (section.size.width - 6.0).max(0.0),
        (section.size.height - 6.0).max(0.0),
    );
    let indicator: Id = *(*target).get_ivar(INDICATOR);
    if !indicator.is_null() {
        let _: () = msg_send![indicator, setFrame: frame];
        return;
    }
    let indicator = view(class!(NSView), frame);
    let _: () = msg_send![*indicator, setWantsLayer: true];
    let layer: Id = msg_send![*indicator, layer];
    let accent: Id = msg_send![class!(NSColor), controlAccentColor];
    let fill: Id = msg_send![accent, colorWithAlphaComponent: 0.18_f64];
    let border: *mut c_void = msg_send![accent, CGColor];
    let fill: *mut c_void = msg_send![fill, CGColor];
    let _: () = msg_send![layer, setBackgroundColor: fill];
    let _: () = msg_send![layer, setBorderColor: border];
    let _: () = msg_send![layer, setBorderWidth: 2.0_f64];
    let _: () = msg_send![layer, setCornerRadius: 5.0_f64];
    let _: () = msg_send![target, addSubview: *indicator positioned: 1_isize relativeTo: null_mut::<Object>()];
    (*target).set_ivar(INDICATOR, *indicator);
}

unsafe fn clear_indicator(target: Id) {
    if target.is_null() {
        return;
    }
    let indicator: Id = *(*target).get_ivar(INDICATOR);
    if !indicator.is_null() {
        (*target).set_ivar(INDICATOR, null_mut::<Object>());
        let _: () = msg_send![indicator, removeFromSuperview];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_nearest_pane_edge_to_split_and_center_to_swap() {
        let bounds = Rect::new(0.0, 0.0, 360.0, 200.0);
        assert!(matches!(
            drop_edge(Point { x: 3.0, y: 190.0 }, bounds),
            Some(Edge::Left)
        ));
        assert!(matches!(
            drop_edge(Point { x: 325.0, y: 130.0 }, bounds),
            Some(Edge::Right)
        ));
        assert!(matches!(
            drop_edge(Point { x: 150.0, y: 199.0 }, bounds),
            Some(Edge::Top)
        ));
        assert!(matches!(
            drop_edge(Point { x: 150.0, y: 3.0 }, bounds),
            Some(Edge::Bottom)
        ));
        assert!(drop_edge(Point { x: 170.0, y: 100.0 }, bounds).is_none());
    }
}
