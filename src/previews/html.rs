use crate::library::Library;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use html5ever::{parse_document, serialize, serialize::SerializeOpts, tendril::TendrilSink as _};
use latex2mathml::{latex_to_mathml, DisplayStyle};
use markup5ever_rcdom::{Handle, NodeData, RcDom, SerializableHandle};
use percent_encoding::{percent_decode_str, utf8_percent_encode, NON_ALPHANUMERIC};
use pulldown_cmark::{html, CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::{
    fmt::Write as _,
    path::{Path, PathBuf},
};

pub const POLICY: &str = "default-src 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:; base-uri 'none'; form-action 'none'";
pub const NOTE_URL: &str = "egomemo-preview://open/";
const PASSAGE: &str = "#egomemo-text=";
const MARKDOWN_STYLE: &str = "
:root { color-scheme: light dark; font: 15px/1.65 -apple-system, sans-serif; }
body { padding: 14px 16px 48px; margin: 0; overflow-wrap: anywhere }
h1,h2,h3 { line-height: 1.2 }
a { color: LinkText }
pre { overflow-x: auto; padding: 0.65em; background: color-mix(in srgb, CanvasText 8%, Canvas); }
code { font: .92em ui-monospace, Menlo, monospace; }
table { border-collapse: collapse; margin-block: 1em }
th, td { padding: .3em .55em; border: 1px solid #8886; text-align: start; white-space: pre-wrap }
blockquote { margin-left: 0; padding-left: 1em; border-left: 3px solid #8888; }
img { max-width: 100%; height: auto }
figure { margin: 1em 0; }
summary { cursor: pointer }
.diagram-space { display: inline-block; min-width: 100%; }
.diagram-space img { display: block; margin-inline: auto; }
.image-space { margin: 0; display: grid; min-height: 100vh; place-items: center; }
.image-space img { max-height: 100vh; max-width: 100vw; object-fit: contain; }
";

pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

pub fn document(body: &str) -> String {
    format!(
        "<!doctype html><html><head><meta charset=utf-8><meta name=viewport content=\"width=device-width, initial-scale=1\"><meta http-equiv=\"Content-Security-Policy\" content=\"{POLICY}\"><style>{MARKDOWN_STYLE}</style></head><body>{body}</body></html>"
    )
}

pub fn image_uri(path: &Path, data: &[u8]) -> Option<String> {
    let mime = match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "png" => "png",
        "jpg" | "jpeg" => "jpeg",
        "gif" => "gif",
        "webp" => "webp",
        "svg" => "svg+xml",
        _ => return None,
    };
    Some(format!(
        "data:image/{mime};base64,{}",
        STANDARD.encode(data)
    ))
}

pub fn diagram_uri(svg: &str) -> String {
    format!("data:image/svg+xml;base64,{}", STANDARD.encode(svg))
}

pub fn clean_diagram_source(source: &str) -> String {
    let mut source = source.trim_start_matches('\u{feff}').trim_start();
    if let Some(front) = source.strip_prefix("---") {
        if front.starts_with(['\r', '\n']) {
            if let Some((_, after)) = front.split_once("\n---") {
                source = after.trim_start_matches(['\r', '\n']);
            }
        }
    }
    let mut clean = String::with_capacity(source.len());
    while let Some((before, directive)) = source.split_once("%%{") {
        clean.push_str(before);
        let Some((_, after)) = directive.split_once("}%%") else {
            return clean;
        };
        source = after;
    }
    clean.push_str(source);
    // Mermaid interaction directives may create SVG links or JavaScript callbacks.
    clean
        .lines()
        .filter(|line| !line.trim_start().starts_with("click "))
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn diagram_svg(source: &str) -> Result<String, String> {
    if source.len() > 80_000 {
        return Err("Mermaid source exceeds 80,000 bytes.".into());
    }
    merman::Renderer::fast()
        .render_svg(&clean_diagram_source(source))
        .map(|output| output.into_parts().0)
        .map_err(|error| error.to_string())
}

fn diagram(source: &str) -> String {
    match diagram_svg(source) {
        Ok(svg) => format!(
            "<figure class=diagram-space><img alt=\"Mermaid diagram\" src=\"{}\"></figure>",
            diagram_uri(&svg)
        ),
        Err(error) => format!(
            "<p>Mermaid: {}</p><pre>{}</pre>",
            escape(&error),
            escape(source)
        ),
    }
}

fn href(library: &Library, document: &Path, url: &str) -> Option<String> {
    if url.starts_with('#') {
        return Some(url.to_owned());
    }
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") {
        return Some(url.to_owned());
    }
    let file = url.split(['#', '?']).next()?;
    let target = library.resolve_link(document, file).ok()?;
    let mut result = format!(
        "{NOTE_URL}{}",
        utf8_percent_encode(target.to_str()?, NON_ALPHANUMERIC)
    );
    if let Some((_, fragment)) = url.split_once(PASSAGE) {
        if parse_passage(fragment).is_some() {
            result.push_str(PASSAGE);
            result.push_str(fragment);
        }
    }
    Some(result)
}

fn parse_passage(fragment: &str) -> Option<(usize, String)> {
    if fragment.len() > 4096 {
        return None;
    }
    let (occurrence, quote) = fragment.split_once(',')?;
    let occurrence: usize = occurrence.parse().ok()?;
    let quote = percent_decode_str(quote).decode_utf8().ok()?;
    if occurrence > 9_999_999 || quote.is_empty() || quote.chars().count() > 160 {
        return None;
    }
    Some((occurrence, quote.into_owned()))
}

pub fn parse_note_url(url: &str) -> Option<(PathBuf, Option<(usize, String)>)> {
    let rest = url.strip_prefix(NOTE_URL)?;
    let (file, fragment) = rest
        .split_once(PASSAGE)
        .map_or((rest, None), |(file, fragment)| {
            (file, parse_passage(fragment))
        });
    let file = percent_decode_str(file).decode_utf8().ok()?;
    Some((PathBuf::from(file.as_ref()), fragment))
}

pub fn markdown(library: &Library, path: &Path, source: &str) -> String {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_MATH
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS
        | Options::ENABLE_HEADING_ATTRIBUTES;
    let mut events = Parser::new_ext(source, options);
    let mut rendered = Vec::new();
    let mut image_budget: usize = 16 * 1024 * 1024;
    while let Some(event) = events.next() {
        match event {
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(language)))
                if language.trim().eq_ignore_ascii_case("mermaid") =>
            {
                let mut source = String::new();
                for event in events.by_ref() {
                    match event {
                        Event::End(TagEnd::CodeBlock) => break,
                        Event::Text(text) => source.push_str(&text),
                        _ => {}
                    }
                }
                rendered.push(Event::Html(diagram(&source).into()));
            }
            Event::Start(Tag::Link {
                link_type,
                dest_url,
                title,
                id,
            }) => {
                let dest_url = href(library, path, &dest_url)
                    .unwrap_or_else(|| "#".into())
                    .into();
                rendered.push(Event::Start(Tag::Link {
                    link_type,
                    dest_url,
                    title,
                    id,
                }));
            }
            Event::Start(Tag::Image {
                link_type,
                dest_url,
                title,
                id,
            }) => {
                let uri = library
                    .read_image_ref(path, &dest_url)
                    .ok()
                    .and_then(|(file, data)| {
                        image_budget = image_budget.checked_sub(data.len())?;
                        image_uri(&file, &data)
                    });
                let dest_url = uri.unwrap_or_default().into();
                rendered.push(Event::Start(Tag::Image {
                    link_type,
                    dest_url,
                    title,
                    id,
                }));
            }
            Event::InlineMath(formula) => {
                rendered.push(math(formula.as_ref(), DisplayStyle::Inline));
            }
            Event::DisplayMath(formula) => {
                rendered.push(math(formula.as_ref(), DisplayStyle::Block));
            }
            Event::Html(raw) | Event::InlineHtml(raw) => {
                rendered.push(Event::Html(markdown_tag(&raw).into()));
            }
            event => rendered.push(event),
        }
    }
    let mut body = String::new();
    html::push_html(&mut body, rendered.into_iter());
    document(&body)
}

fn markdown_tag(raw: &str) -> String {
    const SIMPLE: [&str; 20] = [
        "details", "/details", "summary", "/summary", "mark", "/mark", "kbd", "/kbd", "sub",
        "/sub", "sup", "/sup", "span", "/span", "br", "br/", "u", "/u", "del", "/del",
    ];
    let raw = raw.trim();
    if let Some(tag) = raw.strip_prefix('<').and_then(|tag| tag.strip_suffix('>')) {
        if SIMPLE.contains(&tag) {
            return raw.to_owned();
        }
        if tag == "details open" {
            return raw.to_owned();
        }
        if let Some(style) = tag
            .strip_prefix("span style=\"")
            .and_then(|tag| tag.strip_suffix('"'))
        {
            let mut allowed = String::new();
            for rule in style.split(';') {
                if let Some((name, value)) = rule.split_once(':') {
                    let value = value.trim();
                    let name = name.trim();
                    if matches!(name, "color" | "background-color")
                        && value.starts_with('#')
                        && value.len() == 7
                        && value.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
                    {
                        let _ = write!(allowed, "{name}:{value};");
                    }
                }
            }
            return format!("<span style=\"{allowed}\">");
        }
    }
    escape(raw)
}

fn math(formula: &str, style: DisplayStyle) -> Event<'static> {
    let rendered = (formula.len() <= 4096)
        .then(|| latex_to_mathml(formula, style).ok())
        .flatten()
        .unwrap_or_else(|| format!("<code>{}</code>", escape(formula)));
    Event::Html(rendered.into())
}

fn inline_image(url: &str) -> bool {
    let url = url.trim().to_ascii_lowercase();
    ["png", "jpeg", "gif", "webp", "svg+xml", "avif"]
        .iter()
        .any(|mime| {
            url.strip_prefix(&format!("data:image/{mime}"))
                .is_some_and(|rest| rest.starts_with([';', ',']))
        })
}

pub fn static_report(source: &str) -> Result<String, String> {
    let dom = parse_document(RcDom::default(), Default::default()).one(source);
    let mut parents = vec![dom.document.clone()];
    while let Some(parent) = parents.pop() {
        let mut children = parent.children.borrow_mut();
        children.retain(|node| match &node.data {
            NodeData::Element { name, .. } => !matches!(
                name.local.as_ref(),
                "script"
                    | "iframe"
                    | "frame"
                    | "frameset"
                    | "object"
                    | "embed"
                    | "form"
                    | "link"
                    | "base"
                    | "meta"
                    | "portal"
                    | "applet"
                    | "noscript"
                    | "template"
                    | "foreignObject"
                    | "audio"
                    | "video"
                    | "source"
                    | "track"
                    | "image"
                    | "use"
                    | "animate"
                    | "set"
            ),
            NodeData::ProcessingInstruction { .. } => false,
            _ => true,
        });
        for child in children.iter() {
            filter_report_attributes(child);
            parents.push(child.clone());
        }
    }
    let mut data = Vec::new();
    serialize(
        &mut data,
        &SerializableHandle::from(dom.document),
        SerializeOpts::default(),
    )
    .map_err(|error| error.to_string())?;
    let report = String::from_utf8(data).map_err(|error| error.to_string())?;
    // The dedicated WebKit view has an ephemeral store, JavaScript disabled,
    // and a navigation policy. Put CSP before all report CSS and markup.
    Ok(format!(
        "<!doctype html><meta charset=utf-8><meta http-equiv=\"Content-Security-Policy\" content=\"{POLICY}\">{report}"
    ))
}

fn filter_report_attributes(node: &Handle) {
    if let NodeData::Element { name, attrs, .. } = &node.data {
        attrs.borrow_mut().retain(|attribute| {
            if attribute.name.prefix.is_some() {
                return false;
            }
            let key = attribute.name.local.as_ref();
            let value = attribute.value.trim();
            match key {
                "href" => value.starts_with('#') && !value.chars().any(char::is_whitespace),
                "src" if name.local.as_ref() == "img" => inline_image(value),
                "target" | "ping" | "download" | "action" | "formaction" | "poster"
                | "background" | "autofocus" | "referrerpolicy" => false,
                _ => {
                    !key.starts_with("on")
                        && !key.starts_with("src")
                        && !key.starts_with("data-url")
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{clean_diagram_source, parse_note_url, static_report, NOTE_URL};

    #[test]
    fn reports_keep_inline_style_and_anchors_under_a_restrictive_policy() {
        let output = static_report(
            r##"<!doctype html><style>.report{color:red}</style>
          <script src="https://outside.invalid/code"></script><a href="#quiz">Quiz</a>
          <meta http-equiv=refresh content="0;url=https://outside.invalid">
          <img onerror="alert(1)" src="file:///Users/me/secret.png">
          <a target="_blank" ping="https://outside.invalid" href="https://outside.invalid">Link</a>
          <details id=quiz><summary>Question</summary>Answer</details>"##,
        )
        .unwrap();
        assert!(output.contains("default-src 'none'"));
        assert!(output.contains(".report{color:red}"));
        assert!(output.contains("href=\"#quiz\""));
        assert!(output.contains("<details id=\"quiz\""));
        assert!(!output.contains("outside.invalid"));
        assert!(!output.contains("secret.png"));
        assert!(!output.contains("alert(1)"));
    }

    #[test]
    fn restores_a_unicode_passage_from_a_local_target_url() {
        let url = format!("{NOTE_URL}%2Fa%20note%2Fexample%2Emd#egomemo-text=2,%E6%97%A5%E6%9C%AC");
        let (path, passage) = parse_note_url(&url).unwrap();
        assert_eq!(path.to_str(), Some("/a note/example.md"));
        assert_eq!(passage, Some((2, "日本".into())));
    }

    #[test]
    fn strips_mermaid_configuration_and_callbacks() {
        let cleaned = clean_diagram_source(
            "---\nconfig: anything\n---\n%%{init: {}}%%\nflowchart LR\nA --> B\n click A callback",
        );
        assert_eq!(cleaned, "\nflowchart LR\nA --> B");
    }
}
