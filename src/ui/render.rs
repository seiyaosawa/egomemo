use super::*;
use crate::{
    native::{add, button, label, ns, set_frame, view},
    terminal::TerminalOptions,
    workspace::{Direction, Layout, Pane},
};

pub const WINDOW_COMMAND: isize = 1000;
const FLEX: usize = 2 | 16;
const TOP: usize = 8;
const ROW: f64 = 25.0;
const BAR: f64 = 35.0;

impl App {
    pub(super) unsafe fn render(&mut self, index: usize, focus: bool) {
        let window_id = *self.windows[index].native;
        let old: Id = msg_send![window_id, contentView];
        let bounds: Rect = msg_send![old, bounds];
        let width = bounds.size.width;
        let height = bounds.size.height;
        {
            let window = &mut self.windows[index];
            window.editors.clear();
            window.previews.clear();
            window.splits.clear();
            window.commands.clear();
            window.rows.clear();
        }
        let root = drag::target_view(Rect::new(0.0, 0.0, width, height), "");
        let appearance: Id = match self.library.settings.theme.as_str() {
            "dark" | "pine" | "midnight" => {
                msg_send![class!(NSAppearance), appearanceNamed: ns("NSAppearanceNameDarkAqua")]
            }
            "system" => null_mut(),
            _ => msg_send![class!(NSAppearance), appearanceNamed: ns("NSAppearanceNameAqua")],
        };
        let _: () = msg_send![window_id, setAppearance: appearance];
        let _: () = msg_send![window_id, setBackgroundColor: editor::setting_color(&self.library.settings, "background")];

        let top = view(class!(NSView), Rect::new(0.0, height - BAR, width, BAR));
        set_frame(*top, Rect::new(0.0, height - BAR, width, BAR), 2 | TOP);
        add(*root, *top);
        let controls = [
            (
                "☰",
                "Toggle Explorer",
                "エクスプローラの表示切替",
                40.0,
                Command::ToggleExplorer,
            ),
            ("＋", "New Note", "新規メモ", 40.0, Command::NewNote),
            (
                "↓",
                "Import Files",
                "ファイルの取り込み",
                40.0,
                Command::ImportFiles,
            ),
            (
                self.local("Search", "検索"),
                "Search Notes",
                "メモの検索",
                63.0,
                Command::Search,
            ),
            ("▸_", "Terminal", "ターミナル", 43.0, Command::Terminal),
            ("⚙", "Settings", "設定", 40.0, Command::Settings),
        ];
        let mut left = 8.0;
        for (title, tip, ja, size, command) in controls {
            self.control(
                index,
                *top,
                title,
                self.local(tip, ja),
                command,
                Rect::new(left, 5.0, size, 25.0),
                0,
            );
            left += size + 4.0;
        }
        let active_label = label(
            "",
            Rect::new(left + 8.0, 9.0, (width - left - 24.0).max(30.0), 19.0),
        );
        set_frame(
            *active_label,
            Rect::new(left + 8.0, 9.0, (width - left - 24.0).max(30.0), 19.0),
            2,
        );
        add(*top, *active_label);
        self.windows[index].active_label = *active_label;

        let tab_bar = self.tab_bar(index, Rect::new(0.0, height - BAR * 2.0, width, BAR));
        add(*root, *tab_bar);
        let status_height = if self.library.settings.status_visible {
            ROW
        } else {
            0.0
        };
        let status = label("", Rect::new(10.0, 4.0, (width - 20.0).max(1.0), 17.0));
        self.windows[index].status = *status;
        set_frame(
            *status,
            Rect::new(10.0, 4.0, (width - 20.0).max(1.0), 17.0),
            2 | 32,
        );
        if status_height > 0.0 {
            add(*root, *status);
        }

        let body = Rect::new(
            0.0,
            status_height,
            width,
            (height - BAR * 2.0 - status_height).max(1.0),
        );
        let layout = self.windows[index].record.workspace.tab().layout.clone();
        let maximized = self.windows[index].record.workspace.tab().maximized.clone();
        let visible = self.windows[index].record.workspace.explorer.visible;
        let pane_width = if visible {
            self.windows[index]
                .record
                .workspace
                .explorer
                .width
                .clamp(160.0, width - 150.0)
        } else {
            0.0
        };
        let pane_frame = Rect::new(
            0.0,
            0.0,
            (width - pane_width - 1.0).max(1.0),
            body.size.height,
        );
        let show_lab = self.windows[index].lab.is_some();
        let panes = if show_lab {
            Owned::retain(self.windows[index].lab.as_ref().unwrap().view())
        } else if let Some(pane_id) = maximized {
            self.pane(index, &pane_id, pane_frame)
        } else {
            self.layout(index, &layout, pane_frame, "")
        };
        if visible {
            let side = self.sidebar(index, Rect::new(0.0, 0.0, pane_width, body.size.height));
            let split = self.split(index, body, true, pane_width, "explorer", &side, &panes);
            set_frame(*split, body, FLEX);
            add(*root, *split);
        } else {
            set_frame(*panes, body, FLEX);
            add(*root, *panes);
        }

        let _: () = msg_send![window_id, setContentView: *root];
        self.refresh_status(index);
        if focus {
            let active = &self.windows[index].record.workspace.tab().active;
            let first = if let Some(lab) = &self.windows[index].lab {
                lab.responder()
            } else if let Some(editor) = self.windows[index].editors.get(active) {
                editor.text
            } else if let Some(terminal) = self.windows[index].terminals.get(active) {
                terminal.responder()
            } else {
                null_mut()
            };
            if !first.is_null() {
                let _: bool = msg_send![window_id, makeFirstResponder: first];
            }
        }
    }

    unsafe fn tab_bar(&mut self, index: usize, frame: Rect) -> Owned {
        let scroll = view(class!(NSScrollView), frame);
        let _: () = msg_send![*scroll, setHasHorizontalScroller: true];
        let _: () = msg_send![*scroll, setAutohidesScrollers: true];
        let _: () = msg_send![*scroll, setDrawsBackground: false];
        set_frame(*scroll, frame, 2 | TOP);
        let tabs: Vec<_> = self.windows[index]
            .record
            .workspace
            .tabs
            .iter()
            .map(|tab| (tab.id.clone(), tab.label(), tab.pinned))
            .collect();
        let current = self.windows[index].record.workspace.active.clone();
        let contents = view(
            class!(NSView),
            Rect::new(0.0, 0.0, 56.0 + tabs.len() as f64 * 148.0, BAR),
        );
        let mut left = 9.0;
        let mut active_at = None;
        for (id, name, pinned) in tabs {
            let title = if pinned { format!("◆ {name}") } else { name };
            let active = id == current;
            let button = self.control(
                index,
                *contents,
                &title,
                &title,
                Command::OpenTab(id),
                Rect::new(left, 5.0, if active { 111.0 } else { 140.0 }, 25.0),
                0,
            );
            if active {
                active_at = Some(left);
                let _: () = msg_send![*button, setBezelColor: editor::setting_color(&self.library.settings, "accent")];
                self.control(
                    index,
                    *contents,
                    "×",
                    self.local("Close Tab", "タブを閉じる"),
                    Command::CloseTab,
                    Rect::new(left + 111.0, 5.0, 29.0, 25.0),
                    0,
                );
            }
            left += 148.0;
        }
        self.control(
            index,
            *contents,
            "+",
            self.local("New Tab", "新規タブ"),
            Command::NewTab,
            Rect::new(left, 5.0, 34.0, 25.0),
            0,
        );
        let _: () = msg_send![*scroll, setDocumentView: *contents];
        if let Some(x) = active_at.filter(|x| *x + 145.0 > frame.size.width) {
            let clip: Id = msg_send![*scroll, contentView];
            let _: () = msg_send![clip, scrollToPoint: native::Point { x: (x + 145.0 - frame.size.width).max(0.0), y: 0.0 }];
            let _: () = msg_send![*scroll, reflectScrolledClipView: clip];
        }
        scroll
    }

    fn sidebar_rows(&self, index: usize) -> Vec<(PathBuf, String, bool, usize)> {
        let mut rows = Vec::new();
        for marker in self
            .library
            .markers
            .iter()
            .filter(|marker| marker.pinned || marker.favorite)
        {
            if self.library.check_file(&marker.path).is_ok() {
                rows.push((
                    marker.path.clone(),
                    format!("◆ {}", workspace::name(&marker.path)),
                    false,
                    0,
                ));
            }
        }
        let settings = &self.windows[index].record.workspace.explorer;
        let mut pending: Vec<_> = self
            .library
            .list(&self.library.root)
            .unwrap_or_default()
            .into_iter()
            .rev()
            .map(|entry| (entry, 0))
            .collect();
        while let Some((entry, depth)) = pending.pop() {
            if rows.len() >= 1500 {
                break;
            }
            let expanded = entry.directory && settings.expanded.contains(&entry.path);
            let icon = if expanded {
                "▾"
            } else if entry.directory {
                "▸"
            } else {
                "·"
            };
            if expanded && depth < 40 {
                pending.extend(
                    self.library
                        .list(&entry.path)
                        .unwrap_or_default()
                        .into_iter()
                        .rev()
                        .map(|child| (child, depth + 1)),
                );
            }
            rows.push((
                entry.path,
                format!("{icon} {}", entry.name),
                entry.directory,
                depth,
            ));
        }
        rows
    }

    unsafe fn sidebar(&mut self, index: usize, frame: Rect) -> Owned {
        let side = view(class!(NSView), frame);
        let title = label(
            self.local("Notes", "メモ"),
            Rect::new(
                10.0,
                frame.size.height - 28.0,
                frame.size.width - 46.0,
                20.0,
            ),
        );
        set_frame(
            *title,
            Rect::new(
                10.0,
                frame.size.height - 28.0,
                frame.size.width - 46.0,
                20.0,
            ),
            2 | TOP,
        );
        add(*side, *title);
        self.control(
            index,
            *side,
            "···",
            self.local("File Actions", "ファイルの操作"),
            Command::FileOptions,
            Rect::new(
                frame.size.width - 38.0,
                frame.size.height - 30.0,
                32.0,
                24.0,
            ),
            1 | TOP,
        );
        let footer = Rect::new(6.0, 3.0, frame.size.width - 12.0, 25.0);
        self.control(
            index,
            *side,
            self.local("Trash", "ゴミ箱"),
            self.local("Open Trash", "ゴミ箱を開く"),
            Command::Trash,
            footer,
            2 | 32,
        );
        let scroll_frame = Rect::new(
            0.0,
            30.0,
            frame.size.width,
            (frame.size.height - 63.0).max(1.0),
        );
        let scroll = view(class!(NSScrollView), scroll_frame);
        let _: () = msg_send![*scroll, setDrawsBackground: false];
        let _: () = msg_send![*scroll, setHasVerticalScroller: true];
        let _: () = msg_send![*scroll, setAutohidesScrollers: true];
        set_frame(*scroll, scroll_frame, FLEX);
        let rows = self.sidebar_rows(index);
        let doc_height = (rows.len() as f64 * ROW).max(scroll_frame.size.height);
        let list = view(
            class!(NSView),
            Rect::new(0.0, 0.0, frame.size.width, doc_height),
        );
        let _: () = msg_send![*list, setAutoresizingMask: 2_usize];
        for (at, (path, title, folder, depth)) in rows.into_iter().enumerate() {
            let indent = 4.0 + (depth as f64 * 12.0).min((frame.size.width - 45.0).max(4.0));
            let button = self.control(
                index,
                *list,
                &title,
                &workspace::name(&path),
                Command::File(path.clone(), folder),
                Rect::new(
                    indent,
                    doc_height - (at + 1) as f64 * ROW,
                    (frame.size.width - indent - 7.0).max(1.0),
                    ROW,
                ),
                2 | TOP,
            );
            let _: () = msg_send![*button, setAlignment: 0_usize];
            let _: () =
                msg_send![*button, setBordered: self.windows[index].selected.contains(&path)];
            self.windows[index].rows.push(path);
        }
        let _: () = msg_send![*scroll, setDocumentView: *list];
        let clip: Id = msg_send![*scroll, contentView];
        let _: () = msg_send![clip, scrollToPoint: native::Point { x: 0.0, y: doc_height - scroll_frame.size.height }];
        let _: () = msg_send![*scroll, reflectScrolledClipView: clip];
        add(*side, *scroll);
        side
    }

    unsafe fn layout(&mut self, index: usize, layout: &Layout, frame: Rect, branch: &str) -> Owned {
        match layout {
            Layout::Pane { pane_id } => self.pane(index, pane_id, frame),
            Layout::Split {
                direction,
                ratio,
                first,
                second,
            } => {
                let horizontal = matches!(direction, Direction::Horizontal);
                let width = frame.size.width.max(1.0);
                let height = frame.size.height.max(1.0);
                let ratio = ratio.clamp(0.08, 0.92);
                let position = if horizontal {
                    width * ratio
                } else {
                    height * ratio
                };
                let one = if horizontal {
                    Rect::new(0.0, 0.0, position, height)
                } else {
                    Rect::new(0.0, 0.0, width, position)
                };
                let two = if horizontal {
                    Rect::new(0.0, 0.0, width - position, height)
                } else {
                    Rect::new(0.0, 0.0, width, height - position)
                };
                let first = self.layout(index, first, one, &format!("{branch}0"));
                let second = self.layout(index, second, two, &format!("{branch}1"));
                self.split(index, frame, horizontal, position, branch, &first, &second)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn split(
        &mut self,
        index: usize,
        frame: Rect,
        vertical: bool,
        position: f64,
        branch: &str,
        first: &Owned,
        second: &Owned,
    ) -> Owned {
        let split = view(class!(NSSplitView), frame);
        let _: () = msg_send![*split, setVertical: vertical];
        let _: () = msg_send![*split, setDividerStyle: 2_usize];
        let _: () = msg_send![*split, addArrangedSubview: **first];
        let _: () = msg_send![*split, addArrangedSubview: **second];
        let _: () = msg_send![*split, adjustSubviews];
        let _: () = msg_send![*split, setPosition: position ofDividerAtIndex: 0_isize];
        let _: () = msg_send![*split, setDelegate: self.target];
        self.windows[index].splits.insert(*split, branch.to_owned());
        split
    }

    unsafe fn pane(&mut self, index: usize, pane_id: &str, frame: Rect) -> Owned {
        let pane: Pane = self.windows[index]
            .record
            .workspace
            .tab()
            .panes
            .iter()
            .find(|pane| pane.id == pane_id)
            .unwrap()
            .clone();
        let holder = drag::target_view(frame, pane_id);
        let toolbar = view(
            class!(NSView),
            Rect::new(
                0.0,
                (frame.size.height - BAR).max(0.0),
                frame.size.width,
                BAR,
            ),
        );
        set_frame(
            *toolbar,
            Rect::new(
                0.0,
                (frame.size.height - BAR).max(0.0),
                frame.size.width,
                BAR,
            ),
            2 | TOP,
        );
        native::clip_to_bounds(*holder);
        let title = pane.content.title();
        let name = if title.is_empty() {
            self.local("Empty pane", "空のペイン")
        } else {
            &title
        };
        let drag_title = drag::title(
            Rect::new(7.0, 7.0, (frame.size.width - 115.0).max(12.0), 22.0),
            pane_id,
            name,
        );
        set_frame(
            *drag_title,
            Rect::new(7.0, 7.0, (frame.size.width - 115.0).max(12.0), 22.0),
            2,
        );
        add(*toolbar, *drag_title);

        let id = pane.id.clone();
        let controls = [
            (
                "⇆",
                self.local("Switch Edit / Preview", "編集とプレビューを切替"),
                Command::TogglePreview,
            ),
            (
                "···",
                self.local("Pane Actions", "ペインの操作"),
                Command::OpenPane(id),
            ),
            (
                "×",
                self.local("Close Pane", "ペインを閉じる"),
                Command::ClosePane,
            ),
        ];
        for (slot, (symbol, tip, command)) in controls.into_iter().enumerate() {
            let button = self.control(
                index,
                *toolbar,
                symbol,
                tip,
                command,
                Rect::new(
                    frame.size.width - (3 - slot) as f64 * 34.0 - 3.0,
                    5.0,
                    33.0,
                    25.0,
                ),
                1,
            );
            drag::set_pane(*button, &pane.id);
        }

        let area = Rect::new(
            0.0,
            0.0,
            frame.size.width.max(1.0),
            (frame.size.height - BAR).max(1.0),
        );
        let content = match &pane.content {
            Content::File { path, mode, .. } if mode.is_editor() && Kind::of(path).editable() => {
                match self.ensure_doc(path).map(|doc| doc.text.clone()) {
                    Ok(text) => {
                        let editor =
                            Editor::new(area, self.target, *mode, &text, &self.library.settings);
                        let length = text.encode_utf16().count();
                        let anchor = pane
                            .view
                            .get("anchor")
                            .and_then(serde_json::Value::as_u64)
                            .unwrap_or(0) as usize;
                        let head = pane
                            .view
                            .get("head")
                            .and_then(serde_json::Value::as_u64)
                            .unwrap_or(anchor as u64) as usize;
                        let location = anchor.min(head).min(length);
                        editor.select(
                            Range {
                                location,
                                length: anchor.abs_diff(head).min(length - location),
                            },
                            false,
                        );
                        let clip: Id = msg_send![*editor.scroll, contentView];
                        let y = pane
                            .view
                            .get("scroll")
                            .and_then(serde_json::Value::as_f64)
                            .unwrap_or(0.0)
                            .clamp(0.0, 1.0e7);
                        let _: () = msg_send![clip, scrollToPoint: native::Point { x: 0.0, y }];
                        let scroll = Owned::retain(*editor.scroll);
                        self.windows[index].editors.insert(pane.id.clone(), editor);
                        scroll
                    }
                    Err(error) => label(&error.to_string(), area),
                }
            }
            Content::File { path, .. } => {
                if Kind::of(path).editable() {
                    let _ = self.ensure_doc(path);
                }
                let text = self.docs.get(path).map(|document| document.text.as_str());
                match crate::previews::view(&self.library, path, text) {
                    Ok(result) => {
                        self.windows[index]
                            .previews
                            .insert(pane.id.clone(), (result, path.clone()));
                        if self.windows[index].record.workspace.tab().active == pane.id {
                            if let Some((occurrence, quote)) =
                                self.windows[index].pending_passage.take()
                            {
                                crate::previews::reveal_passage(result, occurrence, &quote);
                            }
                        }
                        Owned::take(result)
                    }
                    Err(error) => label(&error, area),
                }
            }
            Content::Terminal { cwd, shell, .. } => {
                if !self.windows[index].terminals.contains_key(&pane.id) {
                    let settings = &self.library.settings;
                    let options = TerminalOptions {
                        font: &settings.terminal_font,
                        size: settings.terminal_size as f64,
                        scrollback: settings.terminal_scrollback,
                        cursor: &settings.terminal_cursor,
                        light: settings.terminal_theme == "light",
                    };
                    match Terminal::new(cwd.as_deref(), shell, options) {
                        Ok(terminal) => {
                            self.windows[index]
                                .terminals
                                .insert(pane.id.clone(), terminal);
                        }
                        Err(error) => {
                            let error = label(&error.to_string(), area);
                            add(*holder, *error);
                            return holder;
                        }
                    }
                }
                Owned::retain(self.windows[index].terminals[&pane.id].view())
            }
            Content::Empty => {
                let empty = view(class!(NSView), area);
                let text = label(
                    self.local(
                        "Drop a file here or open one from Notes",
                        "資料をドロップするか、メモから開く",
                    ),
                    Rect::new(
                        16.0,
                        (area.size.height / 2.0).max(4.0),
                        (area.size.width - 32.0).max(1.0),
                        22.0,
                    ),
                );
                let _: () = msg_send![*text, setAlignment: 1_usize];
                let _: () = msg_send![*text, setAutoresizingMask: 2_usize | 8 | 32];
                add(*empty, *text);
                empty
            }
        };
        set_frame(*content, area, FLEX);
        add(*holder, *content);
        add(*holder, *toolbar);
        if let Some((preview, _)) = self.windows[index].previews.get(&pane.id) {
            crate::previews::restore_state(*preview, &pane.view);
        }
        holder
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn control(
        &mut self,
        index: usize,
        parent: Id,
        title: &str,
        tooltip: &str,
        command: Command,
        frame: Rect,
        mask: usize,
    ) -> Owned {
        let commands = &mut self.windows[index].commands;
        let tag = WINDOW_COMMAND + commands.len() as isize;
        commands.push(command);
        let control = button(self.target, title, tag, frame);
        let _: () = msg_send![*control, setToolTip: ns(tooltip)];
        let _: () = msg_send![*control, setAccessibilityLabel: ns(tooltip)];
        let _: () = msg_send![*control, setAutoresizingMask: mask];
        add(parent, *control);
        control
    }

    pub(super) unsafe fn refresh_status(&self, index: usize) {
        let window = &self.windows[index];
        let tab = window.record.workspace.tab();
        let pane = tab.panes.iter().find(|pane| pane.id == tab.active).unwrap();
        let title = pane.content.title();
        let _: () = msg_send![window.active_label, setStringValue: ns(&title)];
        if self.library.settings.status_visible {
            let status = match pane.content.path().and_then(|path| self.docs.get(path)) {
                Some(doc) if doc.conflict => self.local(
                    "Disk conflict — use File › Resolve Conflict",
                    "ディスク変更と競合しています。ファイル › 競合を解決",
                ),
                Some(doc) if doc.message.is_some() => doc.message.as_deref().unwrap_or_default(),
                Some(doc) if doc.text != doc.previous => self.local("Editing", "編集中"),
                Some(_) => self.local("Saved", "保存済み"),
                None => "",
            };
            let _: () = msg_send![window.status, setStringValue: ns(status)];
        }
    }
}

impl App {
    pub(super) unsafe fn make_menu(&mut self) {
        use Command::*;
        self.menu.clear();
        let bar = Owned::take(msg_send![class!(NSMenu), new]);
        let app = submenu(*bar, "Memo Workspace");
        self.item(*app, self.local("Settings…", "設定…"), Settings, ",", 0);
        native_menu_item(
            *app,
            self.local("Hide Memo Workspace", "Memo Workspace を隠す"),
            sel!(hide:),
            "h",
            0,
        );
        native_menu_item(
            *app,
            self.local("Quit Memo Workspace", "Memo Workspace を終了"),
            sel!(terminate:),
            "q",
            0,
        );

        let file = submenu(*bar, self.local("File", "ファイル"));
        for (en, ja, action, key, mods) in [
            ("New Note", "新規メモ", NewNote, "n", 0),
            ("New Window", "新規ウィンドウ", NewWindow, "n", 1 << 17),
            (
                "New from Template…",
                "テンプレートから作成…",
                NewTemplate,
                "",
                0,
            ),
            ("New Folder…", "新規フォルダ…", NewFolder, "", 0),
            ("Import Files…", "ファイルを取り込む…", ImportFiles, "o", 0),
            (
                "Import Folder…",
                "フォルダを取り込む…",
                ImportFolder,
                "o",
                1 << 17,
            ),
            ("Save", "保存", Save, "s", 0),
            ("Export…", "書き出す…", Export, "e", 0),
            ("Export as…", "別名で書き出す…", ExportAs, "e", 1 << 17),
            ("Search Notes…", "メモを検索…", Search, "p", 0),
            ("Find in Notes…", "本文を検索…", Find, "f", 1 << 17),
            ("Resolve Conflict…", "競合を解決…", ResolveConflict, "", 0),
            ("Recover Drafts…", "下書きを復旧…", Recovery, "", 0),
            ("Trash…", "ゴミ箱…", Trash, "", 0),
        ] {
            self.item(*file, self.local(en, ja), action, key, mods);
        }

        let edit = submenu(*bar, self.local("Edit", "編集"));
        for (en, ja, selector, key, mask) in [
            ("Undo", "取り消す", sel!(undo:), "z", 0),
            ("Redo", "やり直す", sel!(redo:), "z", 1 << 17),
            ("Cut", "カット", sel!(cut:), "x", 0),
            ("Copy", "コピー", sel!(copy:), "c", 0),
            ("Paste", "ペースト", sel!(paste:), "v", 0),
            ("Select All", "すべて選択", sel!(selectAll:), "a", 0),
        ] {
            native_menu_item(*edit, self.local(en, ja), selector, key, mask);
        }
        for (en, ja, command, key, mask) in [
            ("Bold", "太字", Format("**", "**"), "b", 0),
            ("Italic", "斜体", Format("*", "*"), "i", 0),
            ("Heading", "見出し", Format("# ", ""), "", 0),
            ("Block Quote", "引用", Format("> ", ""), "", 0),
            ("Task", "タスク", Format("- [ ] ", ""), "", 0),
            ("Code", "コード", Format("`", "`"), "", 0),
            (
                "Insert Mermaid Block",
                "Mermaid ブロックを挿入",
                InsertFence,
                "m",
                1 << 17,
            ),
            ("Attach Image…", "画像を添付…", AttachImage, "", 0),
            ("Copy Note Link", "メモへのリンクをコピー", CopyLink, "", 0),
        ] {
            self.item(*edit, self.local(en, ja), command, key, mask);
        }

        let view = submenu(*bar, self.local("View", "表示"));
        for (en, ja, action, key, mods) in [
            (
                "Toggle Explorer",
                "エクスプローラを切替",
                ToggleExplorer,
                "b",
                1 << 17,
            ),
            ("Toggle Preview", "プレビューを切替", TogglePreview, "", 0),
            ("Source", "ソース", SetMode(Mode::Source), "", 0),
            (
                "Formatted Markdown",
                "書式付き Markdown",
                SetMode(Mode::Rich),
                "",
                0,
            ),
            ("Structured", "構造化", SetMode(Mode::Structure), "", 0),
            ("Split Right", "右に分割", Split(Edge::Right), "", 0),
            ("Split Down", "下に分割", Split(Edge::Bottom), "", 0),
            (
                "Maximize / Restore Pane",
                "ペインを最大化・復元",
                Maximize,
                "",
                0,
            ),
            ("Close Pane", "ペインを閉じる", ClosePane, "", 0),
            ("Open Terminal", "ターミナルを開く", Terminal, "`", 1 << 18),
            ("Find a Command…", "コマンドを検索…", Commands, "p", 1 << 17),
            (
                "Terminal Lab",
                "Terminal Lab",
                TerminalLab,
                "`",
                (1 << 18) | (1 << 17),
            ),
        ] {
            self.item(*view, self.local(en, ja), action, key, mods);
        }

        let window = submenu(*bar, self.local("Window", "ウィンドウ"));
        self.item(*window, self.local("New Tab", "新規タブ"), NewTab, "t", 0);
        self.item(
            *window,
            self.local("Close Tab", "タブを閉じる"),
            CloseTab,
            "w",
            0,
        );
        self.item(
            *window,
            self.local("Reopen Closed Tab", "閉じたタブを再度開く"),
            RestoreTab,
            "t",
            1 << 17,
        );
        self.item(
            *window,
            self.local("Duplicate Tab", "タブを複製"),
            DuplicateTab,
            "",
            0,
        );
        self.item(
            *window,
            self.local("Pin / Unpin Tab", "タブのピン留めを切替"),
            PinTab,
            "",
            0,
        );
        self.item(
            *window,
            self.local("Rename Tab…", "タブ名を変更…"),
            RenameTab,
            "",
            0,
        );
        native_menu_item(
            *window,
            self.local("Minimize", "しまう"),
            sel!(performMiniaturize:),
            "m",
            0,
        );
        let app: Id = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, setWindowsMenu: *window];
        let _: () = msg_send![app, setMainMenu: *bar];
    }

    unsafe fn item(&mut self, menu: Id, title: &str, command: Command, key: &str, mask: usize) {
        let item = native_menu_item(menu, title, sel!(perform:), key, mask);
        self.menu.push(command);
        let _: () = msg_send![*item, setTarget: self.target];
        let _: () = msg_send![*item, setTag: self.menu.len() as isize];
    }
}

unsafe fn submenu(bar: Id, title: &str) -> Owned {
    let entry = native_menu_item(bar, title, sel!(description), "", 0);
    let menu: Id = msg_send![class!(NSMenu), alloc];
    let menu = Owned::take(msg_send![menu, initWithTitle: ns(title)]);
    let _: () = msg_send![bar, setSubmenu: *menu forItem: *entry];
    menu
}

unsafe fn native_menu_item(menu: Id, title: &str, action: Sel, key: &str, mask: usize) -> Owned {
    let item: Id = msg_send![class!(NSMenuItem), alloc];
    let item = Owned::take(
        msg_send![item, initWithTitle: ns(title) action: action keyEquivalent: ns(key)],
    );
    let modifiers = if mask & (1 << 18) != 0 {
        mask
    } else {
        mask | (1 << 20)
    };
    let _: () = msg_send![*item, setKeyEquivalentModifierMask: modifiers];
    let _: () = msg_send![menu, addItem: *item];
    item
}
