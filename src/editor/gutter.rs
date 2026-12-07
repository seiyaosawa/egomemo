use crate::native::{self, Id, Owned, Point, Range, Rect, Size};
use objc::{
    declare::ClassDecl,
    runtime::{Class, Object, Sel},
};
use std::{ffi::c_void, ptr::null_mut, sync::OnceLock};

unsafe impl objc::Encode for Rect {
    fn encode() -> objc::Encoding {
        unsafe { objc::Encoding::from_str("{CGRect={CGPoint=dd}{CGSize=dd}}") }
    }
}

struct Lines {
    offsets: Vec<usize>,
    length: usize,
}

impl Lines {
    fn new(text: &str) -> Self {
        let mut offsets = vec![0];
        let mut length = 0;
        let mut chars = text.chars().peekable();
        while let Some(character) = chars.next() {
            length += character.len_utf16();
            if character == '\n' || (character == '\r' && chars.peek() != Some(&'\n')) {
                offsets.push(length);
            }
        }
        Self { offsets, length }
    }
}

fn class() -> &'static Class {
    static CLASS: OnceLock<&'static Class> = OnceLock::new();
    CLASS.get_or_init(|| unsafe {
        let mut declaration =
            ClassDecl::new("MemoWorkspaceLineNumbers", class!(NSRulerView)).unwrap();
        declaration.add_ivar::<*mut c_void>("lineIndex");
        declaration.add_method(sel!(dealloc), dealloc as extern "C" fn(&mut Object, Sel));
        declaration.add_method(
            sel!(isFlipped),
            flipped as extern "C" fn(&Object, Sel) -> bool,
        );
        declaration.add_method(
            sel!(drawHashMarksAndLabelsInRect:),
            draw as extern "C" fn(&Object, Sel, Rect),
        );
        declaration.register()
    })
}

pub(super) unsafe fn install(scroll: Id, editor: Id, content: &str) {
    let ruler: Id = msg_send![class(), alloc];
    let ruler = Owned::take(msg_send![ruler, initWithScrollView: scroll orientation: 1_usize]);
    (&mut **ruler).set_ivar(
        "lineIndex",
        Box::into_raw(Box::new(Lines::new(content))).cast::<c_void>(),
    );
    let _: () = msg_send![*ruler, setRuleThickness: 34.0_f64];
    native::clip_to_bounds(*ruler);
    let _: () = msg_send![*ruler, setClientView: editor];
    let _: () = msg_send![scroll, setVerticalRulerView: *ruler];
    let _: () = msg_send![scroll, setHasVerticalRuler: true];
    let _: () = msg_send![scroll, setRulersVisible: true];
}

pub(super) unsafe fn refresh(editor: Id, content: &str) {
    let scroll: Id = msg_send![editor, enclosingScrollView];
    if scroll.is_null() {
        return;
    }
    let visible: bool = msg_send![scroll, hasVerticalRuler];
    if !visible {
        return;
    }
    let ruler: Id = msg_send![scroll, verticalRulerView];
    if !ruler.is_null() {
        let index: *mut c_void = *(&*ruler).get_ivar("lineIndex");
        *index.cast::<Lines>() = Lines::new(content);
        let _: () = msg_send![ruler, setNeedsDisplay: true];
    }
}

extern "C" fn dealloc(this: &mut Object, _: Sel) {
    unsafe {
        let index: *mut c_void = *this.get_ivar("lineIndex");
        if !index.is_null() {
            drop(Box::from_raw(index.cast::<Lines>()));
        }
        let _: () = msg_send![super(this, class!(NSRulerView)), dealloc];
    }
}

extern "C" fn flipped(_: &Object, _: Sel) -> bool {
    true
}

extern "C" fn draw(this: &Object, _: Sel, rect: Rect) {
    unsafe {
        let index: *mut c_void = *this.get_ivar("lineIndex");
        let Some(lines) = index.cast::<Lines>().as_ref() else {
            return;
        };
        let editor: Id = msg_send![this, clientView];
        let scroll: Id = msg_send![this, scrollView];
        if editor.is_null() || scroll.is_null() {
            return;
        }

        let background: Id = msg_send![editor, backgroundColor];
        let _: () = msg_send![background, setFill];
        let bounds: Rect = msg_send![this, bounds];
        let _: () = msg_send![class!(NSBezierPath), fillRect: bounds];
        let layout: Id = msg_send![editor, layoutManager];
        let container: Id = msg_send![editor, textContainer];
        if layout.is_null() || container.is_null() {
            return;
        }

        let visible: Rect = msg_send![scroll, documentVisibleRect];
        let origin: Point = msg_send![editor, textContainerOrigin];
        let view = Rect::new(
            visible.origin.x - origin.x,
            (visible.origin.y - origin.y).max(0.0),
            visible.size.width,
            visible.size.height,
        );
        let glyphs: Range =
            msg_send![layout, glyphRangeForBoundingRect: view inTextContainer: container];
        let chars: Range = msg_send![layout, characterRangeForGlyphRange: glyphs actualGlyphRange: null_mut::<Range>()];
        let first = lines
            .offsets
            .partition_point(|&position| position <= chars.location)
            .saturating_sub(1);
        let last = chars.location.saturating_add(chars.length);

        let size = 10.0_f64;
        let font: Id =
            msg_send![class!(NSFont), monospacedDigitSystemFontOfSize: size weight: 0.0_f64];
        let color: Id = msg_send![editor, textColor];
        let values = [font, color];
        let keys = [native::ns("NSFont"), native::ns("NSColor")];
        let attributes: Id = msg_send![class!(NSDictionary), dictionaryWithObjects: values.as_ptr() forKeys: keys.as_ptr() count: values.len()];
        let bounds: Rect = msg_send![this, bounds];
        let ruler = std::ptr::from_ref(this).cast_mut();
        for (index, &start) in lines.offsets.iter().enumerate().skip(first) {
            if start > last {
                break;
            }
            let fragment: Rect = if start < lines.length {
                let glyph: usize = msg_send![layout, glyphIndexForCharacterAtIndex: start];
                msg_send![layout, lineFragmentRectForGlyphAtIndex: glyph effectiveRange: null_mut::<Range>()]
            } else {
                msg_send![layout, extraLineFragmentRect]
            };
            let position: Point = msg_send![editor, convertPoint: Point {
                x: 0.0, y: fragment.origin.y + origin.y + ((fragment.size.height - size) / 2.0).max(0.0),
            } toView: ruler];
            if position.y < rect.origin.y - size || position.y > rect.origin.y + rect.size.height {
                continue;
            }
            let number = native::ns(&(index + 1).to_string());
            let measured: Size = msg_send![number, sizeWithAttributes: attributes];
            let point = Point {
                x: bounds.size.width - measured.width - 8.0,
                y: position.y,
            };
            let _: () = msg_send![number, drawAtPoint: point withAttributes: attributes];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexes_physical_lines_in_utf16() {
        let indexes = Lines::new("😀\r\n日本\nlast\r");
        assert_eq!(indexes.offsets, [0, 4, 7, 12]);
        assert_eq!(indexes.length, 12);
    }
}
