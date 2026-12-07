use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Template {
    pub id: String,
    pub name: String,
    pub content: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemeColors {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub language: String,
    pub note_name: String,
    pub note_templates: Vec<Template>,
    pub restore_session: bool,
    pub confirm_delete: bool,
    pub use_trash: bool,
    pub mode: String,
    pub editor_font: String,
    pub editor_size: u32,
    pub line_height: f64,
    pub tab_size: u32,
    pub line_numbers: bool,
    pub wrap: bool,
    pub auto_indent: bool,
    pub autosave: bool,
    pub autosave_ms: u64,
    pub theme: String,
    pub accent: String,
    pub theme_colors: ThemeColors,
    pub density: String,
    pub explorer_visible: bool,
    pub status_visible: bool,
    pub ui_font: String,
    pub shell: String,
    pub terminal_dir: String,
    pub terminal_font: String,
    pub terminal_size: u32,
    pub terminal_cursor: String,
    pub terminal_scrollback: usize,
    pub terminal_theme: String,
    pub export_directory: Option<PathBuf>,
    pub export_name: String,
    pub export_collision: String,
    pub export_images: bool,
    pub reveal_export: bool,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            language: "ja".into(),
            note_name: "Untitled".into(),
            note_templates: Vec::new(),
            restore_session: true,
            confirm_delete: true,
            use_trash: true,
            mode: "rich".into(),
            editor_font: "JetBrains Mono".into(),
            editor_size: 14,
            line_height: 1.65,
            tab_size: 2,
            line_numbers: true,
            wrap: true,
            auto_indent: true,
            autosave: true,
            autosave_ms: 500,
            theme: "dark".into(),
            accent: "#82AAFF".into(),
            theme_colors: ThemeColors::default(),
            density: "compact".into(),
            explorer_visible: true,
            status_visible: true,
            ui_font: String::new(),
            shell: "default".into(),
            terminal_dir: "root".into(),
            terminal_font: "JetBrains Mono".into(),
            terminal_size: 13,
            terminal_cursor: "bar".into(),
            terminal_scrollback: 5000,
            terminal_theme: "dark".into(),
            export_directory: None,
            export_name: "original".into(),
            export_collision: "number".into(),
            export_images: true,
            reveal_export: false,
            extra: BTreeMap::new(),
        }
    }
}

impl Settings {
    pub(super) fn normalize(&mut self) {
        if super::name_ok(&self.note_name).is_err() || self.note_name.chars().count() > 140 {
            self.note_name = "Untitled".into();
        }
        self.note_templates.retain(|template| {
            super::is_id(&template.id)
                && !template.name.trim().is_empty()
                && template.name.chars().count() <= 100
                && template.content.chars().count() <= 100_000
        });
        self.note_templates.truncate(30);
        self.editor_size = self.editor_size.clamp(10, 40);
        self.line_height = self.line_height.clamp(1.0, 2.5);
        self.tab_size = self.tab_size.clamp(1, 8);
        self.autosave_ms = self.autosave_ms.clamp(200, 5000);
        self.terminal_size = self.terminal_size.clamp(9, 36);
        self.terminal_scrollback = self.terminal_scrollback.clamp(100, 20_000);
        if !matches!(self.language.as_str(), "ja" | "en") {
            self.language = "ja".into();
        }
        if !matches!(self.mode.as_str(), "source" | "rich" | "preview") {
            self.mode = "rich".into();
        }
        if !matches!(self.shell.as_str(), "default" | "zsh" | "bash") {
            self.shell = "default".into();
        }
        if !matches!(
            self.terminal_dir.as_str(),
            "home" | "root" | "selected" | "choose"
        ) {
            self.terminal_dir = "root".into();
        }
        if !matches!(self.terminal_cursor.as_str(), "block" | "underline" | "bar") {
            self.terminal_cursor = "bar".into();
        }
        if !matches!(self.terminal_theme.as_str(), "light" | "dark") {
            self.terminal_theme = "dark".into();
        }
        if !matches!(
            self.theme.as_str(),
            "dark" | "light" | "system" | "paper" | "pine" | "midnight"
        ) {
            self.theme = "dark".into();
        }

        let is_color = |color: &str| {
            color.len() == 7
                && color.starts_with('#')
                && color[1..].bytes().all(|byte| byte.is_ascii_hexdigit())
        };
        if !is_color(&self.accent) {
            self.accent = "#82AAFF".into();
        }
        for color in [
            &mut self.theme_colors.accent,
            &mut self.theme_colors.text,
            &mut self.theme_colors.background,
        ] {
            if color.as_deref().is_some_and(|value| !is_color(value)) {
                *color = None;
            }
        }
    }

    pub fn templates(&self) -> Vec<Template> {
        let builtins = if self.language == "en" {
            [
                (
                    "daily",
                    "Daily Log",
                    "# Daily Log\n\n## What I did\n\n## What I learned\n\n## What’s next\n",
                ),
                (
                    "meeting",
                    "Meeting Notes",
                    "# Meeting Notes\n\n## Agenda\n\n## Decisions\n\n## Next actions\n\n- [ ] \n",
                ),
                (
                    "research",
                    "Research Notes",
                    "# Research Notes\n\n## Questions\n\n## Findings\n\n## References\n",
                ),
            ]
        } else {
            [
                (
                    "daily",
                    "日報",
                    "# 日報\n\n## 今日やったこと\n\n## 気づいたこと\n\n## 次にやること\n",
                ),
                (
                    "meeting",
                    "議事録",
                    "# 議事録\n\n## 議題\n\n## 決まったこと\n\n## 次のアクション\n\n- [ ] \n",
                ),
                (
                    "research",
                    "調べもの",
                    "# 調べもの\n\n## 知りたいこと\n\n## わかったこと\n\n## 参考資料\n",
                ),
            ]
        };
        builtins
            .into_iter()
            .map(|(id, name, content)| Template {
                id: id.into(),
                name: name.into(),
                content: content.into(),
            })
            .chain(self.note_templates.iter().cloned())
            .collect()
    }
}
