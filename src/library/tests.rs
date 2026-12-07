use super::*;
use std::os::unix::fs::symlink;

struct Temp(PathBuf);
impl Temp {
    fn new() -> io::Result<Self> {
        let path = std::env::temp_dir().join(format!("egomemo-library-{}", new_id()));
        std_fs::DirBuilder::new().mode(0o700).create(&path)?;
        Ok(Self(path.canonicalize()?))
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std_fs::remove_dir_all(&self.0);
    }
}

#[test]
fn managed_imports_are_independent_and_reject_links_and_storage() -> io::Result<()> {
    let temp = Temp::new()?;
    let profile = temp.0.join("profile");
    let library = Library::open(&profile)?;
    let folder = temp.0.join("source");
    std_fs::create_dir(&folder)?;
    let original = folder.join("日本語.md");
    std_fs::write(&original, "# 原文\r\n")?;
    let hard_source = temp.0.join("outside.txt");
    std_fs::write(&hard_source, "outside")?;
    std_fs::hard_link(&hard_source, folder.join("hard.txt"))?;
    symlink(&hard_source, folder.join("link.txt"))?;
    symlink(&folder, temp.0.join("folder-link"))?;

    let first = library.import(&original, &library.root)?.path;
    let second = library.import(&original, &library.root)?.path;
    assert_eq!(first, library.root.join("日本語.md"));
    assert_eq!(second, library.root.join("日本語 2.md"));
    library.write(&first, "変更したコピー", "# 原文\r\n")?;
    assert_eq!(std_fs::read_to_string(&original)?, "# 原文\r\n");

    let copy = library.import(&folder, &library.root)?.path;
    let children = library.list(&copy)?;
    assert_eq!(children.len(), 1);
    assert_eq!(children[0].name, "日本語.md");
    assert!(library
        .import(&temp.0.join("folder-link"), &library.root)
        .is_err());
    assert!(library.import(&profile, &library.root).is_err());
    assert!(library.import(&temp.0, &library.root).is_err());

    let escaped = library.root.join("escaped");
    symlink(&folder, &escaped)?;
    assert!(library.new_note(&escaped, "no").is_err());
    assert!(library.read(&escaped.join("日本語.md")).is_err());
    symlink(&hard_source, library.root.join("link.txt"))?;
    std_fs::hard_link(&hard_source, library.root.join("hard.txt"))?;
    assert!(library.read(&library.root.join("link.txt")).is_err());
    assert!(library.read(&library.root.join("hard.txt")).is_err());
    assert_eq!(std_fs::read_to_string(&hard_source)?, "outside");
    Ok(())
}

#[test]
fn folder_import_preserves_nested_contents_and_keeps_the_existing_folder() -> io::Result<()> {
    let temp = Temp::new()?;
    let library = Library::open(&temp.0.join("profile"))?;
    let source = temp.0.join("資料");
    std_fs::create_dir_all(source.join("nested/empty"))?;
    std_fs::write(source.join("nested/文書.md"), b"# imported\r\n")?;
    let existing = library.root.join("資料");
    std_fs::create_dir(&existing)?;
    std_fs::write(existing.join("existing.md"), "existing")?;

    let imported = library.import(&source, &library.root)?.path;

    assert_eq!(imported, library.root.join("資料 2"));
    assert_eq!(
        std_fs::read(imported.join("nested/文書.md"))?,
        b"# imported\r\n"
    );
    assert!(imported.join("nested/empty").is_dir());
    assert_eq!(std_fs::read(existing.join("existing.md"))?, b"existing");
    assert_eq!(std_fs::read_dir(&library.root)?.count(), 2);
    Ok(())
}

#[test]
fn rejected_folder_import_leaves_neither_a_copy_nor_a_staging_folder() -> io::Result<()> {
    let temp = Temp::new()?;
    let library = Library::open(&temp.0.join("profile"))?;
    let source = temp.0.join("oversized");
    std_fs::create_dir_all(source.join("nested"))?;
    std_fs::write(source.join("ordinary.md"), "a valid note")?;
    File::create(source.join("nested/too-large.bin"))?.set_len(MEDIA_BYTES as u64 + 1)?;

    let error = library.import(&source, &library.root).unwrap_err();

    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    assert_eq!(std_fs::read_dir(&library.root)?.count(), 0);
    assert_eq!(std_fs::read(source.join("ordinary.md"))?, b"a valid note");
    Ok(())
}

#[test]
fn stale_writes_leave_external_bytes_and_legacy_drafts_are_recoverable() -> io::Result<()> {
    let temp = Temp::new()?;
    let profile = temp.0.join("profile");
    let library = Library::open(&profile)?;
    let path = library.new_note(&library.root, "初稿")?;
    std_fs::write(&path, "ディスク上の最新版")?;
    assert_eq!(
        library.write(&path, "編集内容", "初稿").unwrap_err().kind(),
        io::ErrorKind::AlreadyExists
    );
    assert_eq!(library.read(&path)?, "ディスク上の最新版");

    // Old Electron profiles already contain drafts in this shape.
    let id = "00000000-0000-4000-8000-000000000000";
    std_fs::write(
        profile.join(format!("recovery/{id}.json")),
        serde_json::to_vec(&serde_json::json!({
            "id": id, "path": path, "content": "編集中", "base": "初稿", "updatedAt": 1024,
        }))?,
    )?;
    let mut drafts = library.drafts()?;
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts.remove(0).content, "編集中");
    library.save_draft(Some(id), &path, "続き", Some("初稿"))?;
    let reopened = Library::open(&profile)?;
    assert_eq!(reopened.drafts()?[0].content, "続き");
    reopened.discard_draft(id)?;
    assert!(reopened.drafts()?.is_empty());
    assert_eq!(reopened.read(&path)?, "ディスク上の最新版");
    Ok(())
}

#[test]
fn export_copies_images_without_roundtripping_markdown_or_overwriting_files() -> io::Result<()> {
    let temp = Temp::new()?;
    let library = Library::open(&temp.0.join("profile"))?;
    let original =
        "# 原文\r\n\r\n![写真][pic]\r\n\r\n[pic]: 画像.png \"タイトル\"\r\n\r\n$\\mu$\r\n";
    let note = library.new_note(&library.root, original)?;
    std_fs::write(library.root.join("画像.png"), [1, 2, 3])?;
    let dest = temp.0.join("exports");
    std_fs::create_dir(&dest)?;
    let path = library.export(&note, &dest, None)?.unwrap();
    let again = library.export(&note, &dest, None)?.unwrap();
    assert_ne!(path, again);
    let href = ".assets/images/%E7%94%BB%E5%83%8F.png";
    assert_eq!(
        std_fs::read_to_string(path)?,
        original.replace("[pic]: 画像.png", &format!("[pic]: {href}"))
    );
    assert_eq!(std_fs::read(dest.join(percent_decode(href)?))?, [1, 2, 3]);
    assert_eq!(library.read(&note)?, original);
    assert!(library.export(&note, &library.root, None).is_err());
    Ok(())
}

#[test]
fn compatible_settings_search_bookmarks_and_trash_survive_reopen() -> io::Result<()> {
    let temp = Temp::new()?;
    let profile = temp.0.join("profile");
    Library::open(&profile)?;
    std_fs::write(
        profile.join("settings.json"),
        r#"{"language":"en","noteName":"Notes","editorSize":19,"existingPreference":true}"#,
    )?;
    let mut library = Library::open(&profile)?;
    library.settings.editor_size = 24;
    library.save_settings()?;
    let saved: serde_json::Value = library.load_state("settings.json")?;
    assert_eq!(saved["existingPreference"], true);

    let folder = library.new_folder(&library.root, "資料")?;
    let first = library.new_note(&folder, "1\r\n😀日本語が入ります\rthird")?;
    let renamed = library.root.join("資料.md");
    library.toggle_pin(&first)?;
    library.record_recent(&first)?;
    let moved = library.move_to(&first, &library.root.clone())?;
    assert_eq!(library.rename(&moved, "資料.md")?, renamed);
    assert_eq!(library.markers[0].path, renamed);
    assert_eq!(library.recent[0], renamed);
    let matches = library.search(Search {
        query: "日本語",
        extension: "md",
        ..Search::default()
    })?;
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].path, renamed);
    assert_eq!((matches[0].line, matches[0].from, matches[0].to), (2, 2, 5));
    assert_eq!(matches[0].text, "😀日本語が入ります");
    assert!(library
        .search(Search {
            query: "[",
            regex: true,
            ..Search::default()
        })
        .is_err());

    library.trash(&renamed)?;
    assert!(!renamed.exists());
    let mut reopened = Library::open(&profile)?;
    let items = reopened.trashed()?;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].original, renamed);
    assert_eq!(reopened.restore(&items[0].id)?, renamed);
    assert!(reopened.trashed()?.is_empty());
    reopened.trash(&renamed)?;
    reopened.purge(&reopened.trashed()?[0].id)?;
    assert!(!renamed.exists());
    assert!(reopened.trashed()?.is_empty());
    Ok(())
}
