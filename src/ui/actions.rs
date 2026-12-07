use super::*;
use crate::{
    library::Search,
    native::{dialog, ns, string},
};
use percent_encoding::{percent_decode_str, utf8_percent_encode, NON_ALPHANUMERIC};

const SHIFT: usize = 1 << 17;
const COMMAND: usize = 1 << 20;
const PASSAGE: &str = "#egomemo-text=";

impl App {
    pub(super) unsafe fn execute(&mut self, command: Command) -> io::Result<()> {
        match command {
            Command::NewWindow => {
                if self.windows.len() < 20 {
                    let record = Record::new(
                        self.library.root.clone(),
                        Content::Empty,
                        self.library.settings.explorer_visible,
                    );
                    self.add_window(record);
                    self.queue_session();
                }
                return Ok(());
            }
            Command::Settings => return self.settings_dialog(),
            Command::Trash => return self.trash_dialog(),
            Command::Recovery => return self.recovery_dialog(),
            _ => {}
        }
        if self.windows.is_empty() {
            return Ok(());
        }
        let active = self.active;
        Self::snapshot_editors(&mut self.windows[active]);
        let workspace = &mut self.windows[active].record.workspace;
        let mut redraw = true;
        match command {
            Command::NewNote | Command::NewRootNote => {
                let dir = if matches!(command, Command::NewRootNote) {
                    self.library.root.clone()
                } else {
                    self.selected_dir()
                };
                let path = self.library.new_note(&dir, "")?;
                self.open_file(path, true)?;
            }
            Command::NewTemplate => {
                let templates = self.library.settings.templates();
                let titles: Vec<_> = templates
                    .iter()
                    .map(|template| template.name.clone())
                    .collect();
                if let Some(at) = native::choose(
                    self.local("New from Template", "テンプレートから作成"),
                    &titles,
                ) {
                    let path = self
                        .library
                        .new_note(&self.selected_dir(), &templates[at].content)?;
                    self.open_file(path, true)?;
                }
            }
            Command::NewFolder => {
                if let Some(name) = native::ask(self.local("New Folder", "新規フォルダ"), "")
                {
                    let dir = self.selected_dir();
                    let path = self.library.new_folder(&dir, &name)?;
                    self.windows[active].selected = vec![path];
                }
            }
            Command::NewTab => workspace.add_tab(Tab::new(Content::Empty)),
            Command::CloseTab => {
                let ids: HashSet<_> = workspace
                    .tab()
                    .panes
                    .iter()
                    .map(|pane| pane.id.clone())
                    .collect();
                workspace.close_tab();
                self.windows[active]
                    .terminals
                    .retain(|id, _| !ids.contains(id));
            }
            Command::RestoreTab => workspace.reopen(),
            Command::DuplicateTab => workspace.add_tab(workspace.tab().duplicate()),
            Command::PinTab => workspace.tab_mut().pinned = !workspace.tab().pinned,
            Command::RenameTab => {
                if let Some(title) = native::ask("Rename Tab", &workspace.tab().label()) {
                    workspace.tab_mut().title = title.chars().take(192).collect();
                }
            }
            Command::OpenTab(id) => {
                if workspace.tabs.iter().any(|tab| tab.id == id) {
                    workspace.active = id;
                    self.windows[active].lab = None;
                }
            }
            Command::OpenPane(id) => {
                if workspace.tab().panes.iter().any(|pane| pane.id == id) {
                    workspace.tab_mut().active = id;
                    self.refresh_status(active);
                    redraw = false;
                    self.pane_actions()?;
                }
            }
            Command::File(path, directory) => {
                let mods: usize = msg_send![class!(NSEvent), modifierFlags];
                if mods & (COMMAND | SHIFT) != 0 {
                    let window = &mut self.windows[active];
                    if mods & SHIFT != 0 {
                        let anchor = window
                            .anchor
                            .as_ref()
                            .and_then(|anchor| window.rows.iter().position(|row| row == anchor));
                        let at = window.rows.iter().position(|row| row == &path);
                        if let (Some(anchor), Some(at)) = (anchor, at) {
                            let range = &window.rows[anchor.min(at)..=anchor.max(at)];
                            window.selected = range.to_vec();
                        }
                    } else if window.selected.contains(&path) {
                        window.selected.retain(|item| item != &path);
                    } else {
                        window.selected.push(path.clone());
                        window.anchor = Some(path);
                    }
                } else {
                    self.windows[active].selected = vec![path.clone()];
                    self.windows[active].anchor = Some(path.clone());
                    if directory {
                        self.execute(Command::ToggleFolder(path))?;
                        redraw = false;
                    } else {
                        self.open_file(path, false)?;
                    }
                }
            }
            Command::ToggleFolder(path) => {
                if workspace.explorer.expanded.contains(&path) {
                    workspace.explorer.expanded.retain(|item| item != &path);
                } else {
                    workspace.explorer.expanded.push(path);
                }
            }
            Command::FileOptions => {
                self.file_actions()?;
                redraw = false;
            }
            Command::ToggleExplorer => workspace.explorer.visible = !workspace.explorer.visible,
            Command::ImportFiles | Command::ImportFolder => {
                let folders = matches!(command, Command::ImportFolder);
                let paths = native::panel_files(folders, true);
                self.import_paths(None, &paths);
                redraw = false;
            }
            Command::Split(edge) => workspace.tab_mut().split(edge, Content::Empty),
            Command::ClosePane => {
                let id = workspace.tab().active.clone();
                if self.windows[active]
                    .terminals
                    .get(&id)
                    .is_some_and(|terminal| terminal.running())
                    && dialog(
                        self.local(
                            "Close the running terminal?",
                            "実行中のターミナルを閉じますか？",
                        ),
                        "",
                        &["Cancel", "Close"],
                        null_mut(),
                    ) != 1
                {
                    return Ok(());
                }
                self.windows[active].record.workspace.tab_mut().close_pane();
                self.windows[active].terminals.remove(&id);
            }
            Command::Maximize => {
                let tab = workspace.tab_mut();
                tab.maximized = if tab.maximized.is_some() {
                    None
                } else {
                    Some(tab.active.clone())
                };
            }
            Command::SetMode(mode) => {
                if let Content::File {
                    path,
                    mode: current,
                    edit_mode,
                    ..
                } = &mut workspace.tab_mut().active_pane().content
                {
                    if Kind::of(path).editable() || !mode.is_editor() {
                        if mode.is_editor() {
                            *edit_mode = Some(mode);
                        }
                        *current = mode;
                    }
                }
            }
            Command::TogglePreview => {
                let default = if self.library.settings.mode == "source" {
                    Mode::Source
                } else {
                    Mode::Rich
                };
                if let Content::File {
                    path,
                    mode,
                    edit_mode,
                    ..
                } = &mut workspace.tab_mut().active_pane().content
                {
                    if Kind::of(path).editable() {
                        if mode.is_editor() {
                            *edit_mode = Some(*mode);
                            *mode = Mode::Preview;
                        } else {
                            *mode = edit_mode.unwrap_or(if Kind::of(path) == Kind::Markdown {
                                default
                            } else {
                                Mode::Source
                            });
                        }
                    }
                }
            }
            Command::Terminal => {
                let cwd = match self.library.settings.terminal_dir.as_str() {
                    "home" => None,
                    "selected" => Some(self.selected_dir()),
                    "choose" => {
                        let Some(cwd) = native::panel_files(true, false).into_iter().next() else {
                            return Ok(());
                        };
                        let dirs = &mut self.windows[active].record.dirs;
                        if !dirs.contains(&cwd) {
                            dirs.push(cwd.clone());
                        }
                        Some(cwd)
                    }
                    _ => Some(self.library.root.clone()),
                };
                let title = cwd.as_ref().map_or_else(
                    || "Terminal".into(),
                    |path| format!("Terminal · {}", workspace::name(path)),
                );
                let content = Content::Terminal {
                    cwd,
                    shell: self.library.settings.shell.clone(),
                    title,
                };
                let workspace = &mut self.windows[active].record.workspace;
                if matches!(workspace.tab_mut().active_pane().content, Content::Empty) {
                    workspace.tab_mut().active_pane().content = content;
                } else if workspace.tab().panes.len() < workspace::MAX_PANES {
                    workspace.tab_mut().split(Edge::Right, content);
                } else {
                    workspace.add_tab(Tab::new(content));
                }
            }
            Command::ClearTerminal => {
                let id = workspace.tab().active.clone();
                if let Some(terminal) = self.windows[active].terminals.get_mut(&id) {
                    terminal.clear();
                }
                redraw = false;
            }
            Command::RestartTerminal => {
                let pane = workspace.tab().active.clone();
                self.windows[active].terminals.remove(&pane);
            }
            Command::TerminalLab => {
                let window = &mut self.windows[active];
                window.lab = if window.lab.is_some() {
                    None
                } else {
                    Some(crate::terminal::TerminalLab::new(
                        self.library.settings.terminal_theme == "light",
                    ))
                };
            }
            Command::Save => {
                if let Some(path) = self.active_path() {
                    if let Err(error) = self.save_doc(&path) {
                        self.refresh_status(active);
                        return Err(error);
                    }
                }
                redraw = false;
            }
            Command::Search | Command::Find => {
                self.search_dialog(matches!(command, Command::Find))?;
                redraw = false;
            }
            Command::Commands => {
                self.command_picker()?;
                redraw = false;
            }
            Command::Export | Command::ExportAs => {
                self.export_active(matches!(command, Command::ExportAs))?;
                redraw = false;
            }
            Command::InsertFence => {
                self.insert_text("```mermaid\nflowchart TD\n\n```\n", "", true)?;
                redraw = false;
            }
            Command::AttachImage => {
                let path = self
                    .active_path()
                    .ok_or_else(|| io::Error::other("Open a Markdown note first"))?;
                if let Some(image) = native::panel_files(false, false).into_iter().next() {
                    let href = self.library.import_image(&path, &image)?;
                    self.insert_text(
                        &format!("![{}]({href})", workspace::name(&image)),
                        "",
                        false,
                    )?;
                }
                redraw = false;
            }
            Command::CopyLink => {
                self.copy_link()?;
                redraw = false;
            }
            Command::Format(begin, end) => {
                self.insert_text(begin, end, false)?;
                redraw = false;
            }
            Command::ResolveConflict => {
                self.resolve_conflict()?;
                redraw = false;
            }
            Command::NewWindow | Command::Settings | Command::Trash | Command::Recovery => {
                unreachable!()
            }
        }
        if redraw {
            self.render(active, true);
            self.queue_session();
        }
        Ok(())
    }

    pub(super) fn active_path(&mut self) -> Option<PathBuf> {
        self.windows
            .get_mut(self.active)?
            .record
            .workspace
            .tab_mut()
            .active_pane()
            .content
            .path()
            .cloned()
    }

    fn selected_dir(&self) -> PathBuf {
        let path = self.windows.get(self.active).and_then(|window| {
            window
                .selected
                .last()
                .or(window.record.workspace.explorer.selected.as_ref())
        });
        match path {
            Some(path) if self.library.check_dir(path).is_ok() => path.clone(),
            Some(path) => path.parent().unwrap_or(&self.library.root).to_path_buf(),
            None => self.library.root.clone(),
        }
    }

    pub(super) fn open_file(&mut self, path: PathBuf, new_tab: bool) -> io::Result<()> {
        self.library.check_file(&path)?;
        self.library.record_recent(&path)?;
        let mode = self.mode(&path);
        self.open_content(Content::file(path, mode), new_tab);
        Ok(())
    }

    fn open_content(&mut self, content: Content, new_tab: bool) {
        let window = &mut self.windows[self.active];
        window.lab = None;
        let workspace = &mut window.record.workspace;
        if new_tab {
            if matches!(workspace.tab_mut().active_pane().content, Content::Empty)
                && workspace.tab().panes.len() == 1
            {
                workspace.tab_mut().active_pane().content = content;
            } else {
                workspace.add_tab(Tab::new(content));
            }
        } else {
            let pane = workspace.tab_mut().active_pane();
            window.terminals.remove(&pane.id);
            pane.content = content;
            pane.view.clear();
        }
    }

    pub unsafe fn open_link(&mut self, path: PathBuf, passage: Option<(usize, String)>) {
        if self.windows.is_empty() {
            return;
        }
        Self::snapshot_editors(&mut self.windows[self.active]);
        let _ = self.library.record_recent(&path);
        self.open_content(Content::file(path, Mode::Preview), true);
        self.windows[self.active].pending_passage = passage;
        self.render(self.active, true);
        self.queue_session();
    }

    pub unsafe fn import_paths(&mut self, target: Option<(Id, &str)>, files: &[PathBuf]) {
        if files.is_empty() {
            return;
        }
        if self.windows.is_empty() {
            self.invoke(Command::NewWindow);
        }
        if let Some((window, pane)) = target {
            self.select_pane(window, pane);
        }
        let active = self.active;
        Self::snapshot_editors(&mut self.windows[active]);
        let dir = self.selected_dir();
        let mut errors = Vec::new();
        let mut shown = false;
        for source in files {
            let entry = self.library.import(source, &dir);
            match entry {
                Ok(entry) if entry.directory => {
                    self.windows[active]
                        .record
                        .workspace
                        .explorer
                        .expanded
                        .push(entry.path);
                }
                Ok(entry) => {
                    if let Err(error) = self.open_file(entry.path, shown) {
                        errors.push(error.to_string());
                    } else {
                        shown = true;
                    }
                }
                Err(error) => errors.push(format!("{}: {error}", workspace::name(source))),
            }
        }
        self.render(active, true);
        self.queue_session();
        if !errors.is_empty() {
            native::message(self.local("Import", "取り込み"), &errors.join("\n"));
        }
    }

    pub unsafe fn drop_files(&mut self, window: Id, pane: &str, files: &[PathBuf]) {
        self.import_paths(Some((window, pane)), files);
    }

    pub unsafe fn select_pane(&mut self, window: Id, pane: &str) {
        if let Some(index) = self
            .windows
            .iter()
            .position(|candidate| *candidate.native == window)
        {
            self.active = index;
            let tab = self.windows[index].record.workspace.tab_mut();
            if tab.panes.iter().any(|candidate| candidate.id == pane) {
                tab.active = pane.to_owned();
                self.refresh_status(index);
                self.queue_session();
            }
        }
    }

    pub unsafe fn drop_pane(&mut self, window: Id, source: &str, target: &str, edge: Option<Edge>) {
        if let Some(index) = self
            .windows
            .iter()
            .position(|candidate| *candidate.native == window)
        {
            Self::snapshot_editors(&mut self.windows[index]);
            self.windows[index]
                .record
                .workspace
                .tab_mut()
                .relocate(source, target, edge);
            self.render(index, true);
            self.queue_session();
        }
    }

    unsafe fn command_picker(&mut self) -> io::Result<()> {
        let choices = [
            ("New Note", Command::NewNote),
            ("New from Template", Command::NewTemplate),
            ("New Folder", Command::NewFolder),
            ("Search Notes", Command::Search),
            ("Find in Notes", Command::Find),
            ("Import Files", Command::ImportFiles),
            ("Import Folder", Command::ImportFolder),
            ("New Tab", Command::NewTab),
            ("Duplicate Tab", Command::DuplicateTab),
            ("Reopen Closed Tab", Command::RestoreTab),
            ("Toggle Explorer", Command::ToggleExplorer),
            ("Split Right", Command::Split(Edge::Right)),
            ("Split Down", Command::Split(Edge::Bottom)),
            ("Open Terminal", Command::Terminal),
            ("Terminal Lab", Command::TerminalLab),
            ("Export", Command::Export),
            ("Settings", Command::Settings),
            ("Trash", Command::Trash),
            ("Recover Drafts", Command::Recovery),
        ];
        let query = native::ask(self.local("Find a Command", "コマンドを検索"), "")
            .unwrap_or_default()
            .to_lowercase();
        let matching: Vec<_> = choices
            .iter()
            .filter(|(label, _)| label.to_lowercase().contains(&query))
            .collect();
        let titles: Vec<_> = matching
            .iter()
            .map(|(label, _)| (*label).to_owned())
            .collect();
        if let Some(at) = native::choose(self.local("Commands", "コマンド"), &titles) {
            self.execute(matching[at].1.clone())?;
        }
        Ok(())
    }

    unsafe fn file_actions(&mut self) -> io::Result<()> {
        let selected = self.windows[self.active].selected.clone();
        let actions = [
            "New Note",
            "New Note at Top Level",
            "New from Template",
            "New Folder",
            "Import Files",
            "Import Folder",
            "Toggle Bookmark",
            "Rename",
            "Move to Folder",
            "Duplicate",
            "Export Selected",
            "Move Selected to Trash",
        ];
        let Some(choice) = native::choose(self.local("Notes", "メモ"), &actions.map(str::to_owned))
        else {
            return Ok(());
        };
        match choice {
            0 => self.execute(Command::NewNote),
            1 => self.execute(Command::NewRootNote),
            2 => self.execute(Command::NewTemplate),
            3 => self.execute(Command::NewFolder),
            4 => self.execute(Command::ImportFiles),
            5 => self.execute(Command::ImportFolder),
            6 => {
                for path in selected {
                    self.library.toggle_pin(&path)?;
                }
                self.render(self.active, false);
                Ok(())
            }
            7 => {
                if let Some(path) = selected.last() {
                    if let Some(name) = native::ask("Rename", &workspace::name(path)) {
                        self.flush_prefix(path)?;
                        let renamed = self.library.rename(path, &name)?;
                        self.replace_path(path, Some(&renamed));
                        self.render(self.active, true);
                    }
                }
                Ok(())
            }
            8 => {
                let directories: Vec<_> = std::iter::once(self.library.root.clone())
                    .chain(
                        self.library
                            .files()?
                            .into_iter()
                            .filter(|entry| entry.directory)
                            .map(|entry| entry.path),
                    )
                    .collect();
                let choices: Vec<_> = directories
                    .iter()
                    .map(|dir| self.relative_label(dir))
                    .collect();
                if let Some(at) = native::choose("Move to Folder", &choices) {
                    for path in outer_paths(selected) {
                        self.flush_prefix(&path)?;
                        let moved = self.library.move_to(&path, &directories[at])?;
                        self.replace_path(&path, Some(&moved));
                    }
                    self.render(self.active, true);
                }
                Ok(())
            }
            9 => {
                for path in outer_paths(selected) {
                    self.flush_prefix(&path)?;
                    let dir = path.parent().unwrap_or(&self.library.root);
                    self.library.duplicate(&path, dir)?;
                }
                self.render(self.active, false);
                Ok(())
            }
            10 => self.export_paths(outer_paths(selected), false),
            11 => {
                let paths = outer_paths(selected);
                if paths.is_empty() {
                    return Ok(());
                }
                let title = if self.library.settings.use_trash {
                    format!("Move {} to Trash?", paths.len())
                } else {
                    format!("Permanently delete {}?", paths.len())
                };
                if (self.library.settings.confirm_delete || !self.library.settings.use_trash)
                    && dialog(&title, "", &["Cancel", "Delete"], null_mut()) != 1
                {
                    return Ok(());
                }
                for path in &paths {
                    self.flush_prefix(path)?;
                }
                for path in paths {
                    if self.library.settings.use_trash {
                        self.library.trash(&path)?;
                    } else {
                        self.library.remove_permanently(&path)?;
                    }
                    self.replace_path(&path, None);
                }
                self.render(self.active, true);
                self.queue_session();
                Ok(())
            }
            _ => Ok(()),
        }
    }

    unsafe fn pane_actions(&mut self) -> io::Result<()> {
        let commands = [
            ("Split Left", Command::Split(Edge::Left)),
            ("Split Right", Command::Split(Edge::Right)),
            ("Split Up", Command::Split(Edge::Top)),
            ("Split Down", Command::Split(Edge::Bottom)),
            ("Maximize / Restore Pane", Command::Maximize),
            ("Source", Command::SetMode(Mode::Source)),
            ("Formatted Markdown", Command::SetMode(Mode::Rich)),
            ("Preview", Command::SetMode(Mode::Preview)),
            ("Structured", Command::SetMode(Mode::Structure)),
            ("Export Copy", Command::ExportAs),
            ("Copy Note Link", Command::CopyLink),
            ("Insert Mermaid Block", Command::InsertFence),
            ("Attach Image", Command::AttachImage),
            ("Restart Terminal", Command::RestartTerminal),
            ("Clear Terminal", Command::ClearTerminal),
        ];
        let titles: Vec<_> = commands
            .iter()
            .map(|(title, _)| (*title).to_owned())
            .collect();
        if let Some(at) = native::choose(self.local("Pane Actions", "ペインの操作"), &titles)
        {
            self.execute(commands[at].1.clone())?;
        }
        Ok(())
    }

    fn relative_label(&self, path: &Path) -> String {
        path.strip_prefix(&self.library.root)
            .unwrap_or(path)
            .to_string_lossy()
            .into_owned()
    }

    unsafe fn search_dialog(&mut self, body: bool) -> io::Result<()> {
        let title = if body {
            self.local("Find in Notes", "本文を検索")
        } else {
            self.local("Search Notes", "メモを検索")
        };
        let Some(query) = native::ask(title, "") else {
            return Ok(());
        };
        let (mut words, mut ext, mut flags) = (Vec::new(), "", 0_u8);
        for piece in query.split_whitespace() {
            if let Some(extension) = piece.strip_prefix("ext:") {
                ext = extension;
            } else if piece == "case:true" {
                flags |= 1;
            } else if piece == "regex:true" {
                flags |= 2;
            } else if piece == "exact:true" {
                flags |= 4;
            } else {
                words.push(piece);
            }
        }
        let query = words.join(" ");
        let paths: Vec<_> = if body {
            self.library
                .search(Search {
                    query: &query,
                    extension: ext,
                    exact: flags & 4 != 0,
                    regex: flags & 2 != 0,
                    sensitive: flags & 1 != 0,
                })?
                .into_iter()
                .map(|hit| {
                    let title = format!(
                        "{} · {} · {}",
                        self.relative_label(&hit.path),
                        hit.line,
                        hit.text
                    );
                    (
                        hit.path,
                        title,
                        (hit.line > 0).then_some((hit.line, hit.from, hit.to)),
                    )
                })
                .collect()
        } else {
            let lower = query.to_lowercase();
            let mut paths: Vec<_> = self
                .library
                .files()?
                .into_iter()
                .filter(|entry| !entry.directory)
                .filter_map(|entry| {
                    let title = self.relative_label(&entry.path);
                    let ext_matches = ext.is_empty()
                        || entry
                            .path
                            .extension()
                            .is_some_and(|value| value.eq_ignore_ascii_case(ext));
                    let mut path = title.to_lowercase();
                    let name_matches = path.contains(&lower)
                        || lower.chars().all(|character| {
                            if let Some(at) = path.find(character) {
                                path.drain(..at + character.len_utf8());
                                true
                            } else {
                                false
                            }
                        });
                    (ext_matches && name_matches).then_some((entry.path, title, None))
                })
                .take(300)
                .collect();
            if query.is_empty() {
                paths.sort_by_key(|(path, _, _)| {
                    self.library
                        .recent
                        .iter()
                        .position(|recent| recent == path)
                        .unwrap_or(usize::MAX)
                });
            }
            paths
        };
        let titles: Vec<_> = paths.iter().map(|(_, label, _)| label.clone()).collect();
        if paths.is_empty() {
            native::message(title, self.local("No matches", "一致するメモがありません"));
        } else if let Some(at) = native::choose(title, &titles) {
            self.open_file(paths[at].0.clone(), true)?;
            if let Some((line, from, to)) = paths[at].2 {
                let content = &mut self.windows[self.active]
                    .record
                    .workspace
                    .tab_mut()
                    .active_pane()
                    .content;
                if let Content::File { mode, .. } = content {
                    *mode = Mode::Source;
                }
                self.render(self.active, true);
                if let Some(editor) = self.editor_for_active() {
                    let text = editor.content();
                    let length = text.encode_utf16().count();
                    let offset: usize = text
                        .split_inclusive('\n')
                        .take(line - 1)
                        .map(|line| line.encode_utf16().count())
                        .sum();
                    let (from, to) = (offset + from, offset + to);
                    editor.select(
                        Range {
                            location: from.min(length),
                            length: to.min(length).saturating_sub(from.min(length)),
                        },
                        true,
                    );
                }
            } else {
                self.render(self.active, true);
            }
            self.queue_session();
        }
        Ok(())
    }

    unsafe fn export_active(&mut self, named: bool) -> io::Result<()> {
        if let Some(path) = self.active_path() {
            self.export_paths(vec![path], named)?;
        }
        Ok(())
    }

    unsafe fn export_paths(&mut self, paths: Vec<PathBuf>, named: bool) -> io::Result<()> {
        if paths.is_empty() {
            return Ok(());
        }
        if named {
            let path = &paths[0];
            let panel: Id = msg_send![class!(NSSavePanel), savePanel];
            let _: () = msg_send![panel, setNameFieldStringValue: ns(&workspace::name(path))];
            let response: isize = msg_send![panel, runModal];
            if response == 1 {
                let url: Id = msg_send![panel, URL];
                let target: Id = msg_send![url, path];
                let target = PathBuf::from(string(target));
                let content = self.docs.get(path).map(|document| document.text.as_str());
                self.library.export_as(path, &target, content)?;
                self.reveal_export(&target);
            }
        } else {
            let Some(dir) = self
                .library
                .settings
                .export_directory
                .clone()
                .or_else(|| native::panel_files(true, false).into_iter().next())
            else {
                return Ok(());
            };
            let mut count = 0;
            let mut files = Vec::new();
            let all = self.library.files()?;
            for path in paths {
                if self.library.check_dir(&path).is_ok() {
                    files.extend(
                        all.iter()
                            .filter(|entry| {
                                !entry.directory
                                    && entry.path.starts_with(&path)
                                    && Kind::of(&entry.path) == Kind::Markdown
                            })
                            .map(|entry| entry.path.clone()),
                    );
                } else {
                    files.push(path);
                }
            }
            for path in files {
                let content = self.docs.get(&path).map(|document| document.text.as_str());
                if self.library.export(&path, &dir, content)?.is_some() {
                    count += 1;
                }
            }
            self.library.settings.export_directory = Some(dir.clone());
            self.library.save_settings()?;
            self.reveal_export(&dir);
            native::message(
                self.local("Export", "書き出し"),
                &format!("{} {count}", self.local("Exported", "書き出した項目数")),
            );
        }
        Ok(())
    }

    unsafe fn reveal_export(&self, path: &Path) {
        if self.library.settings.reveal_export {
            let target: Id = msg_send![class!(NSURL), fileURLWithPath: ns(&path.to_string_lossy())];
            let urls: Id = msg_send![class!(NSArray), arrayWithObject: target];
            let workspace: Id = msg_send![class!(NSWorkspace), sharedWorkspace];
            let _: () = msg_send![workspace, activateFileViewerSelectingURLs: urls];
        }
    }

    unsafe fn flush_prefix(&mut self, path: &Path) -> io::Result<()> {
        let docs: Vec<_> = self
            .docs
            .keys()
            .filter(|item| item.starts_with(path))
            .cloned()
            .collect();
        for path in docs {
            self.save_doc(&path)?;
            if self
                .docs
                .get(&path)
                .is_some_and(|doc| doc.previous != doc.text)
            {
                return Err(io::Error::other(
                    "Resolve unsaved edits before moving or deleting this note",
                ));
            }
        }
        Ok(())
    }

    fn replace_path(&mut self, old: &Path, new: Option<&Path>) {
        self.docs.retain(|path, _| !path.starts_with(old));
        for window in &mut self.windows {
            let workspace = &mut window.record.workspace;
            for tab in workspace.tabs.iter_mut().chain(&mut workspace.closed) {
                for pane in &mut tab.panes {
                    if let Content::File { path, .. } = &mut pane.content {
                        if let Ok(suffix) = path.strip_prefix(old) {
                            if let Some(new) = new {
                                *path = if suffix.as_os_str().is_empty() {
                                    new.to_owned()
                                } else {
                                    new.join(suffix)
                                };
                            } else {
                                pane.content = Content::Empty;
                                pane.view.clear();
                            }
                        }
                    }
                }
            }
            window.selected.retain(|path| !path.starts_with(old));
        }
        unsafe {
            for index in 0..self.windows.len() {
                self.render(index, index == self.active);
            }
        }
        self.queue_session();
    }

    unsafe fn resolve_conflict(&mut self) -> io::Result<()> {
        let Some(path) = self.active_path() else {
            return Ok(());
        };
        if !self
            .docs
            .get(&path)
            .is_some_and(|document| document.conflict)
        {
            return Ok(());
        }
        match dialog(
            "Resolve Conflict",
            "The contents changed on disk. Choose which version to keep.",
            &[
                "Cancel",
                "Use Disk Version",
                "Keep Local Version",
                "Export Local Copy",
            ],
            null_mut(),
        ) {
            1 => {
                let disk = self.library.read(&path)?;
                let document = self.docs.get_mut(&path).unwrap();
                if let Some(draft) = document.draft.take() {
                    self.library.discard_draft(&draft)?;
                }
                *document = Document {
                    previous: disk.clone(),
                    text: disk,
                    mtime: modified(&path),
                    ..Document::default()
                };
                self.update_views(&path, null_mut(), true);
            }
            2 => {
                let disk = self.library.read(&path)?;
                let document = self.docs.get_mut(&path).unwrap();
                document.previous = disk;
                document.conflict = false;
                document.changed = Some(Instant::now());
                self.save_doc(&path)?;
            }
            3 => self.export_paths(vec![path], true)?,
            _ => {}
        }
        Ok(())
    }

    unsafe fn insert_text(&mut self, before: &str, after: &str, block: bool) -> io::Result<()> {
        let Some(editor) = self.editor_for_active() else {
            return Ok(());
        };
        let text = editor.content();
        let selection = editor.selection();
        let start = editor::byte_index(&text, selection.location);
        let end = editor::byte_index(&text, selection.location + selection.length);
        let insert = format!("{before}{}{after}", &text[start..end]);
        let responder = editor.text;
        let _: () = msg_send![responder, insertText: ns(&insert) replacementRange: selection];
        let caret = if block {
            selection.location + "```mermaid\n".len()
        } else {
            selection.location + before.encode_utf16().count()
        };
        editor.select(
            Range {
                location: caret,
                length: selection.length,
            },
            true,
        );
        self.editor_changed(responder);
        Ok(())
    }

    unsafe fn copy_link(&mut self) -> io::Result<()> {
        let Some(path) = self.active_path() else {
            return Ok(());
        };
        let Some(editor) = self.editor_for_active() else {
            return Ok(());
        };
        let text = editor.content();
        let selection = editor.selection();
        let start = editor::byte_index(&text, selection.location);
        let end = editor::byte_index(&text, selection.location + selection.length);
        let quote = normalize(&text[start..end])
            .chars()
            .take(160)
            .collect::<String>()
            .trim_end()
            .to_owned();
        let occurrence = if quote.is_empty() {
            0
        } else {
            normalize(&text[..start]).matches(&quote).count()
        };
        let relative = path
            .strip_prefix(&self.library.root)
            .map_err(io::Error::other)?;
        let href = encode_path(relative);
        let clipboard = if quote.is_empty() {
            format!("egomemo-note:{href}")
        } else {
            format!(
                "egomemo-note:{href}{PASSAGE}{occurrence},{}",
                encode(&quote)
            )
        };
        native::copy(&clipboard);
        Ok(())
    }

    pub unsafe fn note_link_replacement(&self, editor: &mut Object, raw: &str) -> Option<String> {
        let href = raw.strip_prefix("egomemo-note:")?;
        let (href, suffix) = href
            .split_once(PASSAGE)
            .map_or((href, None), |(base, suffix)| (base, Some(suffix)));
        let target = self
            .library
            .resolve_link(&self.library.root.join("reference.md"), href)
            .ok()?;
        let (index, pane) = self.editor_pane(editor)?;
        let window = &self.windows[index];
        let editor = &window.editors[&pane];
        let origin = window
            .record
            .workspace
            .tab()
            .panes
            .iter()
            .find(|candidate| candidate.id == pane)?
            .content
            .path()?;
        let parent = origin.parent()?;
        let common = parent
            .components()
            .zip(target.components())
            .take_while(|(a, b)| a == b)
            .count();
        let levels = parent.components().count() - common;
        let target_tail: PathBuf = target.components().skip(common).collect();
        let relative = if levels == 0 {
            "./".into()
        } else {
            "../".repeat(levels)
        };
        let selection = editor.selection();
        let value = editor.content();
        let start = editor::byte_index(&value, selection.location);
        let end = editor::byte_index(&value, selection.location + selection.length);
        let label = if start == end {
            workspace::name(&target)
        } else {
            value[start..end].to_owned()
        };
        let label = label
            .replace('\\', "\\\\")
            .replace('[', "\\[")
            .replace(']', "\\]");
        let suffix = suffix
            .filter(|suffix| {
                suffix.split_once(',').is_some_and(|(index, quote)| {
                    index.parse::<u32>().is_ok_and(|index| index < 10_000_000)
                        && percent_decode_str(quote)
                            .decode_utf8()
                            .is_ok_and(|quote| !quote.is_empty() && quote.chars().count() <= 160)
                })
            })
            .map_or_else(String::new, |suffix| format!("{PASSAGE}{suffix}"));
        Some(format!(
            "[{label}]({relative}{}{suffix})",
            encode_path(&target_tail)
        ))
    }
}

fn normalize(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn encode(text: &str) -> String {
    utf8_percent_encode(text, NON_ALPHANUMERIC).to_string()
}

fn encode_path(path: &Path) -> String {
    path.components()
        .map(|component| encode(&component.as_os_str().to_string_lossy()))
        .collect::<Vec<_>>()
        .join("/")
}

fn outer_paths(mut paths: Vec<PathBuf>) -> Vec<PathBuf> {
    paths.sort();
    let mut result: Vec<PathBuf> = Vec::new();
    for path in paths {
        if !result.iter().any(|parent| path.starts_with(parent)) {
            result.push(path);
        }
    }
    result
}
