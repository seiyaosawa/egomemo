use std::collections::HashSet;
use std::{fmt::Display, io, path::PathBuf, ptr::null_mut, str::FromStr, time::Instant};

use crate::{
    library::{new_id, Settings, Template},
    native::{self, Id, Owned, Rect},
    workspace,
};

use super::{modified, App};

fn localized<'a>(english: bool, en: &'a str, ja: &'a str) -> &'a str {
    if english {
        en
    } else {
        ja
    }
}

fn invalid(field: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, field.to_owned())
}

type Apply<'a> = Box<dyn FnMut(Id) -> io::Result<()> + 'a>;

struct Control<'a> {
    label: &'a str,
    view: Owned,
    height: f64,
    apply: Apply<'a>,
}

#[derive(Default)]
struct Form<'a> {
    controls: Vec<Control<'a>>,
}

impl<'a> Form<'a> {
    fn add(
        &mut self,
        label: &'a str,
        view: Owned,
        height: f64,
        apply: impl FnMut(Id) -> io::Result<()> + 'a,
    ) {
        self.controls.push(Control {
            label,
            view,
            height,
            apply: Box::new(apply),
        });
    }

    unsafe fn field(
        &mut self,
        label: &'a str,
        value: &str,
        apply: impl FnMut(Id) -> io::Result<()> + 'a,
    ) {
        let text = native::view(class!(NSTextField), Rect::new(0.0, 0.0, 225.0, 24.0));
        let _: () = msg_send![*text, setStringValue: native::ns(value)];
        let _: () = msg_send![*text, setUsesSingleLineMode: true];
        self.add(label, text, 26.0, apply);
    }

    unsafe fn text(&mut self, label: &'a str, value: &'a mut String, max: usize, required: bool) {
        let initial = value.clone();
        self.field(label, &initial, move |field| {
            let text: Id = msg_send![field, stringValue];
            let text = native::string(text);
            if text.chars().count() > max || (required && text.trim().is_empty()) {
                return Err(invalid(label));
            }
            *value = text;
            Ok(())
        });
    }

    unsafe fn number<T>(&mut self, label: &'a str, value: &'a mut T, min: T, max: T)
    where
        T: Copy + Display + FromStr + PartialOrd + 'a,
    {
        self.field(label, &value.to_string(), move |field| {
            let text: Id = msg_send![field, stringValue];
            let parsed = native::string(text)
                .trim()
                .parse::<T>()
                .map_err(|_| invalid(label))?;
            if !(min..=max).contains(&parsed) {
                return Err(invalid(label));
            }
            *value = parsed;
            Ok(())
        });
    }

    unsafe fn flag(&mut self, label: &'a str, value: &'a mut bool) {
        let view = Owned::retain(
            msg_send![class!(NSButton), checkboxWithTitle: native::ns("") target: null_mut::<objc::runtime::Object>() action: sel!(self)],
        );
        let _: () = msg_send![*view, setState: isize::from(*value)];
        self.add(label, view, 24.0, move |field| {
            let state: isize = msg_send![field, state];
            *value = state == 1;
            Ok(())
        });
    }

    unsafe fn option(
        &mut self,
        label: &'a str,
        value: &'a mut String,
        options: &[(&'static str, &'static str)],
    ) {
        let view = native::view(class!(NSPopUpButton), Rect::new(0.0, 0.0, 225.0, 24.0));
        let mut keys = Vec::with_capacity(options.len());
        for &(key, title) in options {
            let _: () = msg_send![*view, addItemWithTitle: native::ns(title)];
            keys.push(key);
        }
        if let Some(index) = keys.iter().position(|key| *key == value) {
            let _: () = msg_send![*view, selectItemAtIndex: index as isize];
        }
        self.add(label, view, 27.0, move |field| {
            let index: isize = msg_send![field, indexOfSelectedItem];
            *value = keys
                .get(index as usize)
                .ok_or_else(|| invalid(label))?
                .to_string();
            Ok(())
        });
    }

    unsafe fn optional_color(&mut self, label: &'a str, value: &'a mut Option<String>) {
        let initial = value.clone().unwrap_or_default();
        self.field(label, &initial, move |field| {
            let text: Id = msg_send![field, stringValue];
            let text = native::string(text);
            let text = text.trim();
            if text.is_empty() {
                *value = None;
                return Ok(());
            }
            if native::color(text).is_none() {
                return Err(invalid(label));
            }
            *value = Some(text.to_owned());
            Ok(())
        });
    }

    unsafe fn paragraph(&mut self, label: &'a str, value: &'a mut String) {
        let scroll = native::view(class!(NSScrollView), Rect::new(0.0, 0.0, 225.0, 130.0));
        let text = native::view(class!(NSTextView), Rect::new(0.0, 0.0, 212.0, 130.0));
        let _: () = msg_send![*text, setString: native::ns(value)];
        let _: () = msg_send![*text, setRichText: false];
        let _: () = msg_send![*text, setVerticallyResizable: true];
        let _: () = msg_send![*text, setAutoresizingMask: 2_usize];
        let _: () = msg_send![*text, setAccessibilityLabel: native::ns(label)];
        let _: () = msg_send![*scroll, setHasVerticalScroller: true];
        let _: () = msg_send![*scroll, setBorderType: 1_usize];
        let _: () = msg_send![*scroll, setDocumentView: *text];
        self.add(label, scroll, 132.0, move |_| {
            let text: Id = msg_send![*text, string];
            let text = native::string(text);
            if text.chars().count() > 100_000 {
                return Err(invalid(label));
            }
            *value = text;
            Ok(())
        });
    }

    unsafe fn show(
        mut self,
        title: &str,
        help: &str,
        english: bool,
        buttons: &[&str],
        apply_responses: &[isize],
    ) -> isize {
        let height = self
            .controls
            .iter()
            .map(|control| control.height + 7.0)
            .sum::<f64>();
        let panel = native::view(class!(NSView), Rect::new(0.0, 0.0, 485.0, height));
        let mut top = height;
        for control in &self.controls {
            top -= control.height + 7.0;
            let label = native::label(
                control.label,
                Rect::new(0.0, top + control.height - 22.0, 250.0, 22.0),
            );
            let _: () = msg_send![*control.view, setAccessibilityLabel: native::ns(control.label)];
            native::set_frame(
                *control.view,
                Rect::new(255.0, top, 225.0, control.height),
                0,
            );
            native::add(*panel, *label);
            native::add(*panel, *control.view);
        }
        loop {
            let response = native::dialog(title, help, buttons, *panel);
            if !apply_responses.contains(&response) {
                return response;
            }
            match self
                .controls
                .iter_mut()
                .try_for_each(|field| (field.apply)(*field.view))
            {
                Ok(()) => return response,
                Err(error) => native::message(
                    localized(english, "Check this setting", "設定を確認してください"),
                    &error.to_string(),
                ),
            }
        }
    }

    unsafe fn save(self, title: &str, english: bool) -> bool {
        self.show(
            title,
            "",
            english,
            &[
                localized(english, "Save", "保存"),
                localized(english, "Cancel", "キャンセル"),
            ],
            &[0],
        ) == 0
    }
}

impl App {
    pub(super) unsafe fn settings_dialog(&mut self) -> io::Result<()> {
        let en = self.library.settings.language == "en";
        let names = [
            ("General", "一般"),
            ("Editor", "エディタ"),
            ("Templates", "テンプレート"),
            ("Appearance", "外観"),
            ("Terminal", "ターミナル"),
            ("Export", "書き出し"),
            ("How to Use", "使い方"),
        ];
        let names: Vec<_> = names
            .iter()
            .map(|&(a, b)| localized(en, a, b).to_owned())
            .collect();
        let Some(section) = native::choose(localized(en, "Settings", "設定"), &names) else {
            return Ok(());
        };
        let mut draft = self.library.settings.clone();
        let title = &names[section];
        let changed = match section {
            0 => general(&mut draft, title, en),
            1 => editor(&mut draft, title, en),
            2 => templates(&mut draft, title, en),
            3 => appearance(&mut draft, title, en),
            4 => terminal(&mut draft, title, en),
            5 => export(&mut draft, title, en)?,
            _ => {
                how_to(title, en);
                false
            }
        };
        if changed {
            self.library.write_state("settings.json", &draft)?;
            self.library.settings = draft;
            self.make_menu();
            for index in 0..self.windows.len() {
                Self::snapshot_editors(&mut self.windows[index]);
                self.render(index, false);
            }
        }
        Ok(())
    }

    pub(super) unsafe fn trash_dialog(&mut self) -> io::Result<()> {
        let en = self.library.settings.language == "en";
        let title = localized(en, "Trash", "ゴミ箱");
        loop {
            let entries = self.library.trashed()?;
            if entries.is_empty() {
                native::message(
                    title,
                    localized(en, "Trash is empty.", "ゴミ箱に項目がありません。"),
                );
                return Ok(());
            }
            let rows: Vec<_> = entries
                .iter()
                .map(|entry| {
                    entry
                        .original
                        .strip_prefix(&self.library.root)
                        .unwrap_or(&entry.original)
                        .display()
                        .to_string()
                })
                .collect();
            let choices = [
                localized(en, "Restore Selected", "選択項目を復元"),
                localized(en, "Close", "閉じる"),
                localized(en, "Restore All", "すべて復元"),
                localized(en, "Permanently Delete Selected", "選択項目を完全に削除"),
                localized(en, "Permanently Delete All", "すべて完全に削除"),
            ];
            let (response, selection) = choose_rows(title, &rows, &choices);
            if !matches!(response, 0 | 2 | 3 | 4) {
                return Ok(());
            }
            let all = matches!(response, 2 | 4);
            let purge = matches!(response, 3 | 4);
            let targets: Vec<_> = entries
                .iter()
                .zip(&selection)
                .filter(|(_, selected)| all || **selected)
                .map(|(entry, _)| entry)
                .collect();
            if targets.is_empty() {
                native::message(
                    title,
                    localized(en, "Select at least one item.", "項目を選んでください。"),
                );
                continue;
            }
            if purge {
                let question = if en {
                    format!("Permanently delete {} item(s)?", targets.len())
                } else {
                    format!("{} 件を完全に削除しますか？", targets.len())
                };
                if native::dialog(
                    &question,
                    "",
                    &[
                        localized(en, "Cancel", "キャンセル"),
                        localized(en, "Delete", "完全に削除"),
                    ],
                    null_mut(),
                ) != 1
                {
                    continue;
                }
            }
            let mut issues = Vec::new();
            for entry in targets {
                let result = if purge {
                    self.library.purge(&entry.id)
                } else {
                    self.library.restore(&entry.id).map(|_| ())
                };
                if let Err(error) = result {
                    issues.push(format!("{} · {error}", workspace::name(&entry.original)));
                }
            }
            for index in 0..self.windows.len() {
                Self::snapshot_editors(&mut self.windows[index]);
                self.render(index, false);
            }
            if !issues.is_empty() {
                native::message(title, &issues.join("\n"));
            }
            if self.library.trashed()?.is_empty() {
                return Ok(());
            }
        }
    }

    pub(super) unsafe fn recovery_dialog(&mut self) -> io::Result<()> {
        let en = self.library.settings.language == "en";
        let title = localized(en, "Recovery", "復旧データ");
        let drafts = self.library.drafts()?;
        if drafts.is_empty() {
            native::message(
                title,
                localized(en, "No unsaved drafts.", "未保存の復旧データはありません。"),
            );
            return Ok(());
        }
        let rows: Vec<_> = drafts
            .iter()
            .map(|draft| {
                let path = draft
                    .path
                    .strip_prefix(&self.library.root)
                    .unwrap_or(&draft.path);
                let excerpt = draft
                    .content
                    .lines()
                    .find(|line| !line.trim().is_empty())
                    .unwrap_or_default();
                format!(
                    "{} · {}",
                    path.display(),
                    excerpt.chars().take(52).collect::<String>()
                )
            })
            .collect();
        let Some(index) = native::choose(title, &distinct_titles(rows)) else {
            return Ok(());
        };
        let draft = &drafts[index];
        let disk = self.library.read(&draft.path).ok();
        let choices = [
            localized(en, "Keep Editing", "編集を続ける"),
            localized(en, "Cancel", "キャンセル"),
            localized(en, "Export Copy", "別ファイルに書き出す"),
            localized(en, "Discard Draft", "復旧データを削除"),
        ];
        let info = draft.path.display().to_string();
        let action = if disk.is_some() {
            native::dialog(title, &info, &choices, null_mut())
        } else {
            native::dialog(title, &info, &choices[1..], null_mut()) + 1
        };
        match action {
            0 => {
                let previous = disk.ok_or_else(|| io::Error::other("Original file is missing"))?;
                if let Some(document) = self.docs.get(&draft.path) {
                    if document.draft.as_deref() != Some(&draft.id)
                        && document.text != document.previous
                    {
                        self.library.save_draft(
                            document.draft.as_deref(),
                            &draft.path,
                            &document.text,
                            Some(&document.previous),
                        )?;
                    }
                }
                self.open_file(draft.path.clone(), true)?;
                let conflict = draft.base.as_ref() != Some(&previous);
                let message = conflict.then(|| {
                    localized(
                        en,
                        "The original changed after this draft was saved.",
                        "編集中にディスク上のファイルが変更されました。",
                    )
                    .to_owned()
                });
                let document = self.docs.entry(draft.path.clone()).or_default();
                document.previous = previous;
                document.text.clone_from(&draft.content);
                document.draft = Some(draft.id.clone());
                document.changed = Some(Instant::now());
                document.mtime = modified(&draft.path);
                document.conflict = conflict;
                document.message = message;
                self.update_views(&draft.path, null_mut(), true);
                self.render(self.active, true);
            }
            2 => {
                let name = draft
                    .path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .unwrap_or("Draft");
                let extension = draft
                    .path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .unwrap_or("md");
                let name = format!("{name} copy.{extension}");
                if let Some(target) = save_panel(&name) {
                    self.library
                        .export_as(&draft.path, &target, Some(&draft.content))?;
                }
            }
            3 if native::dialog(
                localized(en, "Discard this draft?", "復旧データを削除しますか？"),
                &info,
                &[
                    localized(en, "Cancel", "キャンセル"),
                    localized(en, "Discard", "削除"),
                ],
                null_mut(),
            ) == 1 =>
            {
                self.library.discard_draft(&draft.id)?;
            }
            _ => (),
        }
        Ok(())
    }
}

unsafe fn general(draft: &mut Settings, title: &str, en: bool) -> bool {
    let mut form = Form::default();
    form.option(
        localized(en, "Language", "言語"),
        &mut draft.language,
        &[("ja", "日本語"), ("en", "English")],
    );
    form.text(
        localized(en, "Default note name", "新規メモの初期名"),
        &mut draft.note_name,
        140,
        true,
    );
    form.flag(
        localized(en, "Restore workspace on launch", "起動時に作業状態を復元"),
        &mut draft.restore_session,
    );
    form.flag(
        localized(en, "Confirm before deleting", "削除時に確認"),
        &mut draft.confirm_delete,
    );
    form.flag(
        localized(en, "Use Trash", "ゴミ箱を使用"),
        &mut draft.use_trash,
    );
    if !form.save(title, en) {
        return false;
    }
    if draft.note_name.trim().is_empty()
        || draft.note_name.len() > 237
        || draft.note_name.starts_with('.')
        || draft
            .note_name
            .chars()
            .any(|character| character.is_control() || matches!(character, '/' | '\\'))
    {
        native::message(
            title,
            localized(
                en,
                "Enter a valid filename.",
                "有効なファイル名を入力してください。",
            ),
        );
        return false;
    }
    true
}

unsafe fn editor(draft: &mut Settings, title: &str, en: bool) -> bool {
    let mut form = Form::default();
    form.option(
        localized(en, "Default editing mode", "既定の編集モード"),
        &mut draft.mode,
        &[
            ("rich", localized(en, "Rich", "リッチテキスト")),
            ("source", localized(en, "Source", "ソース")),
            ("preview", localized(en, "Preview", "プレビュー")),
        ],
    );
    form.text(
        localized(en, "Editor font", "エディタフォント"),
        &mut draft.editor_font,
        192,
        false,
    );
    form.number(
        localized(en, "Font size", "文字サイズ"),
        &mut draft.editor_size,
        10,
        40,
    );
    form.number(
        localized(en, "Line height", "行間"),
        &mut draft.line_height,
        1.0,
        2.5,
    );
    form.number(
        localized(en, "Tab width", "タブ幅"),
        &mut draft.tab_size,
        1,
        8,
    );
    form.flag(
        localized(en, "Show line numbers", "行番号を表示"),
        &mut draft.line_numbers,
    );
    form.flag(
        localized(en, "Wrap long lines", "長い行を折り返す"),
        &mut draft.wrap,
    );
    form.flag(
        localized(en, "Automatic indentation", "自動インデント"),
        &mut draft.auto_indent,
    );
    form.flag(
        localized(en, "Autosave", "入力を停止すると自動保存"),
        &mut draft.autosave,
    );
    form.number(
        localized(en, "Autosave interval (ms)", "自動保存間隔（ms）"),
        &mut draft.autosave_ms,
        200,
        5000,
    );
    form.save(title, en)
}

unsafe fn appearance(draft: &mut Settings, title: &str, en: bool) -> bool {
    let defaults = Settings::default();
    if draft.theme_colors.accent.is_none() && draft.accent != defaults.accent {
        draft.theme_colors.accent = Some(draft.accent.clone());
        draft.accent.clone_from(&defaults.accent);
    }
    let buttons = [
        localized(en, "Save", "保存"),
        localized(en, "Cancel", "キャンセル"),
        localized(en, "Preview", "プレビュー"),
        localized(en, "Reset Theme", "テーマを既定値に戻す"),
    ];
    loop {
        let mut form = Form::default();
        form.option(
            localized(en, "Theme", "テーマ"),
            &mut draft.theme,
            &[
                ("dark", localized(en, "Dark", "ダーク")),
                ("light", localized(en, "Light", "ライト")),
                ("system", localized(en, "System", "システム設定")),
                ("paper", "Paper"),
                ("pine", "Pine"),
                ("midnight", "Midnight"),
            ],
        );
        form.optional_color(
            localized(en, "Accent", "アクセントカラー"),
            &mut draft.theme_colors.accent,
        );
        form.optional_color(
            localized(en, "Background", "背景色"),
            &mut draft.theme_colors.background,
        );
        form.optional_color(
            localized(en, "Text", "文字色"),
            &mut draft.theme_colors.text,
        );
        form.option(
            localized(en, "Density", "表示密度"),
            &mut draft.density,
            &[
                ("compact", localized(en, "Compact", "コンパクト")),
                ("comfortable", localized(en, "Comfortable", "ゆとり")),
            ],
        );
        form.flag(
            localized(
                en,
                "Show Explorer in new windows",
                "新しいウィンドウでエクスプローラーを表示",
            ),
            &mut draft.explorer_visible,
        );
        form.flag(
            localized(en, "Show status bar", "ステータスバーを表示"),
            &mut draft.status_visible,
        );
        form.text(
            localized(en, "UI font", "UIフォント"),
            &mut draft.ui_font,
            192,
            false,
        );
        let help = localized(
            en,
            "Enter a color as #RRGGBB or leave it blank to use the preset.",
            "色は #RRGGBB で入力します。空欄ではテーマの色を使います。",
        );
        match form.show(title, help, en, &buttons, &[0, 2, 3]) {
            0 => return true,
            2 => {
                let sample = crate::editor::Editor::new(
                    Rect::new(0.0, 0.0, 460.0, 132.0),
                    null_mut(),
                    workspace::Mode::Rich,
                    localized(
                        en,
                        "# Note heading\n\nOpen a [reference](https://example.org).",
                        "# メモの見出し\n\n[参照資料](https://example.org)を開く。",
                    ),
                    draft,
                );
                let _: () = msg_send![sample.text, setEditable: false];
                native::dialog(
                    buttons[2],
                    "",
                    &[localized(en, "Done", "閉じる")],
                    *sample.scroll,
                );
            }
            3 => {
                draft.theme.clone_from(&defaults.theme);
                draft.accent.clone_from(&defaults.accent);
                draft.theme_colors.clone_from(&defaults.theme_colors);
            }
            _ => return false,
        }
    }
}

unsafe fn terminal(draft: &mut Settings, title: &str, en: bool) -> bool {
    let mut form = Form::default();
    form.option(
        localized(en, "Shell", "既定のシェル"),
        &mut draft.shell,
        &[
            ("default", localized(en, "System", "OS設定")),
            ("zsh", "zsh"),
            ("bash", "bash"),
        ],
    );
    form.option(
        localized(en, "Working directory", "作業ディレクトリ"),
        &mut draft.terminal_dir,
        &[
            ("root", localized(en, "Notes", "メモフォルダ")),
            ("home", localized(en, "Home", "ホーム")),
            ("selected", localized(en, "Selected Folder", "選択フォルダ")),
            ("choose", localized(en, "Ask", "毎回選択")),
        ],
    );
    form.text(
        localized(en, "Font", "フォント"),
        &mut draft.terminal_font,
        192,
        false,
    );
    form.number(
        localized(en, "Font size", "文字サイズ"),
        &mut draft.terminal_size,
        9,
        36,
    );
    form.option(
        localized(en, "Cursor", "カーソル形状"),
        &mut draft.terminal_cursor,
        &[
            ("bar", localized(en, "Bar", "縦線")),
            ("block", localized(en, "Block", "ブロック")),
            ("underline", localized(en, "Underline", "下線")),
        ],
    );
    form.number(
        localized(en, "Scrollback lines", "スクロールバック行数"),
        &mut draft.terminal_scrollback,
        100,
        20_000,
    );
    form.option(
        localized(en, "Theme", "配色"),
        &mut draft.terminal_theme,
        &[
            ("dark", localized(en, "Dark", "ダーク")),
            ("light", localized(en, "Light", "ライト")),
        ],
    );
    form.save(title, en)
}

unsafe fn export(draft: &mut Settings, title: &str, en: bool) -> io::Result<bool> {
    let buttons = [
        localized(en, "Save", "保存"),
        localized(en, "Cancel", "キャンセル"),
        localized(en, "Choose Folder…", "保存先を選ぶ…"),
        localized(en, "Clear Folder", "保存先を解除"),
    ];
    loop {
        let help = draft.export_directory.as_ref().map_or_else(
            || {
                localized(
                    en,
                    "Ask for a destination when exporting.",
                    "書き出すときに保存先を選びます。",
                )
                .to_owned()
            },
            |directory| directory.display().to_string(),
        );
        let mut form = Form::default();
        form.option(
            localized(en, "Filename", "ファイル名"),
            &mut draft.export_name,
            &[
                ("original", localized(en, "Original", "元の名前")),
                ("date", localized(en, "Prefix with date", "日付を付ける")),
            ],
        );
        form.option(
            localized(en, "On filename collision", "同名ファイルがある場合"),
            &mut draft.export_collision,
            &[
                (
                    "number",
                    localized(en, "Number the new file", "連番を付ける"),
                ),
                ("skip", localized(en, "Skip", "スキップ")),
            ],
        );
        form.flag(
            localized(
                en,
                "Copy Markdown image attachments",
                "Markdown の画像もコピー",
            ),
            &mut draft.export_images,
        );
        form.flag(
            localized(
                en,
                "Reveal exported file in Finder",
                "Finder で書き出し先を表示",
            ),
            &mut draft.reveal_export,
        );
        match form.show(title, &help, en, &buttons, &[0, 2, 3]) {
            0 => return Ok(true),
            2 => {
                if let Some(directory) = native::panel_files(true, false).into_iter().next() {
                    draft.export_directory = Some(directory.canonicalize()?);
                }
            }
            3 => draft.export_directory = None,
            _ => return Ok(false),
        }
    }
}

unsafe fn templates(draft: &mut Settings, title: &str, en: bool) -> bool {
    let old: Vec<_> = draft
        .note_templates
        .iter()
        .map(|template| template.name.clone())
        .collect();
    let mut choices = old;
    if choices.len() < 30 {
        choices.push(localized(en, "Add Template…", "ひな形を追加…").to_owned());
    }
    let Some(index) = native::choose(title, &distinct_titles(choices)) else {
        return false;
    };
    let existing = index < draft.note_templates.len();
    let mut template = if existing {
        draft.note_templates[index].clone()
    } else {
        Template {
            id: new_id(),
            name: localized(en, "New Template", "新しいテンプレート").to_owned(),
            content: String::new(),
        }
    };
    let mut form = Form::default();
    form.text(
        localized(en, "Template name", "テンプレート名"),
        &mut template.name,
        100,
        true,
    );
    form.paragraph(
        localized(en, "Markdown", "Markdown本文"),
        &mut template.content,
    );
    let buttons = [
        localized(en, "Save", "保存"),
        localized(en, "Cancel", "キャンセル"),
        localized(en, "Delete", "削除"),
    ];
    match form.show(
        title,
        "",
        en,
        if existing { &buttons } else { &buttons[..2] },
        &[0],
    ) {
        0 => {
            template.name = template.name.trim().to_owned();
            if existing {
                draft.note_templates[index] = template;
            } else {
                draft.note_templates.push(template);
            }
            true
        }
        2 if existing => {
            draft.note_templates.remove(index);
            true
        }
        _ => false,
    }
}

unsafe fn how_to(title: &str, en: bool) {
    let instructions = localized(en,
        "⌘N creates a Markdown note. In Preview you can read the formatted note. Split Right and Split Down keep a reference beside your note. Drop files from Finder into the pane to import copies. ⌘P finds a file and ⇧⌘F searches note text. Export .md writes a separate copy. Choose Terminal to start a shell.",
        "⌘N でメモを作れます。Preview で Markdown を読み、Split Right や Split Down で資料を並べられます。Finder から資料をペインにドロップすると、コピーを取り込みます。⌘P でファイルを探し、⇧⌘F で本文を検索できます。Export .md は別ファイルとして書き出します。Terminal からシェルを開けます。",
    );
    let more = localized(en, "Margin note", "余白のメモ");
    if native::dialog(
        title,
        instructions,
        &[localized(en, "Done", "閉じる"), more],
        null_mut(),
    ) == 1
    {
        native::message(more, localized(en,
            "⌃ ⌥ ⇧ ⌘. Bring all four together, then add J.\nWhen the five windows open, type anything. To start the show, add the first symbol to Enter.",
            "⌃ ⌥ ⇧ ⌘。四つそろったら、最後の一文字は J。\n五つの窓が開いたら、好きなだけ書いていい。走らせるときだけ、最初の記号を Enter に添えて。",
        ));
    }
}

unsafe fn choose_rows(title: &str, rows: &[String], buttons: &[&str]) -> (isize, Vec<bool>) {
    let row_height = 26.0;
    let width = 545.0;
    let height = (rows.len() as f64 * row_height + 12.0).clamp(64.0, 254.0);
    let content_height = (rows.len() as f64 * row_height + 12.0).max(height);
    let scroll = native::view(class!(NSScrollView), Rect::new(0.0, 0.0, width, height));
    let content = native::view(class!(NSView), Rect::new(0.0, 0.0, width, content_height));
    let mut controls = Vec::with_capacity(rows.len());
    for (index, title) in rows.iter().enumerate() {
        let control = Owned::retain(msg_send![class!(NSButton),
            checkboxWithTitle: native::ns(title) target: null_mut::<objc::runtime::Object>() action: sel!(self)]);
        native::set_frame(
            *control,
            Rect::new(
                8.0,
                content_height - (index + 1) as f64 * row_height - 4.0,
                width - 33.0,
                24.0,
            ),
            2,
        );
        native::add(*content, *control);
        controls.push(control);
    }
    let _: () = msg_send![*scroll, setBorderType: 1_usize];
    let _: () = msg_send![*scroll, setHasVerticalScroller: true];
    let _: () = msg_send![*scroll, setDocumentView: *content];
    let clip: Id = msg_send![*scroll, contentView];
    let _: () =
        msg_send![clip, scrollToPoint: native::Point { x: 0.0, y: content_height - height }];
    let response = native::dialog(title, "", buttons, *scroll);
    let selected = controls
        .iter()
        .map(|control| {
            let state: isize = msg_send![**control, state];
            state == 1
        })
        .collect();
    (response, selected)
}

fn distinct_titles(titles: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    titles
        .into_iter()
        .map(|title| {
            if seen.insert(title.clone()) {
                return title;
            }
            for index in 2.. {
                let alternative = format!("{title} ({index})");
                if seen.insert(alternative.clone()) {
                    return alternative;
                }
            }
            unreachable!()
        })
        .collect()
}

unsafe fn save_panel(name: &str) -> Option<PathBuf> {
    let panel: Id = msg_send![class!(NSSavePanel), savePanel];
    let _: () = msg_send![panel, setNameFieldStringValue: native::ns(name)];
    let response: isize = msg_send![panel, runModal];
    if response != 1 {
        return None;
    }
    let url: Id = msg_send![panel, URL];
    let path: Id = msg_send![url, path];
    Some(PathBuf::from(native::string(path)))
}
