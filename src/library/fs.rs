use std::ffi::{CStr, CString, OsStr, OsString};
use std::fs::{File, Metadata};
use std::io::{self, Read, Seek, Write};
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd, RawFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};

use super::{invalid, new_id, Entry};

fn check(result: libc::c_int) -> io::Result<()> {
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn descriptor(fd: RawFd) -> io::Result<File> {
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // The successful syscall transferred ownership of the open descriptor.
    Ok(unsafe { File::from_raw_fd(fd) })
}

fn name(value: &std::ffi::OsStr) -> io::Result<CString> {
    CString::new(value.as_bytes()).map_err(|_| invalid("Invalid path"))
}

const DIRECTORY_FLAGS: libc::c_int =
    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;

fn open_directory_at(dir: RawFd, leaf: &CStr) -> io::Result<File> {
    descriptor(unsafe { libc::openat(dir, leaf.as_ptr(), DIRECTORY_FLAGS) })
}

pub(super) fn directory(path: &Path) -> io::Result<File> {
    let mut parts = path.components();
    if parts.next() != Some(Component::RootDir) {
        return Err(invalid("Expected an absolute directory path"));
    }
    let mut fd = descriptor(unsafe { libc::open(c"/".as_ptr(), DIRECTORY_FLAGS) })?;
    for part in parts {
        let Component::Normal(part) = part else {
            return Err(invalid("Invalid directory path"));
        };
        let part = name(part)?;
        fd = open_directory_at(fd.as_raw_fd(), &part)?;
    }
    Ok(fd)
}

fn parent(path: &Path) -> io::Result<(File, CString)> {
    let leaf = path
        .file_name()
        .ok_or_else(|| invalid("Missing file name"))?;
    let container = path
        .parent()
        .ok_or_else(|| invalid("Missing parent directory"))?;
    Ok((directory(container)?, name(leaf)?))
}

fn stat_at(dir: RawFd, leaf: &CStr) -> io::Result<libc::stat> {
    let mut value = std::mem::MaybeUninit::uninit();
    check(unsafe {
        libc::fstatat(
            dir,
            leaf.as_ptr(),
            value.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    })?;
    Ok(unsafe { value.assume_init() })
}

fn is_dir(stat: &libc::stat) -> bool {
    stat.st_mode & libc::S_IFMT == libc::S_IFDIR
}

fn is_regular(stat: &libc::stat) -> bool {
    stat.st_mode & libc::S_IFMT == libc::S_IFREG && stat.st_nlink == 1
}

pub(super) fn kind(path: &Path) -> io::Result<bool> {
    let (dir, leaf) = parent(path)?;
    let stat = stat_at(dir.as_raw_fd(), &leaf)?;
    if is_dir(&stat) || is_regular(&stat) {
        return Ok(is_dir(&stat));
    }
    Err(io::Error::new(
        io::ErrorKind::PermissionDenied,
        "Links and special files are not supported",
    ))
}

fn open_file_at(dir: RawFd, leaf: &CStr) -> io::Result<(File, Metadata)> {
    let before = stat_at(dir, leaf)?;
    if !is_regular(&before) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Expected a regular file without links",
        ));
    }
    let flags = libc::O_RDONLY | libc::O_NONBLOCK | libc::O_CLOEXEC | libc::O_NOFOLLOW;
    let fd = descriptor(unsafe { libc::openat(dir, leaf.as_ptr(), flags) })?;
    let opened = fd.metadata()?;
    if !opened.is_file()
        || opened.nlink() != 1
        || opened.ino() != before.st_ino
        || opened.dev() != before.st_dev as u64
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "File changed while opening",
        ));
    }
    Ok((fd, opened))
}

pub(super) fn open_file(path: &Path) -> io::Result<File> {
    let (dir, leaf) = parent(path)?;
    open_file_at(dir.as_raw_fd(), &leaf).map(|(file, _)| file)
}

fn same_file(a: &Metadata, b: &Metadata) -> bool {
    b.is_file()
        && b.nlink() == 1
        && (a.dev(), a.ino(), a.len(), a.mtime(), a.mtime_nsec())
            == (b.dev(), b.ino(), b.len(), b.mtime(), b.mtime_nsec())
}

fn same_leaf(before: &Metadata, actual: &libc::stat) -> bool {
    is_regular(actual)
        && (
            before.dev(),
            before.ino(),
            before.len(),
            before.mtime(),
            before.mtime_nsec(),
        ) == (
            actual.st_dev as u64,
            actual.st_ino,
            actual.st_size as u64,
            actual.st_mtime,
            actual.st_mtime_nsec,
        )
}

pub(super) fn read(path: &Path, limit: usize) -> io::Result<Vec<u8>> {
    let (dir, leaf) = parent(path)?;
    let (mut file, before) = open_file_at(dir.as_raw_fd(), &leaf)?;
    if before.len() > limit as u64 {
        return Err(invalid("File exceeds the size limit"));
    }
    let mut bytes = Vec::with_capacity(before.len() as usize);
    (&mut file).take(limit as u64 + 1).read_to_end(&mut bytes)?;
    let after = file.metadata()?;
    if bytes.len() as u64 != before.len()
        || !same_file(&before, &after)
        || (before.ctime(), before.ctime_nsec()) != (after.ctime(), after.ctime_nsec())
    {
        return Err(conflict("File changed while reading"));
    }
    Ok(bytes)
}

struct DirStream(*mut libc::DIR);
impl Drop for DirStream {
    fn drop(&mut self) {
        unsafe { libc::closedir(self.0) };
    }
}

pub(super) fn list(path: &Path, include_special: bool) -> io::Result<Vec<Entry>> {
    list_directory(directory(path)?, path, include_special)
}

fn list_directory(file: File, path: &Path, include_special: bool) -> io::Result<Vec<Entry>> {
    let fd = file.as_raw_fd();
    let ptr = unsafe { libc::fdopendir(fd) };
    if ptr.is_null() {
        return Err(io::Error::last_os_error());
    }
    let _ = file.into_raw_fd();
    let dir = DirStream(ptr);
    let mut entries = Vec::new();
    loop {
        // readdir reports both EOF and errors as null, so inspect errno after clearing it.
        let errno = unsafe { libc::__error() };
        unsafe { *errno = 0 };
        let item = unsafe { libc::readdir(dir.0) };
        if item.is_null() {
            if unsafe { *errno } != 0 {
                return Err(io::Error::last_os_error());
            }
            break;
        }
        let name = unsafe { CStr::from_ptr((*item).d_name.as_ptr()) };
        if matches!(name.to_bytes(), b"." | b"..") {
            continue;
        }
        let Ok(stat) = stat_at(fd, name) else {
            continue;
        };
        let directory = is_dir(&stat);
        if include_special || directory || is_regular(&stat) {
            entries.push(Entry {
                path: path.join(OsString::from_vec(name.to_bytes().to_vec())),
                name: name.to_string_lossy().into_owned(),
                directory,
            });
            if entries.len() > 50_000 {
                return Err(invalid("Folder contains too many entries"));
            }
        }
    }
    Ok(entries)
}

pub(super) fn mkdir(path: &Path) -> io::Result<()> {
    let (dir, leaf) = parent(path)?;
    check(unsafe { libc::mkdirat(dir.as_raw_fd(), leaf.as_ptr(), 0o700) })
}

pub(super) fn ensure_dir(path: &Path) -> io::Result<()> {
    match mkdir(path) {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => directory(path).map(drop),
        result => result,
    }
}

fn rename(from_dir: RawFd, from: &CStr, to_dir: RawFd, to: &CStr, flag: u32) -> io::Result<()> {
    check(unsafe { libc::renameatx_np(from_dir, from.as_ptr(), to_dir, to.as_ptr(), flag) })
}

fn create_file_at(dir: RawFd, leaf: &CStr) -> io::Result<File> {
    let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    descriptor(unsafe { libc::openat(dir, leaf.as_ptr(), flags, 0o600 as libc::c_uint) })
}

pub(super) fn sync_to_device(file: &File) -> io::Result<()> {
    loop {
        match check(unsafe { libc::fsync(file.as_raw_fd()) }) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            result => return result,
        }
    }
}

pub(super) fn create_staged_subdirectory(dir: &File, leaf: &OsStr) -> io::Result<File> {
    let leaf = name(leaf)?;
    let fd = dir.as_raw_fd();
    check(unsafe { libc::mkdirat(fd, leaf.as_ptr(), 0o700) })?;
    let child = open_directory_at(fd, &leaf)?;
    if child.metadata()?.dev() != dir.metadata()?.dev() {
        return Err(invalid("Staged folder must be on the destination device"));
    }
    Ok(child)
}

pub(super) fn write_staged_file(dir: &File, leaf: &OsStr, bytes: &[u8]) -> io::Result<()> {
    let mut file = create_file_at(dir.as_raw_fd(), &name(leaf)?)?;
    file.write_all(bytes)?;
    sync_to_device(&file)
}

fn check_directory_at(dir: RawFd, leaf: &CStr, expected: &Metadata) -> io::Result<()> {
    let actual = stat_at(dir, leaf)?;
    if !is_dir(&actual) || actual.st_dev as u64 != expected.dev() || actual.st_ino != expected.ino()
    {
        return Err(invalid("Folder location changed during the copy"));
    }
    Ok(())
}

pub(super) fn rename_staged_folder(
    parent: &File,
    staged: &File,
    source: &OsStr,
    target: &Path,
) -> io::Result<PathBuf> {
    let current = directory(
        target
            .parent()
            .ok_or_else(|| invalid("Missing parent directory"))?,
    )?
    .metadata()?;
    let expected = parent.metadata()?;
    if (current.dev(), current.ino()) != (expected.dev(), expected.ino()) {
        return Err(invalid("Destination folder moved during the copy"));
    }
    let fd = parent.as_raw_fd();
    let source = name(source)?;
    let metadata = staged.metadata()?;
    numbered(target, false, |candidate| {
        let leaf = name(
            candidate
                .file_name()
                .ok_or_else(|| invalid("Missing target name"))?,
        )?;
        check_directory_at(fd, &source, &metadata)?;
        rename(fd, &source, fd, &leaf, libc::RENAME_EXCL)
    })
    .map(|path| path.expect("numbering is enabled"))
}

pub(super) fn check_folder_location(path: &Path, expected: &File) -> io::Result<()> {
    let (dir, leaf) = parent(path)?;
    check_directory_at(dir.as_raw_fd(), &leaf, &expected.metadata()?)
}

pub(super) fn discard_staged_folder(dir: &File, leaf: &OsStr, staged: &File) -> io::Result<()> {
    let leaf = name(leaf)?;
    let parent = dir.as_raw_fd();
    let metadata = staged.metadata()?;
    check_directory_at(parent, &leaf, &metadata)?;
    for child in list_directory(staged.try_clone()?, Path::new(""), true)? {
        let child_name = child.path.as_os_str();
        let child_leaf = name(child_name)?;
        if child.directory {
            let child_dir = open_directory_at(staged.as_raw_fd(), &child_leaf)?;
            if child_dir.metadata()?.dev() != metadata.dev() {
                return Err(invalid("Staged folder must be on the destination device"));
            }
            discard_staged_folder(staged, child_name, &child_dir)?;
        } else {
            check(unsafe { libc::unlinkat(staged.as_raw_fd(), child_leaf.as_ptr(), 0) })?;
        }
    }
    check_directory_at(parent, &leaf, &metadata)?;
    check(unsafe { libc::unlinkat(parent, leaf.as_ptr(), libc::AT_REMOVEDIR) })
}

pub(super) fn move_exclusive(source: &Path, target: &Path) -> io::Result<()> {
    let (from, source_name) = parent(source)?;
    let (to, target_name) = parent(target)?;
    let before = stat_at(from.as_raw_fd(), &source_name)?;
    if !is_dir(&before) && !is_regular(&before) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Links and special files are not supported",
        ));
    }
    rename(
        from.as_raw_fd(),
        &source_name,
        to.as_raw_fd(),
        &target_name,
        libc::RENAME_EXCL,
    )?;
    let _ = to.sync_all();
    let _ = from.sync_all();
    Ok(())
}

pub(super) fn remove(path: &Path) -> io::Result<()> {
    let (dir, leaf) = parent(path)?;
    let stat = stat_at(dir.as_raw_fd(), &leaf)?;
    let flags = if is_dir(&stat) { libc::AT_REMOVEDIR } else { 0 };
    check(unsafe { libc::unlinkat(dir.as_raw_fd(), leaf.as_ptr(), flags) })?;
    let _ = dir.sync_all();
    Ok(())
}

pub(super) fn remove_tree(path: &Path, is_directory: bool) -> io::Result<()> {
    if is_directory {
        for item in list(path, true)? {
            remove_tree(&item.path, item.directory)?;
        }
    }
    remove(path)
}

struct Staged<'a> {
    parent: &'a File,
    name: CString,
    clean: bool,
}
impl Drop for Staged<'_> {
    fn drop(&mut self) {
        if self.clean {
            unsafe { libc::unlinkat(self.parent.as_raw_fd(), self.name.as_ptr(), 0) };
        }
        let _ = self.parent.sync_all();
    }
}

pub(super) fn conflict(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::AlreadyExists, message.into())
}

fn matches(file: &mut File, before: &Metadata, bytes: &[u8]) -> io::Result<bool> {
    if before.len() != bytes.len() as u64 {
        return Ok(false);
    }
    file.seek(io::SeekFrom::Start(0))?;
    let mut scratch = [0; 16384];
    for chunk in bytes.chunks(scratch.len()) {
        let buffer = &mut scratch[..chunk.len()];
        if let Err(error) = file.read_exact(buffer) {
            if error.kind() == io::ErrorKind::UnexpectedEof {
                return Ok(false);
            }
            return Err(error);
        }
        if buffer != chunk {
            return Ok(false);
        }
    }
    Ok(same_file(before, &file.metadata()?))
}

// A conflicting external writer keeps its own bytes. If both names change
// after a swap, the displaced file remains at the reported staging path.
pub(super) fn store(path: &Path, bytes: &[u8], previous: Option<&[u8]>) -> io::Result<()> {
    let (parent, leaf) = parent(path)?;
    let dir = parent.as_raw_fd();
    let old = if let Some(previous) = previous {
        let (mut file, before) = open_file_at(dir, &leaf).map_err(|error| match error.kind() {
            io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied => {
                conflict("File changed on disk")
            }
            _ => error,
        })?;
        if !matches(&mut file, &before, previous)? {
            return Err(conflict("File changed on disk"));
        }
        Some((file, before, previous))
    } else {
        None
    };

    let temp = CString::new(format!(".egomemo-stage-{}", new_id())).unwrap();
    let mut file = create_file_at(dir, &temp)?;
    let mut staged = Staged {
        parent: &parent,
        name: temp,
        clean: true,
    };
    if let Some((_, before, _)) = &old {
        file.set_permissions(std::fs::Permissions::from_mode(before.mode() & 0o777))?;
    }
    file.write_all(bytes)?;
    file.sync_all()?;
    let Some((mut original, before, previous)) = old else {
        rename(dir, &staged.name, dir, &leaf, libc::RENAME_EXCL)?;
        staged.clean = false;
        return Ok(());
    };

    if !stat_at(dir, &leaf).is_ok_and(|actual| same_leaf(&before, &actual)) {
        return Err(conflict("File changed on disk"));
    }
    let staged_meta = file.metadata()?;
    rename(dir, &staged.name, dir, &leaf, libc::RENAME_SWAP).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            conflict("File changed on disk")
        } else {
            error
        }
    })?;
    // From this point the temporary name holds the user's previous file.
    staged.clean = false;
    if stat_at(dir, &staged.name).is_ok_and(|actual| same_leaf(&before, &actual))
        && matches(&mut original, &before, previous).unwrap_or(false)
    {
        staged.clean = true;
        return Ok(());
    }
    if stat_at(dir, &leaf).is_ok_and(|actual| same_leaf(&staged_meta, &actual))
        && rename(dir, &staged.name, dir, &leaf, libc::RENAME_SWAP).is_ok()
    {
        staged.clean = true;
        return Err(conflict("File changed on disk"));
    }
    let retained = path.with_file_name(OsString::from_vec(staged.name.to_bytes().to_vec()));
    Err(conflict(format!(
        "Concurrent edits were retained at {}",
        retained.display()
    )))
}

pub(super) fn replace_state(path: &Path, bytes: &[u8]) -> io::Result<()> {
    match read(path, super::STATE_BYTES) {
        Ok(previous) => store(path, bytes, Some(&previous)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => store(path, bytes, None),
        Err(error) => Err(error),
    }
}

pub(super) fn numbered(
    path: &Path,
    skip: bool,
    mut action: impl FnMut(&Path) -> io::Result<()>,
) -> io::Result<Option<PathBuf>> {
    let stem = path
        .file_stem()
        .and_then(|name| name.to_str())
        .ok_or_else(|| invalid("Expected a UTF-8 file name"))?;
    let extension = path.extension().and_then(|extension| extension.to_str());
    for number in 1..=10_000 {
        let candidate = if number == 1 {
            path.to_owned()
        } else {
            let mut name = format!("{stem} {number}");
            if let Some(extension) = extension {
                name.push('.');
                name.push_str(extension);
            }
            path.with_file_name(name)
        };
        match action(&candidate) {
            Ok(()) => return Ok(Some(candidate)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists && skip => return Ok(None),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
            Err(error) => return Err(error),
        }
    }
    Err(conflict("No available file name"))
}
