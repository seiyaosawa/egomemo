mod export;
mod fs;
mod recovery;
mod settings;

#[cfg(test)]
mod tests;

pub use settings::{Settings, Template};

use regex::RegexBuilder;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::cmp::Ordering;
use std::ffi::OsStr;
use std::fs::{self as std_fs, File};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const TEXT_BYTES: usize = 8 * 1024 * 1024;
pub const MEDIA_BYTES: usize = 80 * 1024 * 1024;
const STATE_BYTES: usize = 128 * 1024 * 1024;
const MAX_ENTRIES: usize = 50_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Markdown,
    Text,
    Json,
    Yaml,
    Csv,
    Pdf,
    Image,
    Svg,
    Mermaid,
    Html,
    Unsupported,
}
impl Kind {
    pub fn of(path: &Path) -> Self {
        match path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase()
            .as_str()
        {
            "md" | "markdown" => Self::Markdown,
            "txt" => Self::Text,
            "json" => Self::Json,
            "yaml" | "yml" => Self::Yaml,
            "csv" => Self::Csv,
            "pdf" => Self::Pdf,
            "png" | "jpg" | "jpeg" | "webp" | "gif" => Self::Image,
            "svg" => Self::Svg,
            "mmd" | "mermaid" => Self::Mermaid,
            "html" | "htm" => Self::Html,
            _ => Self::Unsupported,
        }
    }

    pub fn is_supported(self) -> bool {
        self != Self::Unsupported
    }

    pub fn editable(self) -> bool {
        matches!(
            self,
            Self::Markdown
                | Self::Text
                | Self::Json
                | Self::Yaml
                | Self::Csv
                | Self::Svg
                | Self::Mermaid
        )
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub directory: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Marker {
    pub path: PathBuf,
    pub favorite: bool,
    pub pinned: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TrashItem {
    pub id: String,
    pub original: PathBuf,
    pub directory: bool,
    pub time: u64,
    #[serde(default)]
    volume: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Draft {
    pub id: String,
    pub path: PathBuf,
    pub content: String,
    pub base: Option<String>,
    pub updated_at: u64,
}

#[derive(Clone, Debug)]
pub struct FindHit {
    pub path: PathBuf,
    pub line: usize,
    pub text: String,
    pub from: usize,
    pub to: usize,
}

#[derive(Default)]
pub struct Search<'a> {
    pub query: &'a str,
    pub extension: &'a str,
    pub exact: bool,
    pub regex: bool,
    pub sensitive: bool,
}

pub struct Library {
    pub profile: PathBuf,
    pub root: PathBuf,
    pub settings: Settings,
    pub markers: Vec<Marker>,
    pub recent: Vec<PathBuf>,
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

pub fn new_id() -> String {
    let mut bytes = [0u8; 16];
    // arc4random_buf uses macOS's system entropy source and cannot fail.
    unsafe { libc::arc4random_buf(bytes.as_mut_ptr().cast(), bytes.len()) };
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let [a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p] = bytes;
    format!("{a:02x}{b:02x}{c:02x}{d:02x}-{e:02x}{f:02x}-{g:02x}{h:02x}-{i:02x}{j:02x}-{k:02x}{l:02x}{m:02x}{n:02x}{o:02x}{p:02x}")
}

fn is_id(text: &str) -> bool {
    text.len() == 36
        && text.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn name_ok(name: &str) -> io::Result<&str> {
    if name.trim().is_empty()
        || name.starts_with('.')
        || name.len() > 240
        || name
            .chars()
            .any(|c| c == '/' || c == '\\' || c.is_control())
    {
        return Err(invalid("Invalid file or folder name"));
    }
    Ok(name)
}

fn protected_name(name: &str, assets: bool) -> bool {
    let lower = name.to_ascii_lowercase();
    lower == ".egomemo-trash"
        || lower.starts_with(".egomemo-stage-")
        || (!assets && lower == ".assets")
}

fn text_bytes(bytes: Vec<u8>) -> io::Result<String> {
    let text = String::from_utf8(bytes).map_err(|_| invalid("Expected UTF-8 text"))?;
    if text.contains('\0') {
        Err(invalid("Expected UTF-8 text"))
    } else {
        Ok(text)
    }
}

fn validate_edit(content: &str) -> io::Result<()> {
    if content.len() > TEXT_BYTES || content.contains('\0') {
        return Err(invalid("Expected UTF-8 text within the file size limit"));
    }
    Ok(())
}

impl Library {
    pub fn open(profile: &Path) -> io::Result<Self> {
        std_fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(profile)?;
        let profile = profile.canonicalize()?;
        let root = profile.join("notes");
        fs::ensure_dir(&root)?;
        fs::ensure_dir(&profile.join("trash"))?;
        fs::ensure_dir(&profile.join("recovery"))?;
        let mut library = Self {
            profile,
            root,
            settings: Settings::default(),
            markers: Vec::new(),
            recent: Vec::new(),
        };
        library.settings = library.load_state("settings.json")?;
        library.settings.normalize();
        library.markers = library.load_state("favorites.json")?;
        library.recent = library.load_state("recent-files.json")?;
        library.markers.truncate(5000);
        library.recent.truncate(100);
        Ok(library)
    }

    fn state_path(&self, name: &str) -> io::Result<PathBuf> {
        if name.is_empty() || !name.split('/').all(|part| name_ok(part).is_ok()) {
            return Err(invalid("Invalid state file name"));
        }
        Ok(self.profile.join(name))
    }

    pub fn load_state<T: DeserializeOwned + Default>(&self, name: &str) -> io::Result<T> {
        match fs::read(&self.state_path(name)?, STATE_BYTES) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes).unwrap_or_default()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(T::default()),
            Err(error) => Err(error),
        }
    }

    pub fn write_state<T: Serialize>(&self, name: &str, value: &T) -> io::Result<()> {
        let bytes = serde_json::to_vec(value)?;
        if bytes.len() > STATE_BYTES {
            return Err(invalid("State file exceeds the size limit"));
        }
        fs::replace_state(&self.state_path(name)?, &bytes)
    }

    pub fn save_settings(&self) -> io::Result<()> {
        self.write_state("settings.json", &self.settings)
    }

    fn scope(&self, path: &Path, root_allowed: bool, assets_allowed: bool) -> io::Result<()> {
        let relative = path
            .strip_prefix(&self.root)
            .map_err(|_| invalid("Choose a path within the Notes library"))?;
        if relative.as_os_str().is_empty() && !root_allowed {
            return Err(invalid("Choose an item within the Notes library"));
        }
        for segment in relative.components() {
            let Component::Normal(name) = segment else {
                return Err(invalid("Invalid file path"));
            };
            if protected_name(&name.to_string_lossy(), assets_allowed) {
                return Err(invalid("Choose a path within the Notes library"));
            }
        }
        Ok(())
    }

    pub fn check_file(&self, path: &Path) -> io::Result<()> {
        self.scope(path, false, false)?;
        fs::open_file(path).map(drop)
    }

    pub fn check_dir(&self, path: &Path) -> io::Result<()> {
        self.scope(path, true, false)?;
        fs::directory(path).map(drop)
    }

    pub fn list(&self, dir: &Path) -> io::Result<Vec<Entry>> {
        self.scope(dir, true, false)?;
        let mut entries = fs::list(dir, false)?;
        entries.retain(|entry| !entry.name.starts_with('.'));
        entries.sort_by(|a, b| {
            b.directory
                .cmp(&a.directory)
                .then_with(|| natural_order(&a.name.to_lowercase(), &b.name.to_lowercase()))
                .then(a.name.cmp(&b.name))
        });
        Ok(entries)
    }

    fn visit_files(
        &self,
        root: &Path,
        mut visit: impl FnMut(Entry) -> io::Result<bool>,
    ) -> io::Result<()> {
        let mut stack = vec![root.to_owned()];
        let mut count = 0;
        while let Some(directory) = stack.pop() {
            let entries = match self.list(&directory) {
                Ok(entries) => entries,
                Err(error) if directory == root => return Err(error),
                Err(_) => continue,
            };
            for entry in entries {
                if entry.directory {
                    stack.push(entry.path.clone());
                }
                count += 1;
                if !visit(entry)? || count == MAX_ENTRIES {
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    pub fn files(&self) -> io::Result<Vec<Entry>> {
        let mut entries = Vec::new();
        self.visit_files(&self.root, |entry| {
            entries.push(entry);
            Ok(true)
        })?;
        Ok(entries)
    }

    pub fn read(&self, path: &Path) -> io::Result<String> {
        self.scope(path, false, false)?;
        text_bytes(fs::read(path, TEXT_BYTES)?)
    }

    pub fn read_bytes(&self, path: &Path) -> io::Result<Vec<u8>> {
        self.scope(path, false, true)?;
        let limit = match Kind::of(path) {
            Kind::Image | Kind::Pdf | Kind::Svg => MEDIA_BYTES,
            _ => TEXT_BYTES,
        };
        fs::read(path, limit)
    }

    pub fn write(&self, path: &Path, content: &str, previous: &str) -> io::Result<()> {
        self.scope(path, false, false)?;
        validate_edit(content)?;
        fs::store(path, content.as_bytes(), Some(previous.as_bytes()))
    }

    pub fn new_note(&self, dir: &Path, content: &str) -> io::Result<PathBuf> {
        let original = &self.settings.note_name;
        let stem = original
            .get(..original.len().saturating_sub(3))
            .filter(|_| original.to_ascii_lowercase().ends_with(".md"))
            .unwrap_or(original);
        self.create_note(dir, &format!("{stem}.md"), content)
    }

    fn create_note(&self, dir: &Path, name: &str, content: &str) -> io::Result<PathBuf> {
        self.scope(dir, true, false)?;
        validate_edit(content)?;
        let path = dir.join(name_ok(name)?);
        fs::numbered(&path, false, |candidate| {
            fs::store(candidate, content.as_bytes(), None)
        })
        .map(|created| created.expect("numbering is enabled"))
    }

    pub fn start_note(&self) -> io::Result<PathBuf> {
        const SEEN: &str = "welcome-guide-seen.json";
        if !self.load_state::<bool>(SEEN)? {
            let sessions: serde_json::Value = self.load_state("session.json")?;
            let fresh = (sessions.is_null() || sessions.as_array().is_some_and(Vec::is_empty))
                && self.trashed()?.is_empty()
                && self.drafts()?.is_empty()
                && self.list(&self.root)?.is_empty();
            if fresh {
                let (name, guide) = if self.settings.language == "en" {
                    ("Welcome to egomemo.md", "# Welcome to egomemo\n\nThis note is yours to edit. Add one line about your day below.\n\n1. Choose **New Note** or press ⌘N to start writing.\n2. Choose **Preview** to read your Markdown.\n3. Use **Split Right** to put a reference next to your note.\n\nToday's note:\n")
                } else {
                    ("はじめてのegomemo.md", "# はじめての egomemo\n\nこのメモを書きかえて、今日のことを1行書いてみよう。\n\n1. 新しいメモは **New Note** または ⌘N で作れます。\n2. **Preview** で Markdown の見た目を確かめられます。\n3. **Split Right** で資料をとなりに並べられます。\n\n今日のメモ：\n")
                };
                let created = self.create_note(&self.root, name, guide)?;
                self.write_state(SEEN, &true)?;
                return Ok(created);
            }
            self.write_state(SEEN, &true)?;
        }
        self.new_note(&self.root, "")
    }

    pub fn new_folder(&self, dir: &Path, name: &str) -> io::Result<PathBuf> {
        self.scope(dir, true, false)?;
        let path = dir.join(name_ok(name)?);
        fs::mkdir(&path)?;
        Ok(path)
    }

    pub fn import(&self, source: &Path, dir: &Path) -> io::Result<Entry> {
        self.scope(dir, true, false)?;
        let source = picker_path(source)?;
        let directory = fs::kind(&source)?;
        if within(&self.profile, &source)? || (directory && within(&source, &self.profile)?) {
            return Err(invalid("Choose a source outside egomemo's storage"));
        }
        if !directory && !Kind::of(&source).is_supported() {
            return Err(invalid("Unsupported file type"));
        }
        let name = source
            .file_name()
            .and_then(|value| value.to_str())
            .ok_or_else(|| invalid("Expected a UTF-8 file name"))?;
        let path = copy_numbered(&source, &dir.join(name_ok(name)?), directory)?;
        Ok(Entry {
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            path,
            directory,
        })
    }

    pub fn duplicate(&self, source: &Path, dir: &Path) -> io::Result<PathBuf> {
        self.scope(source, false, false)?;
        self.scope(dir, true, false)?;
        let directory = fs::kind(source)?;
        if directory && within(source, dir)? {
            return Err(invalid("Choose a destination outside the source folder"));
        }
        copy_numbered(
            source,
            &dir.join(
                source
                    .file_name()
                    .ok_or_else(|| invalid("Missing file name"))?,
            ),
            directory,
        )
    }

    pub fn rename(&mut self, source: &Path, name: &str) -> io::Result<PathBuf> {
        let target = source.with_file_name(name_ok(name)?);
        self.relocate(source, target)
    }

    pub fn move_to(&mut self, source: &Path, directory: &Path) -> io::Result<PathBuf> {
        self.scope(directory, true, false)?;
        let target = directory.join(
            source
                .file_name()
                .ok_or_else(|| invalid("Missing file name"))?,
        );
        self.relocate(source, target)
    }

    fn relocate(&mut self, source: &Path, target: PathBuf) -> io::Result<PathBuf> {
        self.scope(source, false, false)?;
        self.scope(&target, false, false)?;
        if target != source {
            let directory = fs::kind(source)?;
            if directory && within(source, target.parent().unwrap_or(&self.root))? {
                return Err(invalid("Choose a destination outside the source folder"));
            }
            fs::move_exclusive(source, &target)?;
            for marker in &mut self.markers {
                if let Ok(relative) = marker.path.strip_prefix(source) {
                    marker.path = rebase(&target, relative);
                }
            }
            for recent in &mut self.recent {
                if let Ok(relative) = recent.strip_prefix(source) {
                    *recent = rebase(&target, relative);
                }
            }
            // The new file path is usable even if state persistence fails afterwards.
            let _ = self.write_state("favorites.json", &self.markers);
            let _ = self.write_state("recent-files.json", &self.recent);
        }
        Ok(target)
    }

    pub fn record_recent(&mut self, path: &Path) -> io::Result<()> {
        self.check_file(path)?;
        if self.recent.first().is_some_and(|first| first == path) {
            return Ok(());
        }
        self.recent.retain(|saved| saved != path);
        self.recent.insert(0, path.to_owned());
        self.recent.truncate(100);
        self.write_state("recent-files.json", &self.recent)
    }

    pub fn toggle_pin(&mut self, path: &Path) -> io::Result<bool> {
        self.scope(path, false, false)?;
        fs::kind(path)?;
        let mut markers = self.markers.clone();
        let pinned = if let Some(marker) = markers.iter_mut().find(|marker| marker.path == path) {
            marker.pinned = !marker.pinned;
            marker.pinned
        } else {
            if markers.len() >= 5000 {
                return Err(invalid("Too many bookmarks"));
            }
            markers.push(Marker {
                path: path.to_owned(),
                favorite: false,
                pinned: true,
            });
            true
        };
        markers.retain(|marker| marker.pinned || marker.favorite);
        self.write_state("favorites.json", &markers)?;
        self.markers = markers;
        Ok(pinned)
    }

    pub fn search(&self, search: Search<'_>) -> io::Result<Vec<FindHit>> {
        if search.query.is_empty() {
            return Ok(Vec::new());
        }
        let pattern = if search.regex {
            search.query.to_owned()
        } else {
            regex::escape(search.query)
        };
        let regex = RegexBuilder::new(&pattern)
            .case_insensitive(!search.sensitive)
            .build()
            .map_err(|error| invalid(error.to_string()))?;
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut hits = Vec::new();
        self.visit_files(&self.root, |entry| {
            if Instant::now() > deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Search timed out. Narrow the query.",
                ));
            }
            let extension = entry.path.extension().unwrap_or_default().to_string_lossy();
            if entry.directory
                || (!search.extension.is_empty()
                    && !extension.eq_ignore_ascii_case(search.extension.trim_start_matches('.')))
            {
                return Ok(true);
            }
            if let Some(hit) = find_hit(&regex, &entry.path, 0, &entry.name, search.exact) {
                hits.push(hit);
            }
            if hits.len() < 300 && Kind::of(&entry.path).editable() {
                if let Ok(content) = self.read(&entry.path) {
                    for (index, line) in lines(&content).enumerate() {
                        if let Some(hit) =
                            find_hit(&regex, &entry.path, index + 1, line, search.exact)
                        {
                            hits.push(hit);
                            if hits.len() >= 300 {
                                break;
                            }
                        }
                    }
                }
            }
            Ok(hits.len() < 300)
        })?;
        Ok(hits)
    }

    pub fn resolve_link(&self, document: &Path, href: &str) -> io::Result<PathBuf> {
        let path = self.resolve_relative(document, href, false)?;
        fs::kind(&path)?;
        Ok(path)
    }

    fn resolve_relative(&self, document: &Path, href: &str, assets: bool) -> io::Result<PathBuf> {
        self.scope(document, false, false)?;
        if href.is_empty() || href.starts_with('/') || href.contains(['\\', '?', '#', ':']) {
            return Err(invalid("Expected a relative link"));
        }
        let mut path = document
            .parent()
            .ok_or_else(|| invalid("Invalid document path"))?
            .to_owned();
        for part in href.split('/') {
            let part = percent_decode(part)?;
            match part.as_str() {
                "." => (),
                ".." if path != self.root => {
                    path.pop();
                }
                ".." => return Err(invalid("Link points outside Notes")),
                name if !name.is_empty() && !name.contains(['/', '\\', '\0']) => path.push(name),
                _ => return Err(invalid("Invalid relative link")),
            }
        }
        self.scope(&path, false, assets)?;
        Ok(path)
    }

    pub fn read_image_ref(&self, document: &Path, href: &str) -> io::Result<(PathBuf, Vec<u8>)> {
        let path = self.resolve_relative(document, href, true)?;
        if !matches!(Kind::of(&path), Kind::Image | Kind::Svg) {
            return Err(invalid("Unsupported image type"));
        }
        let bytes = fs::read(&path, MEDIA_BYTES)?;
        Ok((path, bytes))
    }
}

fn rebase(target: &Path, relative: &Path) -> PathBuf {
    if relative.as_os_str().is_empty() {
        target.to_owned()
    } else {
        target.join(relative)
    }
}

fn natural_order(mut left: &str, mut right: &str) -> Ordering {
    while let (Some(a), Some(b)) = (left.chars().next(), right.chars().next()) {
        if a.is_ascii_digit() && b.is_ascii_digit() {
            let alen = left.bytes().take_while(u8::is_ascii_digit).count();
            let blen = right.bytes().take_while(u8::is_ascii_digit).count();
            let a = left[..alen].trim_start_matches('0');
            let b = right[..blen].trim_start_matches('0');
            let numeric = a.len().cmp(&b.len()).then_with(|| a.cmp(b));
            if numeric != Ordering::Equal {
                return numeric;
            }
            left = &left[alen..];
            right = &right[blen..];
        } else if a == b {
            left = &left[a.len_utf8()..];
            right = &right[b.len_utf8()..];
        } else {
            return a.cmp(&b);
        }
    }
    left.len().cmp(&right.len())
}

fn picker_path(path: &Path) -> io::Result<PathBuf> {
    let base = path
        .parent()
        .ok_or_else(|| invalid("Missing parent directory"))?
        .canonicalize()?;
    Ok(base.join(
        path.file_name()
            .ok_or_else(|| invalid("Missing file name"))?,
    ))
}

fn within(base: &Path, candidate: &Path) -> io::Result<bool> {
    if candidate.starts_with(base) {
        return Ok(true);
    }
    let identity = fs::directory(base)?.metadata()?;
    for ancestor in candidate.ancestors() {
        match fs::directory(ancestor).and_then(|file| file.metadata()) {
            Ok(found) if (found.dev(), found.ino()) == (identity.dev(), identity.ino()) => {
                return Ok(true)
            }
            Ok(_) => (),
            Err(error) if matches!(error.raw_os_error(), Some(libc::ENOENT | libc::ENOTDIR)) => (),
            Err(error) => return Err(error),
        }
    }
    Ok(false)
}

fn copy_numbered(source: &Path, target: &Path, directory: bool) -> io::Result<PathBuf> {
    if !directory {
        let bytes = fs::read(source, MEDIA_BYTES)?;
        return fs::numbered(target, false, |candidate| {
            fs::store(candidate, &bytes, None)
        })
        .map(|created| created.expect("numbering is enabled"));
    }
    let parent = fs::directory(
        target
            .parent()
            .ok_or_else(|| invalid("Missing parent directory"))?,
    )?;
    let stage_name = format!(".egomemo-stage-{}", new_id());
    let stage_name = OsStr::new(&stage_name);
    let root = fs::create_staged_subdirectory(&parent, stage_name)?;
    let result = (|| {
        let mut count = 0;
        copy_contents(source, &root, &mut count)?;
        // On macOS, F_FULLFSYNC drains earlier fsync writes on the same
        // device. Keep the tree private until that device flush succeeds.
        root.sync_all()?;
        fs::rename_staged_folder(&parent, &root, stage_name, target)
    })();
    let published = match result {
        Ok(path) => path,
        Err(error) => {
            let _ = fs::discard_staged_folder(&parent, stage_name, &root);
            return Err(error);
        }
    };
    parent.sync_all().map_err(|error| {
        io::Error::other(format!(
            "Folder was copied to {}, but its durability could not be confirmed: {error}",
            published.display()
        ))
    })?;
    fs::check_folder_location(&published, &root)?;
    Ok(published)
}

fn copy_contents(source: &Path, destination: &File, count: &mut usize) -> io::Result<()> {
    for entry in fs::list(source, false)? {
        *count += 1;
        if *count > MAX_ENTRIES {
            return Err(invalid("Import contains too many entries"));
        }
        if protected_name(&entry.name, true) {
            continue;
        }
        let name = entry
            .path
            .file_name()
            .ok_or_else(|| invalid("Missing file name"))?;
        if entry.directory {
            let child = fs::create_staged_subdirectory(destination, name)?;
            copy_contents(&entry.path, &child, count)?;
        } else {
            fs::write_staged_file(destination, name, &fs::read(&entry.path, MEDIA_BYTES)?)?;
        }
    }
    fs::sync_to_device(destination)
}

fn lines(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = Some(text);
    std::iter::from_fn(move || {
        let text = rest.take()?;
        let Some(pos) = text.find(['\r', '\n']) else {
            return Some(text);
        };
        let skip = if text[pos..].starts_with("\r\n") {
            2
        } else {
            1
        };
        rest = Some(&text[pos + skip..]);
        Some(&text[..pos])
    })
}

fn find_hit(
    regex: &regex::Regex,
    path: &Path,
    line: usize,
    text: &str,
    exact: bool,
) -> Option<FindHit> {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let matched = regex.find_iter(text).find(|matched| {
        !exact || {
            !text[..matched.start()]
                .chars()
                .next_back()
                .is_some_and(word)
                && !text[matched.end()..].chars().next().is_some_and(word)
        }
    })?;
    let start = text[..matched.start()]
        .char_indices()
        .rev()
        .nth(99)
        .map_or(0, |(offset, _)| offset);
    let excerpt = &text[start..];
    let end = excerpt
        .char_indices()
        .nth(420)
        .map_or(excerpt.len(), |(offset, _)| offset)
        + start;
    Some(FindHit {
        path: path.to_owned(),
        line,
        text: text[start..end].to_owned(),
        from: text[start..matched.start()].encode_utf16().count(),
        to: text[start..matched.end().min(end)].encode_utf16().count(),
    })
}

fn percent_decode(text: &str) -> io::Result<String> {
    let mut source = text.bytes();
    let mut bytes = Vec::with_capacity(text.len());
    while let Some(byte) = source.next() {
        if byte == b'%' {
            let high = source.next().and_then(|b| (b as char).to_digit(16));
            let low = source.next().and_then(|b| (b as char).to_digit(16));
            let (Some(high), Some(low)) = (high, low) else {
                return Err(invalid("Invalid link encoding"));
            };
            bytes.push((high * 16 + low) as u8);
        } else {
            bytes.push(byte);
        }
    }
    String::from_utf8(bytes).map_err(|_| invalid("Invalid UTF-8 link"))
}
