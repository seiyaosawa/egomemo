use std::collections::HashMap;
use std::ffi::OsStr;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use pulldown_cmark::{Event, LinkType, Options, Parser, Tag};
use regex::Regex;

use super::{
    fs, invalid, name_ok, picker_path, text_bytes, validate_edit, within, Kind, Library,
    MEDIA_BYTES,
};

impl Library {
    pub fn export(
        &self,
        path: &Path,
        dir: &Path,
        content: Option<&str>,
    ) -> io::Result<Option<PathBuf>> {
        let filename = path
            .file_name()
            .and_then(OsStr::to_str)
            .ok_or_else(|| invalid("Missing file name"))?;
        let name = if Kind::of(path) == Kind::Markdown {
            let stem = path.file_stem().and_then(OsStr::to_str).unwrap_or(filename);
            if self.settings.export_name == "date" {
                format!("{} {stem}.md", local_date())
            } else {
                format!("{stem}.md")
            }
        } else {
            filename.to_owned()
        };
        let skip = Kind::of(path) == Kind::Markdown && self.settings.export_collision == "skip";
        self.export_file(path, &dir.join(name), content, skip)
    }

    pub fn export_as(
        &self,
        path: &Path,
        target: &Path,
        content: Option<&str>,
    ) -> io::Result<PathBuf> {
        self.export_file(path, target, content, false)
            .map(|file| file.expect("numbering is enabled"))
    }

    fn export_file(
        &self,
        path: &Path,
        target: &Path,
        content: Option<&str>,
        skip: bool,
    ) -> io::Result<Option<PathBuf>> {
        self.scope(path, false, false)?;
        let target = picker_path(target)?;
        let name = target
            .file_name()
            .and_then(OsStr::to_str)
            .ok_or_else(|| invalid("Missing export name"))?;
        name_ok(name)?;
        let directory = target
            .parent()
            .ok_or_else(|| invalid("Missing export directory"))?;
        if within(&self.profile, directory)? {
            return Err(invalid(
                "Choose an export directory outside egomemo's storage",
            ));
        }
        if skip {
            match fs::kind(&target) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => (),
                _ => return Ok(None),
            }
        }
        let mut bytes = if let Some(content) = content {
            validate_edit(content)?;
            content.as_bytes().to_vec()
        } else {
            self.read_bytes(path)?
        };
        if Kind::of(path) == Kind::Markdown && self.settings.export_images {
            bytes = self
                .export_image_links(path, directory, text_bytes(bytes)?)?
                .into_bytes();
        }
        fs::numbered(&target, skip, |target| fs::store(target, &bytes, None))
    }

    pub fn add_image(&self, document: &Path, filename: &str, bytes: &[u8]) -> io::Result<String> {
        self.check_file(document)?;
        if !matches!(Kind::of(Path::new(filename)), Kind::Image | Kind::Svg)
            || bytes.len() > MEDIA_BYTES
        {
            return Err(invalid(
                "Expected a supported image within the file size limit",
            ));
        }
        let dir = document
            .parent()
            .ok_or_else(|| invalid("Missing document folder"))?;
        let path = store_image(dir, filename, bytes)?;
        Ok(image_href(&path))
    }

    pub fn import_image(&self, document: &Path, source: &Path) -> io::Result<String> {
        let source = picker_path(source)?;
        let filename = source
            .file_name()
            .and_then(OsStr::to_str)
            .ok_or_else(|| invalid("Missing image file name"))?;
        if !matches!(Kind::of(&source), Kind::Image | Kind::Svg) {
            return Err(invalid("Expected a supported image"));
        }
        let bytes = fs::read(&source, MEDIA_BYTES)?;
        self.add_image(document, filename, &bytes)
    }

    fn export_image_links(
        &self,
        path: &Path,
        directory: &Path,
        mut text: String,
    ) -> io::Result<String> {
        let mut cache = HashMap::new();
        let mut edits = Vec::new();
        for (span, href) in image_references(&text) {
            let Ok(resolved) = self.resolve_relative(path, &href, true) else {
                continue;
            };
            if !matches!(Kind::of(&resolved), Kind::Image | Kind::Svg) {
                continue;
            }
            let replacement = match cache.get(&resolved) {
                Some(replacement) => String::clone(replacement),
                None => {
                    let Ok(bytes) = fs::read(&resolved, MEDIA_BYTES) else {
                        continue;
                    };
                    let name = resolved
                        .file_name()
                        .and_then(OsStr::to_str)
                        .ok_or_else(|| invalid("Missing image file name"))?;
                    let stored = store_image(directory, name, &bytes)?;
                    let href = image_href(&stored);
                    cache.insert(resolved, href.clone());
                    href
                }
            };
            edits.push((span, replacement));
        }
        for (span, replacement) in edits {
            text.replace_range(span, &replacement);
        }
        Ok(text)
    }
}

fn local_date() -> String {
    let seconds = unsafe { libc::time(std::ptr::null_mut()) };
    let mut local = std::mem::MaybeUninit::uninit();
    if unsafe { libc::localtime_r(&seconds, local.as_mut_ptr()) }.is_null() {
        return "1970-01-01".into();
    }
    let local = unsafe { local.assume_init() };
    format!(
        "{:04}-{:02}-{:02}",
        local.tm_year + 1900,
        local.tm_mon + 1,
        local.tm_mday
    )
}

fn store_image(directory: &Path, filename: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    let assets = directory.join(".assets");
    let images = assets.join("images");
    fs::ensure_dir(&assets)?;
    fs::ensure_dir(&images)?;
    let filename = filename.trim_start_matches('.');
    let path = images.join(name_ok(filename)?);
    fs::numbered(&path, false, |candidate| fs::store(candidate, bytes, None))
        .map(|file| file.expect("numbering is enabled"))
}

fn image_href(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    // Keep normal filename punctuation legible in the URL.
    const ENCODE: &AsciiSet = &NON_ALPHANUMERIC.remove(b'.').remove(b'-').remove(b'_');
    let encoded = utf8_percent_encode(&name, ENCODE);
    format!(".assets/images/{encoded}")
}

fn destination(raw: &str, definition: bool) -> Option<Range<usize>> {
    let label = raw.find('[')?;
    let bytes = raw.as_bytes();
    let mut depth = 1;
    let mut cursor = label + 1;
    while depth > 0 {
        match *bytes.get(cursor)? {
            b'\\' => cursor += 1,
            b'[' => depth += 1,
            b']' => depth -= 1,
            _ => (),
        }
        cursor += 1;
    }
    if *bytes.get(cursor)? != if definition { b':' } else { b'(' } {
        return None;
    }
    let trimmed = raw[cursor + 1..].trim_start();
    cursor = raw.len() - trimmed.len();
    let angle = bytes.get(cursor) == Some(&b'<');
    let start = cursor + usize::from(angle);
    cursor = start;
    while let Some(byte) = bytes.get(cursor) {
        if *byte == b'\\' {
            cursor += 2;
            continue;
        }
        if angle {
            if *byte == b'>' {
                break;
            }
        } else {
            match byte {
                b'(' => depth += 1,
                b')' if depth > 0 => depth -= 1,
                b')' => break,
                byte if byte.is_ascii_whitespace() => break,
                _ => (),
            }
        }
        cursor += 1;
    }
    (cursor > start && raw.is_char_boundary(start) && raw.is_char_boundary(cursor))
        .then_some(start..cursor)
}

fn image_references(text: &str) -> Vec<(Range<usize>, String)> {
    static IMG: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)<img\b[^>]*?\s+src\s*=\s*(?:"([^"]+)"|'([^']+)')"#)
            .expect("image src pattern")
    });
    let mut parser = Parser::new_ext(text, Options::ENABLE_TABLES).into_offset_iter();
    let mut result = Vec::new();
    while let Some((event, span)) = parser.next() {
        match event {
            Event::Start(Tag::Image {
                link_type,
                dest_url,
                id,
                ..
            }) => {
                let (span, definition) = if link_type == LinkType::Inline {
                    (span, false)
                } else {
                    let Some(reference) = parser.reference_definitions().get(&id) else {
                        continue;
                    };
                    (reference.span.clone(), true)
                };
                if let Some(offset) = destination(&text[span.clone()], definition) {
                    result.push((
                        (span.start + offset.start)..(span.start + offset.end),
                        dest_url.into_string(),
                    ));
                }
            }
            Event::Html(_) | Event::InlineHtml(_) => {
                result.extend(IMG.captures_iter(&text[span.clone()]).filter_map(|found| {
                    let value = found.get(1).or_else(|| found.get(2))?;
                    Some((
                        (span.start + value.start())..(span.start + value.end()),
                        value.as_str().to_owned(),
                    ))
                }));
            }
            _ => (),
        }
    }
    result.sort_unstable_by_key(|(span, _)| std::cmp::Reverse(span.start));
    result.dedup_by(|(first, _), (second, _)| first == second);
    result
}
