// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT

//! Copies, moves and links files that were dropped on a terminal into its directory, where the
//! desktop has no service for that. Nothing is ever replaced: where a name is taken, the new file
//! gets a number, as `report (1).txt`.

use std::fs::{self, DirBuilder, File, FileTimes, Metadata, OpenOptions};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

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
    let name = path.file_name().ok_or(ErrorKind::InvalidInput)?;
    if how == How::Link {
        return numbered(folder, Path::new(name), |target| link(path, target)).map(|_| ());
    }
    let kind = fs::symlink_metadata(path)?;
    let home = path.parent().and_then(|parent| parent.canonicalize().ok());
    let into = folder.canonicalize()?;
    if how == How::Move && home.as_ref() == Some(&into) {
        return Ok(());
    }
    if kind.is_dir() && into.starts_with(path.canonicalize()?) {
        // Its copy would go on into itself.
        return Err(ErrorKind::InvalidInput.into());
    }
    let (target, file) = numbered(folder, Path::new(name), |target| make(path, &kind, target))?;
    // The name is taken by something empty of the same kind, which a move replaces.
    let done = match how {
        How::Move => match fs::rename(path, &target) {
            Err(error) if error.kind() == ErrorKind::CrossesDevices => {
                fill(path, &kind, &target, file).and_then(|()| {
                    if kind.is_dir() {
                        fs::remove_dir_all(path)
                    } else {
                        fs::remove_file(path)
                    }
                    .map_err(|error| Left(error).into())
                })
            }
            moved => moved,
        },
        _ => fill(path, &kind, &target, file),
    };
    if done.as_ref().is_err_and(|error| !is_left(error)) {
        let _ = if kind.is_dir() {
            fs::remove_dir_all(&target)
        } else {
            fs::remove_file(&target)
        };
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

/// Calls `make` with `name` in `folder`, and with a number in it for as long as the name is taken.
fn numbered<T>(folder: &Path, name: &Path, make: impl Fn(&Path) -> io::Result<T>) -> io::Result<(PathBuf, T)> {
    let mut target = folder.join(name);
    let mut number = 0_u32;
    loop {
        match make(&target) {
            Err(error) if error.kind() == ErrorKind::AlreadyExists && number < 10_000 => number += 1,
            made => return made.map(|made| (target, made)),
        }
        let mut next = name.file_stem().unwrap_or_default().to_owned();
        next.push(format!(" ({number})"));
        if let Some(ending) = name.extension() {
            next.push(".");
            next.push(ending);
        }
        target = folder.join(next);
    }
}

/// Makes an empty file or folder like `path`, or the same link, where nothing is yet. Until all of it is
/// there, only the user can read it. Gives the file, as its name may lead elsewhere later.
fn make(path: &Path, kind: &Metadata, target: &Path) -> io::Result<Option<File>> {
    if kind.is_dir() {
        let mut folder = DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut folder, 0o700);
        folder.create(target)?;
    } else if kind.is_symlink() {
        link(&fs::read_link(path)?, target)?;
    } else if kind.is_file() {
        let mut file = OpenOptions::new();
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut file, 0o600);
        return file.write(true).create_new(true).open(target).map(Some);
    } else {
        // A pipe or a device has nothing to copy.
        return Err(ErrorKind::InvalidInput.into());
    }
    Ok(None)
}

/// Fills what [`make`] made with what `path` has. A link is one already.
fn fill(path: &Path, kind: &Metadata, target: &Path, file: Option<File>) -> io::Result<()> {
    if let Some(mut file) = file {
        io::copy(&mut File::open(path)?, &mut file)?;
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut permissions = kind.permissions();
        // A copy of a program that runs as its owner would run as the user.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            permissions.set_mode(permissions.mode() & 0o777);
        }
        file.set_permissions(permissions)?;
        // Not every file system keeps the time.
        if let Ok(time) = kind.modified() {
            let _ = file.set_times(FileTimes::new().set_modified(time));
        }
    } else if kind.is_dir() {
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            let (from, to) = (entry.path(), target.join(entry.file_name()));
            let kind = entry.metadata()?;
            let file = make(&from, &kind, &to)?;
            fill(&from, &kind, &to, file)?;
        }
        // Only now, as a folder can forbid what goes into it.
        fs::set_permissions(target, kind.permissions())?;
    }
    Ok(())
}

#[cfg(unix)]
fn link(to: &Path, place: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(to, place)
}

#[cfg(windows)]
fn link(to: &Path, place: &Path) -> io::Result<()> {
    if to.is_dir() {
        std::os::windows::fs::symlink_dir(to, place)
    } else {
        std::os::windows::fs::symlink_file(to, place)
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
        std::os::unix::fs::symlink("inner/deep", from.join("folder/link")).unwrap();
        (from, to)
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
    fn a_copy_is_private_until_it_is_there_and_goes_nowhere_else() {
        let (from, to) = desk("private");
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        let kind = |name: &str| fs::symlink_metadata(from.join(name)).unwrap();
        fs::set_permissions(from.join("folder"), fs::Permissions::from_mode(0o755)).unwrap();
        make(&from.join("folder"), &kind("folder"), &to.join("folder")).unwrap();
        assert_eq!(mode(&to.join("folder")), 0o700);
        let (path, target) = (from.join("note.txt"), to.join("note.txt"));
        let file = make(&path, &kind("note.txt"), &target).unwrap();
        assert_eq!(mode(&target), 0o600);
        // Someone else puts a link in its place meanwhile.
        let other = to.join("other");
        fs::write(&other, "old").unwrap();
        fs::remove_file(&target).unwrap();
        link(&other, &target).unwrap();
        fill(&path, &kind("note.txt"), &target, file).unwrap();
        assert_eq!(text(&other), "old");
        // Nor does a link that leads nowhere yet.
        fs::remove_file(&other).unwrap();
        assert!(make(&path, &kind("note.txt"), &target).is_err());
        assert!(!other.exists());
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
