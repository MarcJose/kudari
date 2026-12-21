// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Copies, moves and links files that were dropped on a terminal into its directory, where the
//! desktop has no service for that. Nothing is ever replaced: where a name is taken, the new file
//! gets a number, as `report (1).txt`.
//!
//! Others may write to the folders as well. So everything goes through folders and files that are
//! open: a link that takes the place of one meanwhile leads nowhere.

use std::ffi::{OsStr, OsString};
#[cfg(any(windows, test))]
use std::fs;
use std::fs::{File, FileTimes};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

#[cfg(unix)]
use rustix::fs::{AtFlags, FileType, Mode, OFlags};

use crate::i18n::tr_arg;

/// What becomes of the files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    Copy,
    Move,
    /// A symbolic link with the full path of the file.
    Link,
}

impl How {
    /// Its name in the entries of the menu.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Copy => "copy",
            Self::Move => "move",
            Self::Link => "link",
        }
    }

    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        [Self::Copy, Self::Move, Self::Link]
            .into_iter()
            .find(|how| how.name() == name)
    }
}

/// Brings `paths` into `folder` on a thread of its own, one after the other, and calls `failed` there
/// with a sentence for the user for each that did not work.
pub fn start(paths: Vec<PathBuf>, folder: PathBuf, how: How, failed: impl Fn(String) + Send + 'static) {
    let work = move || {
        for path in paths {
            if let Err(error) = bring(&path, &folder, how) {
                let text = tr_arg(
                    "@info",
                    "Copying, moving or linking failed for %1",
                    &format!("{}: {error}", path.display()),
                );
                failed(text);
            }
        }
    };
    // Without a thread, the system has none left, and the files stay where they are.
    let _ = std::thread::Builder::new().name("kudari-files".into()).spawn(work);
}

/// Brings a file or a folder with all that is in it into `folder`.
fn bring(path: &Path, folder: &Path, how: How) -> io::Result<()> {
    let (name, home) = path.file_name().zip(path.parent()).ok_or(ErrorKind::InvalidInput)?;
    let new = Folder::open(folder)?;
    if how == How::Link {
        return numbered(name, |name| new.link(path, name)).map(|_| ());
    }
    let old = Folder::open(home)?;
    let kind = old.kind(name)?;
    let into = folder.canonicalize()?;
    if how == How::Move && home.canonicalize().is_ok_and(|home| home == into) {
        return Ok(());
    }
    if kind == Kind::Folder && into.starts_with(path.canonicalize()?) {
        // Its copy would go on into itself.
        return Err(ErrorKind::InvalidInput.into());
    }
    let (target, made) = numbered(name, |target| make(&old, name, kind, &new, target))?;
    let which = match &made {
        Made::File(file) => Id::of(file)?,
        Made::Folder(folder) => folder.id()?,
        Made::Link => new.which(&target)?,
    };
    // The name is taken by something empty of the same kind, which a move replaces.
    let done = match how {
        How::Move => match old.rename(name, &new, &target) {
            Err(error) if error.kind() == ErrorKind::CrossesDevices => {
                fill(&old, name, made).and_then(|which| old.remove(name, which).map_err(|error| Left(error).into()))
            }
            moved => moved,
        },
        _ => fill(&old, name, made).map(|_| ()),
    };
    if done.as_ref().is_err_and(|error| !is_left(error)) {
        let _ = new.remove(&target, which);
    }
    done
}

/// All of it arrived, but the old one cannot go. The new one has to stay then, as some of the old one
/// may be gone.
#[derive(Debug)]
struct Left(io::Error);

impl std::fmt::Display for Left {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for Left {}

impl From<Left> for io::Error {
    fn from(left: Left) -> Self {
        Self::new(left.0.kind(), left)
    }
}

fn is_left(error: &io::Error) -> bool {
    error
        .get_ref()
        .is_some_and(<dyn std::error::Error + Send + Sync>::is::<Left>)
}

/// Calls `make` with `name`, and with a number in it for as long as the name is taken. Gives the name.
fn numbered<T>(name: &OsStr, make: impl Fn(&OsStr) -> io::Result<T>) -> io::Result<(OsString, T)> {
    let mut target = name.to_owned();
    let mut number = 0_u32;
    loop {
        match make(&target) {
            Err(error) if error.kind() == ErrorKind::AlreadyExists && number < 10_000 => number += 1,
            made => return made.map(|made| (target, made)),
        }
        let name = Path::new(name);
        target.clear();
        target.push(name.file_stem().unwrap_or_default());
        target.push(format!(" ({number})"));
        if let Some(ending) = name.extension() {
            target.push(".");
            target.push(ending);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    File,
    Folder,
    Link,
    /// A pipe or a device, which has nothing to copy.
    Other,
}

/// Tells a file or folder from another one that gets its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Id(u64, u64);

impl Id {
    #[cfg(unix)]
    fn of(file: &File) -> io::Result<Self> {
        use std::os::unix::fs::MetadataExt;

        let about = file.metadata()?;
        Ok(Self(about.dev(), about.ino()))
    }

    /// Windows does not let go of the names of what is open.
    #[cfg(windows)]
    #[expect(clippy::unnecessary_wraps, reason = "as elsewhere")]
    fn of(_: &File) -> io::Result<Self> {
        Ok(Self(0, 0))
    }
}

/// What [`make`] made.
enum Made {
    File(File),
    Folder(Folder),
    Link,
}

/// Makes an empty file or folder as `new_name` in `new`, or the same link, for `name` in `old`, where
/// nothing is yet. Until all of it is there, only the user can read it.
fn make(old: &Folder, name: &OsStr, kind: Kind, new: &Folder, new_name: &OsStr) -> io::Result<Made> {
    match kind {
        Kind::File => new.new_file(new_name).map(Made::File),
        Kind::Folder => new.new_folder(new_name).map(Made::Folder),
        Kind::Link => new.link(&old.leads_to(name)?, new_name).map(|()| Made::Link),
        Kind::Other => Err(ErrorKind::InvalidInput.into()),
    }
}

/// Fills what [`make`] made with what `name` in `old` has, and tells which one that was. A link is one
/// already.
fn fill(old: &Folder, name: &OsStr, made: Made) -> io::Result<Id> {
    match made {
        Made::File(mut new) => {
            let mut old = old.file(name)?;
            let about = old.metadata()?;
            if !about.is_file() {
                return Err(ErrorKind::InvalidInput.into());
            }
            io::copy(&mut old, &mut new)?;
            #[cfg_attr(not(unix), allow(unused_mut))]
            let mut permissions = about.permissions();
            // A copy of a program that runs as its owner would run as the user.
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                permissions.set_mode(permissions.mode() & 0o777);
            }
            new.set_permissions(permissions)?;
            // Not every file system keeps the time.
            if let Ok(time) = about.modified() {
                let _ = new.set_times(FileTimes::new().set_modified(time));
            }
            Id::of(&old)
        }
        Made::Folder(new) => {
            let old = old.folder(name)?;
            for name in old.names()? {
                let made = make(&old, &name, old.kind(&name)?, &new, &name)?;
                fill(&old, &name, made)?;
            }
            // Only now, as a folder can forbid what goes into it.
            new.allow_as(&old)?;
            old.id()
        }
        Made::Link => old.which(name),
    }
}

/// A folder that is open. Whatever happens to its name, this stays the same one.
#[cfg(unix)]
struct Folder(File);

#[cfg(unix)]
impl Folder {
    /// The one that a path leads to, also through links.
    fn open(path: &Path) -> io::Result<Self> {
        let folder = File::open(path)?;
        if folder.metadata()?.is_dir() {
            Ok(Self(folder))
        } else {
            Err(ErrorKind::NotADirectory.into())
        }
    }

    /// Opens what is in it, but no link, and without waiting for the other end of a pipe.
    fn inside(&self, name: &OsStr, how: OFlags) -> io::Result<File> {
        let how = how | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        Ok(rustix::fs::openat(&self.0, name, how, Mode::RUSR | Mode::WUSR)?.into())
    }

    fn file(&self, name: &OsStr) -> io::Result<File> {
        self.inside(name, OFlags::RDONLY)
    }

    fn folder(&self, name: &OsStr) -> io::Result<Self> {
        self.inside(name, OFlags::RDONLY | OFlags::DIRECTORY).map(Self)
    }

    fn new_file(&self, name: &OsStr) -> io::Result<File> {
        self.inside(name, OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL)
    }

    fn new_folder(&self, name: &OsStr) -> io::Result<Self> {
        use std::os::unix::fs::MetadataExt;

        rustix::fs::mkdirat(&self.0, name, Mode::RWXU)?;
        let new = self.folder(name)?;
        // One of somebody else may have come in its place.
        if new.0.metadata()?.uid() == rustix::process::geteuid().as_raw() {
            Ok(new)
        } else {
            Err(ErrorKind::PermissionDenied.into())
        }
    }

    fn link(&self, to: &Path, name: &OsStr) -> io::Result<()> {
        Ok(rustix::fs::symlinkat(to, &self.0, name)?)
    }

    fn leads_to(&self, name: &OsStr) -> io::Result<PathBuf> {
        use std::os::unix::ffi::OsStringExt;

        let to = rustix::fs::readlinkat(&self.0, name, Vec::new())?;
        Ok(OsString::from_vec(to.into_bytes()).into())
    }

    fn kind(&self, name: &OsStr) -> io::Result<Kind> {
        let about = rustix::fs::statat(&self.0, name, AtFlags::SYMLINK_NOFOLLOW)?;
        Ok(match FileType::from_raw_mode(about.st_mode) {
            FileType::RegularFile => Kind::File,
            FileType::Directory => Kind::Folder,
            FileType::Symlink => Kind::Link,
            _ => Kind::Other,
        })
    }

    fn names(&self) -> io::Result<Vec<OsString>> {
        use std::os::unix::ffi::OsStrExt;

        let mut names = Vec::new();
        for entry in rustix::fs::Dir::read_from(&self.0)? {
            let entry = entry?;
            let name = entry.file_name().to_bytes();
            if name != b"." && name != b".." {
                names.push(OsStr::from_bytes(name).to_owned());
            }
        }
        Ok(names)
    }

    /// Gives it the permissions of another one.
    fn allow_as(&self, other: &Self) -> io::Result<()> {
        self.0.set_permissions(other.0.metadata()?.permissions())
    }

    fn id(&self) -> io::Result<Id> {
        Id::of(&self.0)
    }

    /// Which one has that name now.
    fn which(&self, name: &OsStr) -> io::Result<Id> {
        let about = rustix::fs::statat(&self.0, name, AtFlags::SYMLINK_NOFOLLOW)?;
        // Their types depend on the system.
        #[allow(clippy::unnecessary_cast, clippy::cast_sign_loss)]
        Ok(Id(about.st_dev as u64, about.st_ino as u64))
    }

    fn rename(&self, name: &OsStr, new: &Self, new_name: &OsStr) -> io::Result<()> {
        Ok(rustix::fs::renameat(&self.0, name, &new.0, new_name)?)
    }

    /// Removes what has that name with all that is in it, if it is still the one it was.
    fn remove(&self, name: &OsStr, which: Id) -> io::Result<()> {
        if self.which(name)? != which {
            return Err(ErrorKind::NotFound.into());
        }
        if self.kind(name)? != Kind::Folder {
            return Ok(rustix::fs::unlinkat(&self.0, name, AtFlags::empty())?);
        }
        let folder = self.folder(name)?;
        if folder.id()? != which {
            return Err(ErrorKind::NotFound.into());
        }
        for name in folder.names()? {
            folder.remove(&name, folder.which(&name)?)?;
        }
        // This takes only an empty one.
        Ok(rustix::fs::unlinkat(&self.0, name, AtFlags::REMOVEDIR)?)
    }
}

/// Windows lets only few users make links, and folders of others are rare there.
#[cfg(windows)]
struct Folder(PathBuf);

#[cfg(windows)]
#[expect(clippy::unnecessary_wraps, clippy::unused_self, reason = "as elsewhere")]
impl Folder {
    fn open(path: &Path) -> io::Result<Self> {
        Ok(Self(path.to_owned()))
    }

    fn file(&self, name: &OsStr) -> io::Result<File> {
        File::open(self.0.join(name))
    }

    fn folder(&self, name: &OsStr) -> io::Result<Self> {
        Ok(Self(self.0.join(name)))
    }

    fn new_file(&self, name: &OsStr) -> io::Result<File> {
        File::create_new(self.0.join(name))
    }

    fn new_folder(&self, name: &OsStr) -> io::Result<Self> {
        fs::create_dir(self.0.join(name))?;
        self.folder(name)
    }

    fn link(&self, to: &Path, name: &OsStr) -> io::Result<()> {
        if self.0.join(to).is_dir() {
            std::os::windows::fs::symlink_dir(to, self.0.join(name))
        } else {
            std::os::windows::fs::symlink_file(to, self.0.join(name))
        }
    }

    fn leads_to(&self, name: &OsStr) -> io::Result<PathBuf> {
        fs::read_link(self.0.join(name))
    }

    fn kind(&self, name: &OsStr) -> io::Result<Kind> {
        let about = fs::symlink_metadata(self.0.join(name))?;
        Ok(if about.is_symlink() {
            Kind::Link
        } else if about.is_dir() {
            Kind::Folder
        } else if about.is_file() {
            Kind::File
        } else {
            Kind::Other
        })
    }

    fn names(&self) -> io::Result<Vec<OsString>> {
        fs::read_dir(&self.0)?
            .map(|entry| entry.map(|entry| entry.file_name()))
            .collect()
    }

    fn allow_as(&self, other: &Self) -> io::Result<()> {
        fs::set_permissions(&self.0, fs::metadata(&other.0)?.permissions())
    }

    fn id(&self) -> io::Result<Id> {
        Ok(Id(0, 0))
    }

    fn which(&self, _: &OsStr) -> io::Result<Id> {
        Ok(Id(0, 0))
    }

    fn rename(&self, name: &OsStr, new: &Self, new_name: &OsStr) -> io::Result<()> {
        fs::rename(self.0.join(name), new.0.join(new_name))
    }

    fn remove(&self, name: &OsStr, _: Id) -> io::Result<()> {
        if self.kind(name)? == Kind::Folder {
            fs::remove_dir_all(self.0.join(name))
        } else {
            fs::remove_file(self.0.join(name))
        }
    }
}

#[cfg(unix)]
#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    /// A new folder with `from` and `to` in it.
    fn desk(name: &str) -> (PathBuf, PathBuf) {
        let all = std::env::temp_dir().join(format!("kudari-transfer-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&all);
        let (from, to) = (all.join("from"), all.join("to"));
        fs::create_dir_all(from.join("folder/inner")).unwrap();
        fs::create_dir_all(&to).unwrap();
        fs::write(from.join("note.txt"), "new").unwrap();
        fs::write(from.join("folder/inner/deep"), "deep").unwrap();
        link(Path::new("inner/deep"), &from.join("folder/link"));
        (from, to)
    }

    fn link(to: &Path, place: &Path) {
        std::os::unix::fs::symlink(to, place).unwrap();
    }

    fn text(path: &Path) -> String {
        fs::read_to_string(path).unwrap()
    }

    #[test]
    fn a_copy_replaces_nothing() {
        let (from, to) = desk("copy");
        fs::write(to.join("note.txt"), "old").unwrap();
        fs::set_permissions(from.join("note.txt"), fs::Permissions::from_mode(0o4750)).unwrap();
        for _ in 0..2 {
            bring(&from.join("note.txt"), &to, How::Copy).unwrap();
        }
        assert_eq!(text(&to.join("note.txt")), "old");
        assert_eq!(text(&to.join("note (1).txt")), "new");
        assert_eq!(text(&to.join("note (2).txt")), "new");
        let copied = fs::metadata(to.join("note (1).txt")).unwrap();
        assert_eq!(copied.permissions().mode() & 0o7777, 0o750);
        let before = fs::metadata(from.join("note.txt")).unwrap();
        assert_eq!(copied.modified().unwrap(), before.modified().unwrap());
    }

    #[test]
    fn a_copy_is_private_until_it_is_there() {
        let (from, to) = desk("private");
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        fs::set_permissions(from.join("folder"), fs::Permissions::from_mode(0o755)).unwrap();
        let (old, new) = (Folder::open(&from).unwrap(), Folder::open(&to).unwrap());
        for (name, before, after) in [
            ("folder", 0o700, 0o755),
            ("note.txt", 0o600, mode(&from.join("note.txt"))),
        ] {
            let name = OsStr::new(name);
            let made = make(&old, name, old.kind(name).unwrap(), &new, name).unwrap();
            assert_eq!(mode(&to.join(name)), before);
            fill(&old, name, made).unwrap();
            assert_eq!(mode(&to.join(name)), after);
        }
    }

    #[test]
    fn a_link_that_comes_meanwhile_leads_nowhere() {
        let (from, to) = desk("meanwhile");
        let (old, new) = (Folder::open(&from).unwrap(), Folder::open(&to).unwrap());
        let (note, folder) = (OsStr::new("note.txt"), OsStr::new("folder"));
        let secret = to.join("secret");
        fs::create_dir(&secret).unwrap();
        fs::write(secret.join("deep"), "old").unwrap();
        fs::set_permissions(&secret, fs::Permissions::from_mode(0o700)).unwrap();
        // In the place of the new file and the new folder.
        let file = make(&old, note, Kind::File, &new, note).unwrap();
        fs::remove_file(to.join(note)).unwrap();
        link(&secret.join("deep"), &to.join(note));
        fill(&old, note, file).unwrap();
        assert_eq!(text(&secret.join("deep")), "old");
        let made = make(&old, folder, Kind::Folder, &new, folder).unwrap();
        fs::rename(to.join(folder), to.join("away")).unwrap();
        link(&secret, &to.join(folder));
        fill(&old, folder, made).unwrap();
        assert_eq!(fs::read_dir(&secret).unwrap().count(), 1);
        assert_eq!(fs::metadata(&secret).unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(text(&to.join("away/inner/deep")), "deep");
        // Where the name leads nowhere yet.
        link(&to.join("nothing"), &to.join("free"));
        assert!(make(&old, note, Kind::File, &new, OsStr::new("free")).is_err());
        assert!(!to.join("nothing").exists());
        // In the place of the old ones.
        fs::rename(from.join(note), from.join("before")).unwrap();
        link(&secret.join("deep"), &from.join(note));
        fs::rename(from.join(folder), from.join("before-too")).unwrap();
        link(&secret, &from.join(folder));
        for (name, kind) in [(note, Kind::File), (folder, Kind::Folder)] {
            let target = OsStr::new(if kind == Kind::File { "stolen" } else { "stolen-too" });
            let made = make(&old, name, kind, &new, target).unwrap();
            assert!(fill(&old, name, made).is_err());
        }
        assert_eq!(text(&to.join("stolen")), "");
        assert_eq!(fs::read_dir(to.join("stolen-too")).unwrap().count(), 0);
    }

    #[test]
    fn only_what_was_made_or_copied_is_removed() {
        let (from, to) = desk("remove");
        let folder = Folder::open(&from).unwrap();
        for name in ["folder", "note.txt"] {
            let name = OsStr::new(name);
            let which = folder.which(name).unwrap();
            // Something else gets the name, once a link and once one of the same kind.
            fs::rename(from.join(name), to.join(name)).unwrap();
            link(&to.join(name), &from.join(name));
            assert!(folder.remove(name, which).is_err());
            fs::remove_file(from.join(name)).unwrap();
            if name == "folder" {
                fs::create_dir(from.join(name)).unwrap();
            } else {
                fs::write(from.join(name), "other").unwrap();
            }
            assert!(folder.remove(name, which).is_err());
            assert!(from.join(name).exists() && to.join(name).exists());
        }
        // Links in it go, but not what they lead to.
        link(&to, &to.join("folder/inner/out"));
        let new = Folder::open(&to).unwrap();
        let name = OsStr::new("folder");
        new.remove(name, new.which(name).unwrap()).unwrap();
        assert!(!to.join(name).exists());
        assert_eq!(text(&to.join("note.txt")), "new");
    }

    #[test]
    fn a_folder_goes_with_all_that_is_in_it() {
        let (from, to) = desk("folder");
        fs::set_permissions(from.join("folder/inner"), fs::Permissions::from_mode(0o555)).unwrap();
        bring(&from.join("folder"), &to, How::Copy).unwrap();
        assert_eq!(text(&to.join("folder/inner/deep")), "deep");
        assert_eq!(fs::read_link(to.join("folder/link")).unwrap(), Path::new("inner/deep"));
        bring(&from.join("folder"), &to, How::Move).unwrap();
        assert!(!from.join("folder").exists());
        assert_eq!(text(&to.join("folder (1)/inner/deep")), "deep");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_move_to_another_disk_takes_all_of_it_along() {
        let (from, _) = desk("disk");
        // In memory, and so apart from every folder on a disk or in another place in memory.
        let to = Path::new("/dev/shm").join(format!("kudari-transfer-{}", std::process::id()));
        let _ = fs::remove_dir_all(&to);
        fs::create_dir(&to).unwrap();
        for name in ["folder", "note.txt"] {
            bring(&from.join(name), &to, How::Move).unwrap();
        }
        assert_eq!(fs::read_dir(&from).unwrap().count(), 0);
        assert_eq!(text(&to.join("folder/inner/deep")), "deep");
        assert_eq!(fs::read_link(to.join("folder/link")).unwrap(), Path::new("inner/deep"));
        assert_eq!(text(&to.join("note.txt")), "new");
        fs::remove_dir_all(to).unwrap();
    }

    #[test]
    fn a_folder_does_not_go_into_itself() {
        let (from, _) = desk("itself");
        let folder = from.join("folder");
        for how in [How::Copy, How::Move] {
            assert!(bring(&folder, &folder.join("inner"), how).is_err());
        }
        assert_eq!(fs::read_dir(folder.join("inner")).unwrap().count(), 1);
    }

    #[test]
    fn a_move_to_its_own_folder_does_nothing() {
        let (from, _) = desk("same");
        bring(&from.join("note.txt"), &from, How::Move).unwrap();
        assert_eq!(fs::read_dir(&from).unwrap().count(), 2);
        assert_eq!(text(&from.join("note.txt")), "new");
    }

    #[test]
    fn a_link_leads_to_the_file() {
        let (from, to) = desk("link");
        fs::write(to.join("note.txt"), "old").unwrap();
        bring(&from.join("note.txt"), &to, How::Link).unwrap();
        assert_eq!(fs::read_link(to.join("note (1).txt")).unwrap(), from.join("note.txt"));
        assert_eq!(text(&to.join("note.txt")), "old");
    }

    #[test]
    fn what_fails_leaves_nothing_and_is_told() {
        let (from, to) = desk("fails");
        // A pipe deep inside: a copy of it would wait for ever.
        let made = std::process::Command::new("mkfifo")
            .arg(from.join("folder/inner/pipe"))
            .status();
        assert!(made.unwrap().success());
        let (sender, told) = std::sync::mpsc::channel();
        let missing = from.join("missing");
        start(
            vec![from.join("folder"), missing, from.join("note.txt")],
            to.clone(),
            How::Copy,
            move |text| {
                sender.send(text).unwrap();
            },
        );
        let told: Vec<String> = told.iter().collect();
        assert_eq!(told.len(), 2, "{told:?}");
        assert!(
            told[0].contains("from/folder") && told[1].contains("from/missing"),
            "{told:?}"
        );
        assert!(from.join("folder/inner/deep").exists());
        let left: Vec<_> = fs::read_dir(&to)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(left, ["note.txt"]);
    }
}
