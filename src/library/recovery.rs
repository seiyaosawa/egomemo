use std::io;
use std::path::{Path, PathBuf};

use super::{fs, invalid, is_id, new_id, now_ms, validate_edit, Draft, Library, TrashItem};

const INDEX: &str = "trash/index.json";

impl Library {
    pub fn trash(&mut self, path: &Path) -> io::Result<()> {
        self.scope(path, false, false)?;
        let directory = fs::kind(path)?;
        let mut items = self.load_state::<Vec<TrashItem>>(INDEX)?;
        let mut item = TrashItem {
            id: new_id(),
            original: path.to_owned(),
            directory,
            time: now_ms(),
            volume: false,
        };
        // Persist the restore path before moving the payload.
        items.push(item.clone());
        self.write_state(INDEX, &items)?;
        let mut moved = fs::move_exclusive(path, &self.trash_payload(&item));
        if moved
            .as_ref()
            .is_err_and(|error| error.raw_os_error() == Some(libc::EXDEV))
        {
            item.volume = true;
            let payload = self.trash_payload(&item);
            moved = fs::ensure_dir(payload.parent().expect("trash directory")).and_then(|()| {
                *items.last_mut().expect("new trash item") = item;
                self.write_state(INDEX, &items)?;
                fs::move_exclusive(path, &payload)
            });
        }
        if let Err(error) = moved {
            items.pop();
            let _ = self.write_state(INDEX, &items);
            return Err(error);
        }
        self.remove_recent(path);
        Ok(())
    }

    pub fn remove_permanently(&mut self, path: &Path) -> io::Result<()> {
        self.scope(path, false, false)?;
        fs::remove_tree(path, fs::kind(path)?)?;
        self.remove_recent(path);
        Ok(())
    }

    fn remove_recent(&mut self, path: &Path) {
        self.recent.retain(|recent| !recent.starts_with(path));
        let _ = self.write_state("recent-files.json", &self.recent);
    }

    fn trash_payload(&self, entry: &TrashItem) -> PathBuf {
        if entry.volume {
            entry
                .original
                .with_file_name(".egomemo-trash")
                .join(&entry.id)
        } else {
            self.profile.join("trash").join(&entry.id)
        }
    }

    pub fn trashed(&self) -> io::Result<Vec<TrashItem>> {
        let mut items = self.load_state::<Vec<TrashItem>>(INDEX)?;
        items.retain(|entry| {
            is_id(&entry.id)
                && self.scope(&entry.original, false, false).is_ok()
                && fs::kind(&self.trash_payload(entry))
                    .is_ok_and(|directory| directory == entry.directory)
        });
        items.sort_by_key(|entry| std::cmp::Reverse(entry.time));
        Ok(items)
    }

    pub fn restore(&self, id: &str) -> io::Result<PathBuf> {
        let (item, remaining) = self.trash_change(id)?;
        let payload = self.trash_payload(&item);
        fs::move_exclusive(&payload, &item.original)?;
        if let Err(error) = self.write_state(INDEX, &remaining) {
            let _ = fs::move_exclusive(&item.original, &payload);
            return Err(error);
        }
        Ok(item.original)
    }

    pub fn purge(&self, id: &str) -> io::Result<()> {
        let (item, remaining) = self.trash_change(id)?;
        fs::remove_tree(&self.trash_payload(&item), item.directory)?;
        self.write_state(INDEX, &remaining)
    }

    fn trash_change(&self, id: &str) -> io::Result<(TrashItem, Vec<TrashItem>)> {
        let mut entries = self.trashed()?;
        let index = entries
            .iter()
            .position(|entry| entry.id == id)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Trash item not found"))?;
        Ok((entries.remove(index), entries))
    }

    pub fn drafts(&self) -> io::Result<Vec<Draft>> {
        let mut drafts = Vec::new();
        for entry in fs::list(&self.profile.join("recovery"), false)? {
            let Some(id) = entry.name.strip_suffix(".json").filter(|id| is_id(id)) else {
                continue;
            };
            let Ok(Some(draft)) =
                self.load_state::<Option<Draft>>(&format!("recovery/{}", entry.name))
            else {
                continue;
            };
            if draft.id == id
                && self.scope(&draft.path, false, false).is_ok()
                && validate_edit(&draft.content).is_ok()
            {
                drafts.push(draft);
            }
        }
        drafts.sort_by_key(|draft| std::cmp::Reverse(draft.updated_at));
        Ok(drafts)
    }

    pub fn save_draft(
        &self,
        id: Option<&str>,
        path: &Path,
        content: &str,
        base: Option<&str>,
    ) -> io::Result<String> {
        self.scope(path, false, false)?;
        validate_edit(content)?;
        if let Some(base) = base {
            validate_edit(base)?;
        }
        if id.is_some_and(|id| !is_id(id)) {
            return Err(invalid("Invalid draft ID"));
        }
        let id = id.map_or_else(new_id, str::to_owned);
        self.write_state(
            &format!("recovery/{id}.json"),
            &Draft {
                id: id.clone(),
                path: path.to_owned(),
                content: content.to_owned(),
                base: base.map(str::to_owned),
                updated_at: now_ms(),
            },
        )?;
        Ok(id)
    }

    pub fn discard_draft(&self, id: &str) -> io::Result<()> {
        if !is_id(id) {
            return Err(invalid("Invalid draft ID"));
        }
        match fs::remove(&self.profile.join("recovery").join(format!("{id}.json"))) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    }
}
