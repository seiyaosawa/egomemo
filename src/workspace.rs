use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{collections::HashSet, path::PathBuf};

pub const MAX_PANES: usize = 5;

use crate::library::new_id as id;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Source,
    #[default]
    Rich,
    Preview,
    Structure,
}

impl Mode {
    pub fn is_editor(self) -> bool {
        matches!(self, Self::Rich | Self::Source)
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Content {
    #[default]
    Empty,
    File {
        path: PathBuf,
        mode: Mode,
        #[serde(rename = "editMode", skip_serializing_if = "Option::is_none")]
        edit_mode: Option<Mode>,
        #[serde(skip_serializing_if = "Option::is_none")]
        block: Option<usize>,
    },
    Terminal {
        cwd: Option<PathBuf>,
        shell: String,
        title: String,
    },
}

impl Content {
    pub fn file(path: PathBuf, mode: Mode) -> Self {
        Self::File {
            path,
            mode,
            edit_mode: None,
            block: None,
        }
    }

    pub fn path(&self) -> Option<&PathBuf> {
        match self {
            Self::File { path, .. } => Some(path),
            _ => None,
        }
    }

    pub fn title(&self) -> String {
        match self {
            Self::File { path, .. } => name(path),
            Self::Terminal { title, .. } => title.clone(),
            Self::Empty => String::new(),
        }
    }
}

pub fn name(path: &std::path::Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Pane {
    pub id: String,
    pub content: Content,
    #[serde(default)]
    pub view: Map<String, Value>,
}

impl Pane {
    pub fn new(content: Content) -> Self {
        Self {
            id: id(),
            content,
            view: Map::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy)]
pub enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Layout {
    Pane {
        #[serde(rename = "paneId")]
        pane_id: String,
    },
    Split {
        direction: Direction,
        ratio: f64,
        first: Box<Self>,
        second: Box<Self>,
    },
}

impl Layout {
    fn leaf(id: &str) -> Self {
        Self::Pane {
            pane_id: id.to_owned(),
        }
    }

    fn first(&self) -> &str {
        match self {
            Self::Pane { pane_id } => pane_id,
            Self::Split { first, .. } => first.first(),
        }
    }

    pub fn visit(&self, visit: &mut impl FnMut(&str)) {
        match self {
            Self::Pane { pane_id } => visit(pane_id),
            Self::Split { first, second, .. } => {
                first.visit(visit);
                second.visit(visit);
            }
        }
    }

    fn replace(&mut self, target: &str, id: &str, edge: Edge) {
        match self {
            Self::Pane { pane_id } if pane_id == target => {
                let old = Box::new(Self::leaf(target));
                let new = Box::new(Self::leaf(id));
                let (first, second) = match edge {
                    Edge::Left | Edge::Top => (new, old),
                    Edge::Right | Edge::Bottom => (old, new),
                };
                let direction = match edge {
                    Edge::Left | Edge::Right => Direction::Horizontal,
                    Edge::Top | Edge::Bottom => Direction::Vertical,
                };
                *self = Self::Split {
                    direction,
                    ratio: 0.5,
                    first,
                    second,
                };
            }
            Self::Split { first, second, .. } => {
                first.replace(target, id, edge);
                second.replace(target, id, edge);
            }
            _ => {}
        }
    }

    fn without(self, target: &str) -> Option<Self> {
        match self {
            Self::Pane { ref pane_id } if pane_id == target => None,
            Self::Pane { .. } => Some(self),
            Self::Split {
                direction,
                ratio,
                first,
                second,
            } => match (first.without(target), second.without(target)) {
                (Some(first), Some(second)) => Some(Self::Split {
                    direction,
                    ratio,
                    first: Box::new(first),
                    second: Box::new(second),
                }),
                (first, second) => first.or(second),
            },
        }
    }

    fn rename(&mut self, map: &impl Fn(&str) -> String) {
        match self {
            Self::Pane { pane_id } => *pane_id = map(pane_id),
            Self::Split { first, second, .. } => {
                first.rename(map);
                second.rename(map);
            }
        }
    }

    pub fn resize(&mut self, branch: &str, ratio: f64) {
        if let Self::Split {
            first,
            second,
            ratio: old,
            ..
        } = self
        {
            match branch.as_bytes().split_first() {
                Some((b'0', _)) => first.resize(&branch[1..], ratio),
                Some((b'1', _)) => second.resize(&branch[1..], ratio),
                None => *old = ratio.clamp(0.08, 0.92),
                _ => {}
            }
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Tab {
    pub id: String,
    pub title: String,
    pub pinned: bool,
    pub panes: Vec<Pane>,
    pub layout: Layout,
    pub active: String,
    pub maximized: Option<String>,
}

impl Tab {
    pub fn new(content: Content) -> Self {
        let pane = Pane::new(content);
        Self {
            id: id(),
            title: String::new(),
            pinned: false,
            layout: Layout::leaf(&pane.id),
            active: pane.id.clone(),
            panes: vec![pane],
            maximized: None,
        }
    }

    pub fn label(&self) -> String {
        if !self.title.is_empty() {
            return self.title.clone();
        }
        let title = self.panes.iter().find_map(|pane| {
            let name = pane.content.title();
            (!name.is_empty()).then_some(name)
        });
        title.unwrap_or_else(|| "＋".to_owned())
    }

    pub fn active_pane(&mut self) -> &mut Pane {
        self.panes
            .iter_mut()
            .find(|pane| pane.id == self.active)
            .unwrap()
    }

    pub fn split(&mut self, edge: Edge, content: Content) {
        if self.panes.len() < MAX_PANES {
            let pane = Pane::new(content);
            self.layout.replace(&self.active, &pane.id, edge);
            self.active = pane.id.clone();
            self.maximized = None;
            self.panes.push(pane);
        }
    }

    pub fn close_pane(&mut self) {
        self.panes.retain(|pane| pane.id != self.active);
        if let Some(layout) = self.layout.clone().without(&self.active) {
            self.active = layout.first().to_owned();
            self.layout = layout;
        } else {
            let pane = Pane::new(Content::Empty);
            self.active = pane.id.clone();
            self.layout = Layout::leaf(&pane.id);
            self.panes.push(pane);
        }
        self.maximized = None;
    }

    pub fn relocate(&mut self, moved: &str, target: &str, edge: Option<Edge>) {
        if moved == target
            || ![moved, target]
                .iter()
                .all(|id| self.panes.iter().any(|pane| pane.id == *id))
        {
            return;
        }
        if let Some(edge) = edge {
            if let Some(mut layout) = self.layout.clone().without(moved) {
                layout.replace(target, moved, edge);
                self.layout = layout;
            }
        } else {
            self.layout.rename(&|id| match id {
                id if id == target => moved.to_owned(),
                id if id == moved => target.to_owned(),
                id => id.to_owned(),
            });
        }
    }

    pub fn duplicate(&self) -> Self {
        let mut tab = self.clone();
        let ids: std::collections::HashMap<_, _> = self
            .panes
            .iter()
            .map(|pane| (pane.id.clone(), id()))
            .collect();
        for pane in &mut tab.panes {
            pane.id = ids[&pane.id].clone();
        }
        tab.layout.rename(&|id| ids[id].clone());
        tab.active = ids[&tab.active].clone();
        tab.maximized = tab.maximized.map(|id| ids[&id].clone());
        tab.id = id();
        tab.pinned = false;
        tab
    }

    fn valid(&self) -> bool {
        let mut ids = Vec::new();
        self.layout.visit(&mut |id| ids.push(id.to_owned()));
        (1..=MAX_PANES).contains(&self.panes.len())
            && ids.len() == self.panes.len()
            && ids.iter().collect::<HashSet<_>>().len() == ids.len()
            && self
                .panes
                .iter()
                .map(|pane| &pane.id)
                .collect::<HashSet<_>>()
                .len()
                == ids.len()
            && self.panes.iter().all(|pane| ids.contains(&pane.id))
            && ids.contains(&self.active)
            && self
                .maximized
                .as_ref()
                .is_none_or(|pane| ids.contains(pane))
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Explorer {
    pub visible: bool,
    pub width: f64,
    pub expanded: Vec<PathBuf>,
    pub selected: Option<PathBuf>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Workspace {
    pub explorer: Explorer,
    pub tabs: Vec<Tab>,
    pub active: String,
    pub closed: Vec<Tab>,
}

impl Workspace {
    pub fn new(content: Content, visible: bool) -> Self {
        let tab = Tab::new(content);
        Self {
            explorer: Explorer {
                visible,
                width: 244.0,
                expanded: Vec::new(),
                selected: None,
            },
            active: tab.id.clone(),
            tabs: vec![tab],
            closed: Vec::new(),
        }
    }

    pub fn tab(&self) -> &Tab {
        self.tabs.iter().find(|tab| tab.id == self.active).unwrap()
    }

    pub fn tab_mut(&mut self) -> &mut Tab {
        self.tabs
            .iter_mut()
            .find(|tab| tab.id == self.active)
            .unwrap()
    }

    pub fn add_tab(&mut self, tab: Tab) {
        if self.tabs.len() < 100 {
            self.active = tab.id.clone();
            self.tabs.push(tab);
        }
    }

    pub fn close_tab(&mut self) {
        let index = self
            .tabs
            .iter()
            .position(|tab| tab.id == self.active)
            .unwrap();
        self.closed.insert(0, self.tabs.remove(index));
        self.closed.truncate(20);
        if self.tabs.is_empty() {
            self.tabs.push(Tab::new(Content::Empty));
        }
        self.active = self.tabs[index.saturating_sub(1)].id.clone();
    }

    pub fn reopen(&mut self) {
        if !self.closed.is_empty() && self.tabs.len() < 100 {
            let tab = self.closed.remove(0);
            self.add_tab(tab);
        }
    }

    fn valid(&self) -> bool {
        let ids: Vec<_> = self
            .tabs
            .iter()
            .flat_map(|tab| std::iter::once(&tab.id).chain(tab.panes.iter().map(|pane| &pane.id)))
            .collect();
        self.tabs.len() <= 100
            && self.closed.len() <= 20
            && self.tabs.iter().chain(&self.closed).all(Tab::valid)
            && ids.iter().collect::<HashSet<_>>().len() == ids.len()
            && self.tabs.iter().any(|tab| tab.id == self.active)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub struct Bounds {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Record {
    pub id: String,
    pub root: Option<PathBuf>,
    pub dirs: Vec<PathBuf>,
    pub workspace: Workspace,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bounds: Option<Bounds>,
    pub maximized: bool,
    pub fullscreen: bool,
}

impl Record {
    pub fn new(root: PathBuf, content: Content, visible: bool) -> Self {
        Self {
            id: id(),
            root: Some(root),
            dirs: Vec::new(),
            workspace: Workspace::new(content, visible),
            bounds: None,
            maximized: false,
            fullscreen: false,
        }
    }

    pub fn valid(&self) -> bool {
        self.workspace.valid()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_move_duplicate_and_close_keep_a_valid_layout() {
        let mut workspace = Workspace::new(Content::Empty, true);
        let first = workspace.tab().active.clone();
        for edge in [
            Edge::Left,
            Edge::Right,
            Edge::Top,
            Edge::Bottom,
            Edge::Right,
        ] {
            workspace.tab_mut().split(edge, Content::Empty);
        }
        assert_eq!(workspace.tab().panes.len(), 5);
        let last = workspace.tab().active.clone();
        workspace
            .tab_mut()
            .relocate(&first, &last, Some(Edge::Bottom));
        workspace.tab_mut().relocate(&first, &last, None);
        let copy = workspace.tab().duplicate();
        workspace.add_tab(copy);
        workspace.tab_mut().close_pane();
        workspace.close_tab();
        workspace.reopen();
        let restored: Workspace =
            serde_json::from_str(&serde_json::to_string(&workspace).unwrap()).unwrap();
        assert!(restored.valid());
        assert_eq!(restored.tab().panes.len(), 4);
    }
}
