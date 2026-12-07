mod html;
mod structured;

use crate::{
    library::{Kind, Library},
    native::{ns, string, Owned, Point, Rect, Size},
    open_preview_link,
};
use block::{Block, ConcreteBlock};
use objc::{
    class,
    declare::ClassDecl,
    msg_send,
    runtime::{Class, Object, Sel, BOOL, NO, YES},
    sel, sel_impl,
};
use std::{cell::RefCell, ffi::c_void, fs, path::Path, ptr::null_mut, sync::OnceLock};

#[link(name = "WebKit", kind = "framework")]
extern "C" {}

#[link(name = "PDFKit", kind = "framework")]
extern "C" {}

type Id = *mut Object;
const NIL: Id = null_mut();
const BASE: Rect = Rect {
    origin: Point { x: 0., y: 0. },
    size: Size {
        width: 650.,
        height: 450.,
    },
};
const CONTROL_ROW_HEIGHT: f64 = 35.0;
const PREVIEW_TOOLBAR_HEIGHT: f64 = CONTROL_ROW_HEIGHT + 16.0;
const CHILD: Rect = Rect {
    origin: BASE.origin,
    size: Size {
        width: BASE.size.width,
        height: BASE.size.height - PREVIEW_TOOLBAR_HEIGHT,
    },
};
const TOOLBAR: Rect = Rect {
    origin: Point {
        x: 0.,
        y: CHILD.size.height,
    },
    size: Size {
        width: BASE.size.width,
        height: PREVIEW_TOOLBAR_HEIGHT,
    },
};
const RESIZE_BOTH: usize = 18;
const RESIZE_ACROSS_TOP: usize = 10;

#[repr(isize)]
#[derive(Clone, Copy)]
enum Control {
    ZoomOut,
    ZoomIn,
    Fit,
    Previous,
    Next,
    Thumbnails,
    Rotate,
    Search,
    Copy,
    Svg,
    Png,
}

#[derive(Clone)]
enum Payload {
    Document,
    Diagram {
        name: String,
        source: String,
        svg: String,
    },
    Image {
        format: &'static str,
        data: Vec<u8>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Surface {
    Pdf,
    Web,
    Image,
}

struct Viewer {
    viewport: Id,
    thumbnails: Id,
    surface: Surface,
    allow_links: bool,
    payload: RefCell<Payload>,
    passage: RefCell<Option<(usize, String)>>,
}

/// AppKit and WebKit views must be constructed on the main thread. The caller
/// owns the returned view and releases it after inserting it in a view hierarchy.
pub unsafe fn view(library: &Library, path: &Path, text: Option<&str>) -> Result<Id, String> {
    let kind = Kind::of(path);
    if kind == Kind::Pdf {
        return pdf(&library
            .read_bytes(path)
            .map_err(|error| error.to_string())?);
    }
    let bytes = match text {
        Some(text) => text.as_bytes().to_vec(),
        None => library
            .read_bytes(path)
            .map_err(|error| error.to_string())?,
    };
    if kind == Kind::Image {
        return image(path, bytes);
    }
    let (document, payload) = web_document(library, path, kind, bytes)?;
    web_view(&document, kind == Kind::Markdown, payload)
}

fn web_document(
    library: &Library,
    path: &Path,
    kind: Kind,
    bytes: Vec<u8>,
) -> Result<(String, Payload), String> {
    if kind == Kind::Svg {
        let uri = html::image_uri(path, &bytes).ok_or("Unknown image format.")?;
        let name = html::escape(&path.file_name().unwrap_or_default().to_string_lossy());
        let body = format!("<div class=image-space><img alt=\"{name}\" src=\"{uri}\"></div>");
        return Ok((html::document(&body), image_payload(path, bytes)));
    }
    let source = std::str::from_utf8(&bytes).map_err(|error| error.to_string())?;
    let standalone = match kind {
        Kind::Markdown => standalone_mermaid(source),
        Kind::Mermaid => Some(source),
        _ => None,
    };
    if let Some(source) = standalone {
        let name = path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let svg = html::diagram_svg(source)?;
        let uri = html::diagram_uri(&svg);
        let body = html::document(&format!(
            "<figure class=diagram-space><img alt=\"Mermaid diagram\" src=\"{uri}\"></figure>"
        ));
        return Ok((
            body,
            Payload::Diagram {
                name,
                source: source.into(),
                svg,
            },
        ));
    }
    let body = match kind {
        Kind::Html => html::static_report(source)?,
        Kind::Markdown => html::markdown(library, path, source),
        Kind::Json => structured::data_tree(source, false)?,
        Kind::Yaml => structured::data_tree(source, true)?,
        Kind::Csv => structured::table(source)?,
        Kind::Text => html::document(&format!("<pre>{}</pre>", html::escape(source))),
        _ => return Err("Unsupported file type.".into()),
    };
    Ok((body, Payload::Document))
}

pub unsafe fn refresh(view: Id, library: &Library, path: &Path, text: &str) {
    let state = viewer(&*view);
    if state.surface != Surface::Web {
        return;
    }
    let document = match web_document(library, path, Kind::of(path), text.as_bytes().to_vec()) {
        Ok((document, payload)) => {
            *state.payload.borrow_mut() = payload;
            document
        }
        Err(error) => {
            *state.payload.borrow_mut() = Payload::Document;
            html::document(&format!("<p>{}</p>", html::escape(&error)))
        }
    };
    let _: Id = msg_send![state.viewport, loadHTMLString: ns(&document) baseURL: NIL];
}

pub unsafe fn reveal_passage(view: Id, occurrence: usize, quote: &str) {
    let state = viewer(&*view);
    if state.surface != Surface::Web || quote.is_empty() || occurrence > 99 {
        return;
    }
    let loading: BOOL = msg_send![state.viewport, isLoading];
    if loading {
        *state.passage.borrow_mut() = Some((occurrence, quote.to_owned()));
    } else {
        find_web(state.viewport, occurrence, quote.to_owned());
    }
}

unsafe fn find_web(web: Id, remaining: usize, query: String) {
    let view = Owned::retain(web);
    let options: Id = msg_send![class!(WKFindConfiguration), new];
    let _: () = msg_send![options, setCaseSensitive: YES];
    let _: () = msg_send![options, setWraps: NO];
    let string = ns(&query);
    let finished = ConcreteBlock::new(move |result: Id| {
        let found: BOOL = msg_send![result, matchFound];
        if found && remaining > 0 {
            find_web(*view, remaining - 1, query.clone());
        }
    })
    .copy();
    let _: () = msg_send![web, findString: string withConfiguration: options completionHandler: &*finished as *const Block<(Id,), ()> as *const c_void];
    let _: () = msg_send![options, release];
}

fn standalone_mermaid(source: &str) -> Option<&str> {
    let source = source.trim();
    let (opening, rest) = source.split_once('\n')?;
    if !opening.trim_end().eq_ignore_ascii_case("```mermaid") {
        return None;
    }
    let (body, closing) = rest.rsplit_once('\n')?;
    if closing.trim() != "```" || body.lines().any(|line| line.trim() == "```") {
        return None;
    }
    Some(body)
}

unsafe fn viewer(root: &Object) -> &Viewer {
    let data = *root.get_ivar::<*mut c_void>("rustViewer");
    &*data.cast::<Viewer>()
}

extern "C" fn finished(root: &Object, _: Sel, web: Id, _: Id) {
    unsafe {
        if let Some((remaining, query)) = viewer(root).passage.borrow_mut().take() {
            find_web(web, remaining, query);
        }
    }
}

unsafe fn ns_data(data: &[u8]) -> Id {
    msg_send![class!(NSData), dataWithBytes: data.as_ptr().cast::<c_void>() length: data.len()]
}

fn viewer_class() -> &'static Class {
    static CLASS: OnceLock<&'static Class> = OnceLock::new();
    CLASS.get_or_init(|| unsafe {
        let mut class = ClassDecl::new("EgomemoNativePreview", class!(NSView))
            .expect("distinct native preview class");
        class.add_ivar::<*mut c_void>("rustViewer");
        class.add_method(
            sel!(dealloc),
            viewer_dealloc as extern "C" fn(&mut Object, Sel),
        );
        class.add_method(
            sel!(previewAction:),
            control as extern "C" fn(&mut Object, Sel, Id),
        );
        class.add_method(
            sel!(webView:decidePolicyForNavigationAction:decisionHandler:),
            navigate as extern "C" fn(&Object, Sel, Id, Id, *const c_void),
        );
        class.add_method(
            sel!(webView:didFinishNavigation:),
            finished as extern "C" fn(&Object, Sel, Id, Id),
        );
        class.add_method(
            sel!(PDFViewWillClickOnLink:withURL:),
            ignore_pdf_link as extern "C" fn(&Object, Sel, Id, Id),
        );
        class.register()
    })
}

extern "C" fn viewer_dealloc(root: &mut Object, _: Sel) {
    unsafe {
        let data = *root.get_ivar::<*mut c_void>("rustViewer");
        if !data.is_null() {
            drop(Box::from_raw(data.cast::<Viewer>()));
        }
        let _: () = msg_send![super(root, class!(NSView)), dealloc];
    }
}

extern "C" fn ignore_pdf_link(_: &Object, _: Sel, _: Id, _: Id) {}

extern "C" fn navigate(root: &Object, _: Sel, _: Id, action: Id, block: *const c_void) {
    unsafe {
        let decide = &*block.cast::<Block<(isize,), ()>>();
        let target: Id = msg_send![action, targetFrame];
        let request: Id = msg_send![action, request];
        let url: Id = msg_send![request, URL];
        if url.is_null() {
            decide.call((0,));
            return;
        }
        let url_text: Id = msg_send![url, absoluteString];
        let url_text = string(url_text);
        let navigation: isize = msg_send![action, navigationType];
        let (base, _) = url_text.split_once('#').unwrap_or((&url_text, ""));
        if !target.is_null() && matches!(base, "about:blank" | "about:srcdoc") {
            decide.call((1,));
            return;
        }
        let data = *root.get_ivar::<*mut c_void>("rustViewer");
        let allow_links = !data.is_null() && (*data.cast::<Viewer>()).allow_links;
        decide.call((0,));
        if !allow_links || navigation != 0 {
            return;
        }
        if let Some((path, passage)) = html::parse_note_url(&url_text) {
            open_preview_link(path, passage);
        } else if url_text.split_once(':').is_some_and(|(scheme, _)| {
            scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
        }) {
            let url: Id = msg_send![class!(NSURL), URLWithString: ns(&url_text)];
            if !url.is_null() {
                let workspace: Id = msg_send![class!(NSWorkspace), sharedWorkspace];
                let _: BOOL = msg_send![workspace, openURL: url];
            }
        }
    }
}

unsafe fn panel(state: Viewer, controls: &[(Control, &str)]) -> Id {
    let root: Id = msg_send![viewer_class(), alloc];
    let root: Id = msg_send![root, initWithFrame: BASE];
    let child = state.viewport;
    let _: () = msg_send![root, addSubview: child];
    let _: () = msg_send![child, setAutoresizingMask: RESIZE_BOTH];
    if !state.thumbnails.is_null() {
        let _: () = msg_send![root, addSubview: state.thumbnails];
    }
    (*root).set_ivar(
        "rustViewer",
        Box::into_raw(Box::new(state)).cast::<c_void>(),
    );

    let scroll: Id = msg_send![class!(NSScrollView), alloc];
    let scroll: Id = msg_send![scroll, initWithFrame: TOOLBAR];
    let _: () = msg_send![scroll, setHasHorizontalScroller: YES];
    let _: () = msg_send![scroll, setAutohidesScrollers: YES];
    let _: () = msg_send![scroll, setScrollerStyle: 1isize];
    let _: () = msg_send![scroll, setDrawsBackground: NO];
    let _: () = msg_send![scroll, setAutoresizingMask: RESIZE_ACROSS_TOP];

    let bar: Id = msg_send![class!(NSView), alloc];
    let bar: Id = msg_send![bar, initWithFrame: TOOLBAR];
    let mut x = 4.;
    for &(action, label) in controls {
        let item: Id = if matches!(action, Control::Search) {
            let field: Id = msg_send![class!(NSSearchField), alloc];
            let field: Id = msg_send![field, initWithFrame: Rect::new(x, 6., 160., 24.)];
            let _: () = msg_send![field, setPlaceholderString: ns("Find in PDF")];
            let _: () = msg_send![field, setSendsWholeSearchString: YES];
            field
        } else {
            let button: Id = msg_send![class!(NSButton), alloc];
            let button: Id = msg_send![button, initWithFrame: Rect::new(x, 5., 60., 25.)];
            let _: () = msg_send![button, setTitle: ns(label)];
            let _: () = msg_send![button, setBezelStyle: 1isize];
            let _: () = msg_send![button, setToolTip: ns(label)];
            let _: () = msg_send![button, sizeToFit];
            let mut frame: Rect = msg_send![button, frame];
            frame.origin.x = x;
            frame.origin.y = 6.;
            frame.size.width = frame.size.width.max(34.);
            let _: () = msg_send![button, setFrame: frame];
            button
        };
        let _: () = msg_send![item, setTag: action as isize];
        let _: () = msg_send![item, setTarget: root];
        let _: () = msg_send![item, setAction: sel!(previewAction:)];
        let _: () = msg_send![bar, addSubview: item];
        let frame: Rect = msg_send![item, frame];
        x += frame.size.width + 3.;
        let _: () = msg_send![item, release];
    }
    let _: () = msg_send![bar, setFrame: Rect::new(0., 0., x, CONTROL_ROW_HEIGHT)];
    let _: () = msg_send![scroll, setDocumentView: bar];
    let _: () = msg_send![root, addSubview: scroll];
    let _: () = msg_send![bar, release];
    let _: () = msg_send![scroll, release];
    root
}

unsafe fn web_view(content: &str, allow_links: bool, payload: Payload) -> Result<Id, String> {
    let config: Id = msg_send![class!(WKWebViewConfiguration), new];
    let store: Id = msg_send![class!(WKWebsiteDataStore), nonPersistentDataStore];
    let _: () = msg_send![config, setWebsiteDataStore: store];
    let options: Id = msg_send![config, defaultWebpagePreferences];
    let _: () = msg_send![options, setAllowsContentJavaScript: NO];
    let preferences: Id = msg_send![config, preferences];
    let _: () = msg_send![preferences, setJavaScriptCanOpenWindowsAutomatically: NO];
    let web: Id = msg_send![class!(WKWebView), alloc];
    let web: Id = msg_send![web, initWithFrame: CHILD configuration: config];
    let _: () = msg_send![config, release];
    if web.is_null() {
        return Err("WebKit could not create a preview.".into());
    }
    use Control::*;
    let mut buttons = vec![(ZoomOut, "−"), (ZoomIn, "+"), (Fit, "Reset zoom")];
    match &payload {
        Payload::Diagram { .. } => buttons.extend([
            (Copy, "Copy source"),
            (Svg, "Export SVG"),
            (Png, "Export PNG"),
        ]),
        Payload::Image { .. } => buttons.push((Copy, "Copy image")),
        Payload::Document => {}
    }
    let root = panel(
        Viewer {
            viewport: web,
            thumbnails: NIL,
            surface: Surface::Web,
            allow_links,
            payload: RefCell::new(payload),
            passage: RefCell::new(None),
        },
        &buttons,
    );
    let _: () = msg_send![web, setNavigationDelegate: root];
    let _: Id = msg_send![web, loadHTMLString: ns(content) baseURL: NIL];
    let _: () = msg_send![web, release];
    Ok(root)
}

fn image_payload(path: &Path, data: Vec<u8>) -> Payload {
    let ext = path
        .extension()
        .and_then(|item| item.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let format = match ext.as_str() {
        "jpg" | "jpeg" => "public.jpeg",
        "gif" => "com.compuserve.gif",
        "webp" => "org.webmproject.webp",
        "svg" => "public.svg-image",
        _ => "public.png",
    };
    Payload::Image { format, data }
}

unsafe fn image(path: &Path, bytes: Vec<u8>) -> Result<Id, String> {
    let image: Id = msg_send![class!(NSImage), alloc];
    let image: Id = msg_send![image, initWithData: ns_data(&bytes)];
    if image.is_null() {
        return Err("Could not decode image.".into());
    }
    let dimensions: Size = msg_send![image, size];
    let content: Id = msg_send![class!(NSImageView), alloc];
    let content: Id =
        msg_send![content, initWithFrame: Rect::new(0., 0., dimensions.width, dimensions.height)];
    let _: () = msg_send![content, setImage: image];
    let _: () = msg_send![content, setImageScaling: 3usize];
    let _: () = msg_send![content, setAnimates: YES];
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let _: () = msg_send![content, setAccessibilityLabel: ns(&name)];
    let _: () = msg_send![image, release];

    let view: Id = msg_send![class!(NSScrollView), alloc];
    let view: Id = msg_send![view, initWithFrame: CHILD];
    let _: () = msg_send![view, setScrollerStyle: 1isize];
    let _: () = msg_send![view, setHasHorizontalScroller: YES];
    let _: () = msg_send![view, setHasVerticalScroller: YES];
    let _: () = msg_send![view, setAllowsMagnification: YES];
    let _: () = msg_send![view, setMinMagnification: 0.02f64];
    let _: () = msg_send![view, setMaxMagnification: 12.0f64];
    let _: () = msg_send![view, setDocumentView: content];
    let _: () = msg_send![content, release];
    fit_image(view);

    use Control::*;
    let root = panel(
        Viewer {
            viewport: view,
            thumbnails: NIL,
            surface: Surface::Image,
            allow_links: false,
            payload: RefCell::new(image_payload(path, bytes)),
            passage: RefCell::new(None),
        },
        &[
            (ZoomOut, "−"),
            (ZoomIn, "+"),
            (Fit, "Fit"),
            (Copy, "Copy image"),
        ],
    );
    let _: () = msg_send![view, release];
    Ok(root)
}

unsafe fn fit_image(scroll: Id) {
    let document: Id = msg_send![scroll, documentView];
    let size: Rect = msg_send![document, bounds];
    let span: Size = msg_send![scroll, contentSize];
    let scale = (span.width / size.size.width)
        .min(span.height / size.size.height)
        .clamp(0.02, 1.);
    let _: () = msg_send![scroll, setMagnification: scale];
}

unsafe fn pdf(bytes: &[u8]) -> Result<Id, String> {
    let document: Id = msg_send![class!(PDFDocument), alloc];
    let document: Id = msg_send![document, initWithData: ns_data(bytes)];
    if document.is_null() {
        return Err("Could not read PDF document.".into());
    }
    let view: Id = msg_send![class!(PDFView), alloc];
    let view: Id = msg_send![view, initWithFrame: CHILD];
    let _: () = msg_send![view, setDocument: document];
    let _: () = msg_send![view, setDisplaysPageBreaks: YES];
    let _: () = msg_send![view, setEnableDataDetectors: NO];
    let _: () = msg_send![view, setAutoScales: YES];
    let thumb: Id = msg_send![class!(PDFThumbnailView), alloc];
    let thumb: Id = msg_send![thumb, initWithFrame: Rect::new(0., 0., 110., CHILD.size.height)];
    let _: () = msg_send![thumb, setPDFView: view];
    let _: () = msg_send![thumb, setHidden: YES];
    let _: () = msg_send![thumb, setAutoresizingMask: 16usize];
    use Control::*;
    let root = panel(
        Viewer {
            viewport: view,
            thumbnails: thumb,
            surface: Surface::Pdf,
            allow_links: false,
            payload: RefCell::new(Payload::Document),
            passage: RefCell::new(None),
        },
        &[
            (Previous, "‹"),
            (Next, "›"),
            (Thumbnails, "Pages"),
            (ZoomOut, "−"),
            (ZoomIn, "+"),
            (Fit, "Fit"),
            (Rotate, "Rotate"),
            (Search, ""),
        ],
    );
    let _: () = msg_send![view, setDelegate: root];
    let _: () = msg_send![thumb, release];
    let _: () = msg_send![view, release];
    let _: () = msg_send![document, release];
    Ok(root)
}

extern "C" fn control(root: &mut Object, _: Sel, sender: Id) {
    unsafe {
        let data = *root.get_ivar::<*mut c_void>("rustViewer");
        if data.is_null() {
            return;
        }
        let state = &*data.cast::<Viewer>();
        let view = state.viewport;
        let command: isize = msg_send![sender, tag];
        match command {
            tag if tag == Control::ZoomIn as isize || tag == Control::ZoomOut as isize => {
                let direction = if tag == Control::ZoomIn as isize {
                    1.25
                } else {
                    0.8
                };
                match state.surface {
                    Surface::Pdf => {
                        let previous: f64 = msg_send![view, scaleFactor];
                        let _: () = msg_send![view, setAutoScales: NO];
                        let _: () =
                            msg_send![view, setScaleFactor: (previous * direction).clamp(0.1, 8.)];
                    }
                    Surface::Web => {
                        let previous: f64 = msg_send![view, pageZoom];
                        let _: () =
                            msg_send![view, setPageZoom: (previous * direction).clamp(0.25, 6.)];
                    }
                    Surface::Image => {
                        let previous: f64 = msg_send![view, magnification];
                        let _: () = msg_send![view, setMagnification: (previous * direction).clamp(0.02, 12.)];
                    }
                }
            }
            tag if tag == Control::Fit as isize => match state.surface {
                Surface::Pdf => {
                    let _: () = msg_send![view, setAutoScales: YES];
                }
                Surface::Web => {
                    let _: () = msg_send![view, setPageZoom: 1.0f64];
                }
                Surface::Image => fit_image(view),
            },
            tag if tag == Control::Previous as isize => {
                let _: () = msg_send![view, goToPreviousPage: sender];
            }
            tag if tag == Control::Next as isize => {
                let _: () = msg_send![view, goToNextPage: sender];
            }
            tag if tag == Control::Thumbnails as isize => {
                let hidden: BOOL = msg_send![state.thumbnails, isHidden];
                let _: () = msg_send![state.thumbnails, setHidden: !hidden];
                let mut frame: Rect = msg_send![view, frame];
                if hidden {
                    frame.origin.x += 110.;
                    frame.size.width = (frame.size.width - 110.).max(1.);
                } else {
                    frame.origin.x -= 110.;
                    frame.size.width += 110.;
                }
                let _: () = msg_send![view, setFrame: frame];
            }
            tag if tag == Control::Rotate as isize => {
                let page: Id = msg_send![view, currentPage];
                if !page.is_null() {
                    let rotation: isize = msg_send![page, rotation];
                    let _: () = msg_send![page, setRotation: (rotation + 90).rem_euclid(360)];
                    let _: () = msg_send![view, layoutDocumentView];
                }
            }
            tag if tag == Control::Search as isize => {
                let query: Id = msg_send![sender, stringValue];
                let document: Id = msg_send![view, document];
                let previous: Id = msg_send![view, currentSelection];
                let matched: Id = msg_send![document, findString: query fromSelection: previous withOptions: 1usize];
                let matched: Id = if matched.is_null() && !previous.is_null() {
                    msg_send![document, findString: query fromSelection: NIL withOptions: 1usize]
                } else {
                    matched
                };
                if !matched.is_null() {
                    let _: () = msg_send![view, setCurrentSelection: matched animate: YES];
                    let _: () = msg_send![view, goToSelection: matched];
                }
            }
            tag if tag == Control::Copy as isize => copy(&state.payload.borrow()),
            tag if tag == Control::Svg as isize || tag == Control::Png as isize => {
                let diagram = state.payload.borrow().clone();
                if let Payload::Diagram { name, source, svg } = diagram {
                    if tag == Control::Svg as isize {
                        export(&name, "svg", svg.as_bytes());
                    } else {
                        let renderer = merman::Renderer::fast();
                        match renderer.render_png(&html::clean_diagram_source(&source)) {
                            Ok(png) => export(&name, "png", png.bytes()),
                            Err(error) => alert(&error.to_string()),
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

unsafe fn copy(payload: &Payload) {
    let board: Id = msg_send![class!(NSPasteboard), generalPasteboard];
    let _: isize = msg_send![board, clearContents];
    match payload {
        Payload::Diagram { source, .. } => {
            let _: BOOL =
                msg_send![board, setString: ns(source) forType: ns("public.utf8-plain-text")];
        }
        Payload::Image { format, data } => {
            let _: BOOL = msg_send![board, setData: ns_data(data) forType: ns(format)];
        }
        Payload::Document => {}
    }
}

unsafe fn export(name: &str, extension: &str, bytes: &[u8]) {
    let panel: Id = msg_send![class!(NSSavePanel), savePanel];
    let _: () = msg_send![panel, setNameFieldStringValue: ns(&format!("{name}.{extension}"))];
    let response: isize = msg_send![panel, runModal];
    if response == 1 {
        let url: Id = msg_send![panel, URL];
        let path: Id = msg_send![url, path];
        if let Err(error) = fs::write(string(path), bytes) {
            alert(&error.to_string());
        }
    }
}

unsafe fn alert(message: &str) {
    let alert: Id = msg_send![class!(NSAlert), new];
    let _: () = msg_send![alert, setMessageText: ns(message)];
    let _: isize = msg_send![alert, runModal];
    let _: () = msg_send![alert, release];
}

type ViewState = serde_json::Map<String, serde_json::Value>;

pub unsafe fn save_state(root: Id, values: &mut ViewState) {
    let state = viewer(&*root);
    let view = state.viewport;
    let zoom: f64 = match state.surface {
        Surface::Web => msg_send![view, pageZoom],
        Surface::Image => msg_send![view, magnification],
        Surface::Pdf => {
            let auto: BOOL = msg_send![view, autoScales];
            values.insert("fit".into(), if auto { "page" } else { "actual" }.into());
            let hidden: BOOL = msg_send![state.thumbnails, isHidden];
            values.insert("thumbnails".into(), (!hidden).into());
            let page: Id = msg_send![view, currentPage];
            if !page.is_null() {
                let document: Id = msg_send![view, document];
                let index: usize = msg_send![document, indexForPage: page];
                let rotation: isize = msg_send![page, rotation];
                if index < 100_000 {
                    values.insert("page".into(), (index + 1).into());
                }
                values.insert("rotation".into(), rotation.rem_euclid(360).into());
            }
            msg_send![view, scaleFactor]
        }
    };
    if zoom.is_finite() {
        values.insert("zoom".into(), zoom.clamp(0.1, 12.0).into());
    }
}

pub unsafe fn restore_state(root: Id, values: &ViewState) {
    let state = viewer(&*root);
    let view = state.viewport;
    let zoom = values.get("zoom").and_then(serde_json::Value::as_f64);
    match state.surface {
        Surface::Web => {
            if let Some(zoom) = zoom {
                let _: () = msg_send![view, setPageZoom: zoom.clamp(0.25, 6.0)];
            }
        }
        Surface::Image => {
            if let Some(zoom) = zoom {
                let _: () = msg_send![view, setMagnification: zoom.clamp(0.1, 12.0)];
            }
        }
        Surface::Pdf => {
            if values
                .get("thumbnails")
                .and_then(serde_json::Value::as_bool)
                == Some(true)
            {
                let hidden: BOOL = msg_send![state.thumbnails, isHidden];
                if hidden {
                    let _: () = msg_send![state.thumbnails, setHidden: NO];
                    let mut frame: Rect = msg_send![view, frame];
                    frame.origin.x += 110.0;
                    frame.size.width = (frame.size.width - 110.0).max(1.0);
                    let _: () = msg_send![view, setFrame: frame];
                }
            }
            if values.get("fit").and_then(serde_json::Value::as_str) == Some("actual") {
                if let Some(zoom) = zoom {
                    let _: () = msg_send![view, setAutoScales: NO];
                    let _: () = msg_send![view, setScaleFactor: zoom.clamp(0.1, 8.0)];
                }
            }
            if let Some(number) = values.get("page").and_then(serde_json::Value::as_u64) {
                let document: Id = msg_send![view, document];
                let count: usize = msg_send![document, pageCount];
                if number > 0 && number <= count as u64 {
                    let page: Id = msg_send![document, pageAtIndex: (number - 1) as usize];
                    if !page.is_null() {
                        if let Some(rotation) = values
                            .get("rotation")
                            .and_then(serde_json::Value::as_i64)
                            .filter(|rotation| rotation % 90 == 0)
                        {
                            let _: () =
                                msg_send![page, setRotation: rotation.rem_euclid(360) as isize];
                            let _: () = msg_send![view, layoutDocumentView];
                        }
                        let _: () = msg_send![view, goToPage: page];
                    }
                }
            }
        }
    }
}
