mod actions;
mod drag;
mod render;
mod settings;

use std::{
    collections::{HashMap, HashSet},
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    ptr::null_mut,
    time::{Duration, Instant, SystemTime},
};

use objc::runtime::{Object, Sel};

use crate::{
    editor::{self, Editor},
    library::{Kind, Library},
    native::{self, Id, Owned, Range, Rect, Size},
    terminal::Terminal,
    workspace::{self, Bounds, Content, Edge, Mode, Record, Tab},
};

#[derive(Clone)]
pub enum Command {
    NewWindow,
    NewNote,
    NewRootNote,
    NewFolder,
    NewTemplate,
    NewTab,
    CloseTab,
    RestoreTab,
    DuplicateTab,
    PinTab,
    RenameTab,
    OpenTab(String),
    OpenPane(String),
    File(PathBuf, bool),
    FileOptions,
    ToggleFolder(PathBuf),
    ToggleExplorer,
    ImportFiles,
    ImportFolder,
    Split(Edge),
    ClosePane,
    Maximize,
    SetMode(Mode),
    TogglePreview,
    Terminal,
    RestartTerminal,
    ClearTerminal,
    TerminalLab,
    Save,
    Search,
    Find,
    Commands,
    Export,
    ExportAs,
    Settings,
    Trash,
    Recovery,
    InsertFence,
    AttachImage,
    CopyLink,
    Format(&'static str, &'static str),
    ResolveConflict,
}

#[derive(Default)]
struct Document {
    text: String,
    previous: String,
    draft: Option<String>,
    draft_pending: Option<Instant>,
    changed: Option<Instant>,
    mtime: Option<SystemTime>,
    conflict: bool,
    message: Option<String>,
}

struct Window {
    native: Owned,
    record: Record,
    commands: Vec<Command>,
    editors: HashMap<String, Editor>,
    previews: HashMap<String, (Id, PathBuf)>,
    terminals: HashMap<String, Terminal>,
    splits: HashMap<Id, String>,
    selected: Vec<PathBuf>,
    anchor: Option<PathBuf>,
    rows: Vec<PathBuf>,
    status: Id,
    active_label: Id,
    pending_passage: Option<(usize, String)>,
    lab: Option<crate::terminal::TerminalLab>,
}

pub struct App {
    pub library: Library,
    target: Id,
    windows: Vec<Window>,
    docs: HashMap<PathBuf, Document>,
    menu: Vec<Command>,
    active: usize,
    pending_session: Option<Instant>,
    last_scan: Instant,
    last_record: Option<Record>,
}

impl App {
    pub fn new(library: Library, target: Id) -> Self {
        Self {
            library,
            target,
            windows: Vec::new(),
            docs: HashMap::new(),
            menu: Vec::new(),
            active: 0,
            pending_session: None,
            last_scan: Instant::now(),
            last_record: None,
        }
    }

    fn local<'a>(&self, en: &'a str, ja: &'a str) -> &'a str {
        if self.library.settings.language == "en" {
            en
        } else {
            ja
        }
    }

    fn mode(&self, path: &Path) -> Mode {
        match Kind::of(path) {
            Kind::Markdown => match self.library.settings.mode.as_str() {
                "source" => Mode::Source,
                "preview" => Mode::Preview,
                _ => Mode::Rich,
            },
            Kind::Text => Mode::Source,
            Kind::Json | Kind::Yaml | Kind::Csv => Mode::Structure,
            _ => Mode::Preview,
        }
    }

    fn editing_mode(&self) -> Mode {
        if self.library.settings.mode == "source" {
            Mode::Source
        } else {
            Mode::Rich
        }
    }

    pub unsafe fn restore(&mut self) -> io::Result<()> {
        let legacy: serde_json::Value = self.library.load_state("session.json")?;
        let mut sessions = Vec::new();
        let mut changed_root = false;
        if let Some(rows) = legacy.as_array() {
            for row in rows.iter().take(20) {
                if let Ok(mut record) = serde_json::from_value::<Record>(row.clone()) {
                    if !record.valid()
                        || sessions
                            .iter()
                            .any(|existing: &Record| existing.id == record.id)
                    {
                        continue;
                    }
                    let managed = record.root.as_ref() == Some(&self.library.root);
                    changed_root |= !managed;
                    if !managed {
                        record.dirs.clear();
                    }
                    for tab in record
                        .workspace
                        .tabs
                        .iter_mut()
                        .chain(&mut record.workspace.closed)
                    {
                        for pane in &mut tab.panes {
                            match &mut pane.content {
                                Content::File { path, .. }
                                    if self.library.check_file(path).is_err() =>
                                {
                                    if tab.title == workspace::name(path) {
                                        tab.title.clear();
                                    }
                                    pane.content = Content::Empty;
                                    pane.view.clear();
                                }
                                Content::Terminal { cwd: Some(cwd), .. }
                                    if !record.dirs.contains(cwd)
                                        && self.library.check_dir(cwd).is_err() =>
                                {
                                    *cwd = self.library.root.clone();
                                }
                                _ => {}
                            }
                        }
                    }
                    record.root = Some(self.library.root.clone());
                    record
                        .workspace
                        .explorer
                        .expanded
                        .retain(|path| self.library.check_dir(path).is_ok());
                    sessions.push(record);
                }
            }
        }
        if changed_root
            && self
                .library
                .load_state::<serde_json::Value>("session.before-managed-notes.json")?
                .is_null()
        {
            self.library
                .write_state("session.before-managed-notes.json", &legacy)?;
        }
        if !self.library.settings.restore_session || sessions.is_empty() {
            let path = self.library.start_note()?;
            let content = Content::file(path, self.editing_mode());
            sessions = vec![Record::new(
                self.library.root.clone(),
                content,
                self.library.settings.explorer_visible,
            )];
        } else if changed_root {
            let pane = sessions[0].workspace.tab_mut().active_pane();
            if matches!(pane.content, Content::Empty) {
                pane.content = Content::file(self.library.start_note()?, self.editing_mode());
            }
        }
        self.make_menu();
        for record in sessions {
            self.add_window(record);
        }
        self.queue_session();
        Ok(())
    }

    unsafe fn add_window(&mut self, record: Record) {
        let bounds = record.bounds.filter(|bounds| {
            (720..=4000).contains(&bounds.width) && (480..=2400).contains(&bounds.height)
        });
        let rect = bounds.map_or(Rect::new(0.0, 0.0, 1180.0, 760.0), |bounds| {
            Rect::new(0.0, 0.0, bounds.width as f64, bounds.height as f64)
        });
        let window: Id = msg_send![class!(NSWindow), alloc];
        let window = Owned::take(
            msg_send![window, initWithContentRect: rect styleMask: 15_usize backing: 2_usize defer: false],
        );
        let _: () = msg_send![*window, setReleasedWhenClosed: false];
        let _: () = msg_send![*window, setMinSize: Size { width: 720.0, height: 480.0 }];
        let _: () = msg_send![*window, setTitle: native::ns("Memo Workspace")];
        let _: () = msg_send![*window, setDelegate: self.target];
        let _: () = msg_send![*window, center];
        if let Some(bounds) = bounds {
            let screen: Id = msg_send![*window, screen];
            if !screen.is_null() {
                let display: Rect = msg_send![screen, visibleFrame];
                let origin: crate::native::Point = crate::native::Point {
                    x: bounds.x as f64,
                    y: bounds.y as f64,
                };
                if origin.x >= display.origin.x - 20.0
                    && origin.y >= display.origin.y - 20.0
                    && origin.x < display.origin.x + display.size.width - 200.0
                    && origin.y < display.origin.y + display.size.height - 140.0
                {
                    let _: () = msg_send![*window, setFrameOrigin: origin];
                }
            }
        }
        self.active = self.windows.len();
        self.windows.push(Window {
            native: window,
            record,
            commands: Vec::new(),
            editors: HashMap::new(),
            previews: HashMap::new(),
            terminals: HashMap::new(),
            splits: HashMap::new(),
            selected: Vec::new(),
            anchor: None,
            rows: Vec::new(),
            status: null_mut(),
            active_label: null_mut(),
            pending_passage: None,
            lab: None,
        });
        self.render(self.active, true);
        let window = *self.windows[self.active].native;
        let _: () = msg_send![window, makeKeyAndOrderFront: null_mut::<Object>()];
        if self.windows[self.active].record.maximized {
            let _: () = msg_send![window, zoom: null_mut::<Object>()];
        }
    }

    pub unsafe fn invoke(&mut self, command: Command) {
        if let Err(error) = self.execute(command) {
            native::message(
                self.local("Action could not be completed", "操作できませんでした"),
                &error.to_string(),
            );
        }
    }

    pub unsafe fn handle_sender(&mut self, sender: Id, tag: isize) {
        let app: Id = msg_send![class!(NSApplication), sharedApplication];
        let key: Id = msg_send![app, keyWindow];
        if let Some(index) = self.windows.iter().position(|window| *window.native == key) {
            self.active = index;
        }
        if let Some(pane) = drag::pane_for(sender) {
            self.select_pane(key, &pane);
        }
        let command = if tag >= render::WINDOW_COMMAND {
            self.windows
                .get(self.active)
                .and_then(|window| window.commands.get((tag - render::WINDOW_COMMAND) as usize))
        } else if tag >= 1 {
            self.menu.get(tag as usize - 1)
        } else {
            None
        };
        if let Some(command) = command.cloned() {
            self.invoke(command);
        }
    }

    fn ensure_doc(&mut self, path: &Path) -> io::Result<&mut Document> {
        use std::collections::hash_map::Entry;
        match self.docs.entry(path.to_owned()) {
            Entry::Occupied(entry) => Ok(entry.into_mut()),
            Entry::Vacant(entry) => {
                let text = self.library.read(path)?;
                Ok(entry.insert(Document {
                    previous: text.clone(),
                    text,
                    mtime: modified(path),
                    ..Document::default()
                }))
            }
        }
    }

    pub unsafe fn editor_focussed(&mut self, text: Id) {
        if let Some((index, pane)) = self.editor_pane(text) {
            self.active = index;
            self.windows[index].record.workspace.tab_mut().active = pane;
            self.refresh_status(index);
            self.queue_session();
        }
    }

    pub unsafe fn editor_changed(&mut self, text: Id) {
        let Some((index, pane)) = self.editor_pane(text) else {
            return;
        };
        let window = &mut self.windows[index];
        let tab = window.record.workspace.tab_mut();
        tab.active = pane.clone();
        let Some(path) = tab.active_pane().content.path().cloned() else {
            return;
        };
        let editor = &window.editors[&pane];
        let input = editor.content();
        let marked: bool = msg_send![text, hasMarkedText];
        if marked {
            return;
        }
        let Some(doc) = self.docs.get_mut(&path) else {
            return;
        };
        if input == doc.text {
            return;
        }
        doc.text = input;
        doc.changed = Some(Instant::now());
        doc.message = None;
        if doc.text.len() < 512 * 1024 {
            let selected = editor.selection();
            editor.style(&doc.text, &self.library.settings);
            editor.select(selected, false);
        }
        doc.draft_pending.get_or_insert_with(Instant::now);
        self.update_views(&path, text, false);
    }

    pub unsafe fn editor_command(&mut self, text: Id, command: Sel) -> bool {
        let Some((index, pane)) = self.editor_pane(text) else {
            return false;
        };
        let editor = &self.windows[index].editors[&pane];
        let selection = editor.selection();
        let result = if command == sel!(insertTab:) {
            " ".repeat(self.library.settings.tab_size as usize)
        } else if command == sel!(insertNewline:) && self.library.settings.auto_indent {
            let text = editor.content();
            let at = editor::byte_index(&text, selection.location);
            let line = text[..at].rsplit('\n').next().unwrap_or_default();
            let indent: String = line
                .chars()
                .take_while(|character| matches!(character, ' ' | '\t'))
                .collect();
            if indent.is_empty() {
                return false;
            }
            format!("\n{indent}")
        } else {
            return false;
        };
        let _: () = msg_send![text, insertText: native::ns(&result) replacementRange: selection];
        self.editor_changed(text);
        true
    }

    fn editor_pane(&self, editor: Id) -> Option<(usize, String)> {
        self.windows.iter().enumerate().find_map(|(index, window)| {
            window.editors.iter().find_map(|(pane, candidate)| {
                (candidate.text == editor).then(|| (index, pane.clone()))
            })
        })
    }

    fn write_draft(&mut self, path: &Path) -> io::Result<()> {
        let Some(doc) = self.docs.get_mut(path) else {
            return Ok(());
        };
        if doc.draft_pending.take().is_none() {
            return Ok(());
        }
        match self
            .library
            .save_draft(doc.draft.as_deref(), path, &doc.text, Some(&doc.previous))
        {
            Ok(id) => {
                doc.draft = Some(id);
                Ok(())
            }
            Err(error) => {
                doc.draft_pending = Some(Instant::now());
                doc.message = Some(error.to_string());
                Err(error)
            }
        }
    }

    unsafe fn save_doc(&mut self, path: &Path) -> io::Result<()> {
        let Some(doc) = self.docs.get_mut(path) else {
            return Ok(());
        };
        if doc.conflict {
            return Err(io::Error::new(
                ErrorKind::AlreadyExists,
                "The file changed outside the app. Resolve the conflict before saving.",
            ));
        }
        if doc.text == doc.previous && doc.draft.is_none() && doc.draft_pending.is_none() {
            doc.changed = None;
            return Ok(());
        }
        let result = if doc.previous == doc.text {
            Ok(())
        } else {
            self.library.write(path, &doc.text, &doc.previous)
        };
        if let Err(error) = result {
            doc.conflict = matches!(error.kind(), ErrorKind::AlreadyExists | ErrorKind::NotFound);
            doc.message = Some(error.to_string());
            doc.changed = None;
            return Err(error);
        }
        doc.previous.clone_from(&doc.text);
        doc.mtime = modified(path);
        doc.changed = None;
        doc.message = None;
        doc.draft_pending = None;
        if let Some(draft) = doc.draft.take() {
            self.library.discard_draft(&draft)?;
        }
        self.update_views(path, null_mut(), true);
        Ok(())
    }

    unsafe fn update_views(&mut self, path: &Path, source: Id, preview: bool) {
        let Some(doc) = self.docs.get(path) else {
            return;
        };
        for index in 0..self.windows.len() {
            let window = &self.windows[index];
            for pane in &window.record.workspace.tab().panes {
                if pane
                    .content
                    .path()
                    .is_some_and(|candidate| candidate == path)
                {
                    if let Some(editor) = window
                        .editors
                        .get(&pane.id)
                        .filter(|editor| editor.text != source)
                    {
                        editor.set_content(&doc.text, &self.library.settings);
                    } else if preview {
                        if let Some((view, _)) = window.previews.get(&pane.id) {
                            crate::previews::refresh(*view, &self.library, path, &doc.text);
                        }
                    }
                }
            }
        }
        for index in 0..self.windows.len() {
            self.refresh_status(index);
        }
    }

    fn queue_session(&mut self) {
        self.pending_session = Some(Instant::now());
    }

    unsafe fn persist(&mut self) -> io::Result<()> {
        for window in &mut self.windows {
            Self::snapshot_editors(window);
        }
        let mut records: Vec<_> = self.windows.iter().map(|window| &window.record).collect();
        if records.is_empty() {
            records.extend(self.last_record.as_ref());
        }
        self.library.write_state("session.json", &records)?;
        self.pending_session = None;
        Ok(())
    }

    unsafe fn snapshot_editors(window: &mut Window) {
        for pane in &mut window.record.workspace.tab_mut().panes {
            if let Some(editor) = window.editors.get(&pane.id) {
                let selection = editor.selection();
                pane.view
                    .insert("anchor".to_owned(), selection.location.into());
                pane.view.insert(
                    "head".to_owned(),
                    (selection.location + selection.length).into(),
                );
                let scroll: Id = msg_send![*editor.scroll, contentView];
                let visible: Rect = msg_send![scroll, bounds];
                pane.view
                    .insert("scroll".to_owned(), visible.origin.y.into());
            } else if let Some((preview, _)) = window.previews.get(&pane.id) {
                crate::previews::save_state(*preview, &mut pane.view);
            }
        }
    }

    pub unsafe fn window_changed(&mut self, native: Id) {
        if let Some(window) = self
            .windows
            .iter_mut()
            .find(|window| *window.native == native)
        {
            let frame: Rect = msg_send![native, frame];
            let maximized: bool = msg_send![native, isZoomed];
            let mask: usize = msg_send![native, styleMask];
            window.record.bounds = Some(Bounds {
                x: frame.origin.x as i32,
                y: frame.origin.y as i32,
                width: frame.size.width as i32,
                height: frame.size.height as i32 - 28,
            });
            window.record.maximized = maximized;
            window.record.fullscreen = mask & (1 << 14) != 0;
            self.queue_session();
        }
    }

    pub unsafe fn window_closing(&mut self, native: Id) {
        if let Some(index) = self
            .windows
            .iter()
            .position(|window| *window.native == native)
        {
            Self::snapshot_editors(&mut self.windows[index]);
            self.last_record = Some(self.windows.remove(index).record);
            self.active = self.active.min(self.windows.len().saturating_sub(1));
            self.queue_session();
        }
    }

    pub unsafe fn split_resized(&mut self, split: Id) {
        if let Some(window) = self
            .windows
            .iter_mut()
            .find(|window| window.splits.contains_key(&split))
        {
            let branch = &window.splits[&split];
            let subviews: Id = msg_send![split, subviews];
            let count: usize = msg_send![subviews, count];
            if count != 2 {
                return;
            }
            let first: Id = msg_send![subviews, firstObject];
            let first: Rect = msg_send![first, frame];
            let bounds: Rect = msg_send![split, bounds];
            let vertical: bool = msg_send![split, isVertical];
            let (first, all) = if vertical {
                (first.size.width, bounds.size.width)
            } else {
                (first.size.height, bounds.size.height)
            };
            if all > 0.0 {
                let ratio = first / all;
                if branch == "explorer" {
                    window.record.workspace.explorer.width = first.clamp(160.0, 560.0);
                } else {
                    window
                        .record
                        .workspace
                        .tab_mut()
                        .layout
                        .resize(branch, ratio);
                }
                self.queue_session();
            }
        }
    }

    pub unsafe fn tick(&mut self) {
        let now = Instant::now();
        for window in &mut self.windows {
            for terminal in window.terminals.values_mut() {
                terminal.update();
            }
            if let Some(lab) = &mut window.lab {
                lab.update();
            }
        }
        let drafts: Vec<_> = self
            .docs
            .iter()
            .filter(|(_, doc)| {
                doc.draft_pending.is_some_and(|started| {
                    now.duration_since(started) >= Duration::from_millis(150)
                })
            })
            .map(|(path, _)| path.clone())
            .collect();
        for path in drafts {
            if let Err(error) = self.write_draft(&path) {
                eprintln!("{error}");
            }
        }
        if self.library.settings.autosave {
            let delay = Duration::from_millis(self.library.settings.autosave_ms);
            let paths: Vec<_> = self
                .docs
                .iter()
                .filter(|(_, doc)| {
                    !doc.conflict
                        && doc
                            .changed
                            .is_some_and(|changed| now.duration_since(changed) >= delay)
                })
                .map(|(path, _)| path.clone())
                .collect();
            for path in paths {
                if let Err(error) = self.save_doc(&path) {
                    eprintln!("{error}");
                }
            }
        }
        if now.duration_since(self.last_scan) >= Duration::from_millis(700) {
            self.last_scan = now;
            let mut paths = Vec::new();
            for (path, document) in &mut self.docs {
                let mtime = modified(path);
                if mtime == document.mtime {
                    continue;
                }
                document.mtime = mtime;
                match self.library.read(path) {
                    Ok(content) if content == document.previous => {
                        if document.conflict && document.text != document.previous {
                            document.changed = Some(now);
                        }
                        document.conflict = false;
                        document.message = None;
                    }
                    Ok(content)
                        if document.text == document.previous && document.draft.is_none() =>
                    {
                        document.conflict = false;
                        document.previous.clone_from(&content);
                        document.text = content;
                        document.message = Some("Reloaded from disk".into());
                    }
                    Ok(_) | Err(_) => {
                        document.conflict = true;
                        document.message = Some("File changed or was removed on disk".into());
                    }
                }
                paths.push(path.clone());
            }
            for path in paths {
                self.update_views(&path, null_mut(), true);
            }
        }
        if self
            .pending_session
            .is_some_and(|started| now.duration_since(started) >= Duration::from_millis(300))
        {
            if let Err(error) = self.persist() {
                eprintln!("Could not save workspace: {error}");
                self.pending_session = None;
            }
        }
    }

    pub unsafe fn quitting(&mut self) -> bool {
        for path in self.docs.keys().cloned().collect::<Vec<_>>() {
            if let Err(error) = self.write_draft(&path) {
                eprintln!("{error}");
            }
        }
        if self.library.settings.autosave {
            for path in self.docs.keys().cloned().collect::<Vec<_>>() {
                if let Err(error) = self.save_doc(&path) {
                    eprintln!("{error}");
                }
            }
        }
        if let Err(error) = self.persist() {
            eprintln!("{error}");
        }
        for window in &mut self.windows {
            window.terminals.clear();
        }
        true
    }

    unsafe fn editor_for_active(&self) -> Option<&Editor> {
        let window = self.windows.get(self.active)?;
        window.editors.get(&window.record.workspace.tab().active)
    }
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::symlink_metadata(path)
        .and_then(|metadata| metadata.modified())
        .ok()
}
