//! Recover interrupted FAT replacements and migrate an NRO save directory once per user.
use std::{fs, io, path::Path};

pub(super) fn recover(dir: &Path) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            recover(&path)?;
        } else if path.extension().is_some_and(|ext| ext == "cln-prev") {
            let target = path.with_extension("");
            if target.try_exists()? {
                fs::remove_file(path)?;
            } else {
                fs::rename(path, target)?;
            }
        }
    }
    Ok(())
}

pub(super) fn import(
    from: &Path,
    to: &Path,
    commit: impl Fn() -> io::Result<()>,
) -> io::Result<()> {
    const MARKER: &str = ".cln-sd-import";
    if !from.is_dir() {
        return Ok(());
    }
    let marker = to.join(MARKER);
    if !marker.try_exists()? {
        if fs::read_dir(to)?.next().transpose()?.is_some() {
            return Ok(());
        }
        fs::write(&marker, [])?;
        commit()?;
    }
    fn copy(from: &Path, to: &Path, commit: &impl Fn() -> io::Result<()>) -> io::Result<()> {
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            let dest = to.join(entry.file_name());
            if entry.file_type()?.is_dir() {
                fs::create_dir_all(&dest)?;
                copy(&entry.path(), &dest, commit)?;
            } else if entry.file_type()?.is_file() && !dest.try_exists()? {
                let tmp = to.join(".cln-import-part");
                fs::copy(entry.path(), &tmp)?;
                fs::rename(&tmp, &dest)?;
                commit()?;
            }
        }
        Ok(())
    }
    copy(from, to, &commit)?;
    fs::remove_file(marker)?;
    commit()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, path::PathBuf};

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(label: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("clannad-switch-{label}-{}", std::process::id()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn resumes_migration_after_one_slot_was_committed() -> io::Result<()> {
        let tmp = TempDir::new("resume");
        let sd = tmp.0.join("sd");
        let user = tmp.0.join("user");
        fs::create_dir(&sd)?;
        fs::create_dir(&user)?;
        fs::write(sd.join("slot-1.json"), b"first")?;
        fs::write(sd.join("slot-2.json"), b"second")?;
        let commits = Cell::new(0);
        assert!(
            import(&sd, &user, || {
                commits.set(commits.get() + 1);
                if commits.get() == 2 {
                    return Err(io::Error::other("commit interrupted"));
                }
                Ok(())
            })
            .is_err()
        );
        import(&sd, &user, || Ok(()))?;
        assert_eq!(fs::read(user.join("slot-2.json"))?, b"second");
        assert_eq!(fs::read(user.join("slot-1.json"))?, b"first");
        assert!(!user.join(".cln-sd-import").exists());
        Ok(())
    }

    #[test]
    fn restores_previous_slot_only_when_replacement_is_missing() -> io::Result<()> {
        let tmp = TempDir::new("restore");
        let slot = tmp.0.join("slot.json");
        let backup = tmp.0.join("slot.json.cln-prev");
        fs::write(&backup, b"old")?;
        recover(&tmp.0)?;
        assert_eq!(fs::read(&slot)?, b"old");
        fs::write(&backup, b"old")?;
        fs::write(&slot, b"new")?;
        recover(&tmp.0)?;
        assert_eq!(fs::read(&slot)?, b"new");
        assert!(!backup.exists());
        Ok(())
    }
}
