//! Publication of a completed, closed file beside its final destination.
use std::{io, path::Path};
use tempfile::TempPath;

pub fn publish(stage: TempPath, dest: &Path) -> io::Result<()> {
    let dest = std::path::absolute(dest)?;
    if stage.parent() != dest.parent() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "publication requires sibling paths",
        ));
    }
    // Do not use a link-based emulation on Android. Unsupported filesystems
    // must fail before exposing a partial file or replacing another writer.
    #[cfg(target_os = "android")]
    {
        use rustix::fs::{CWD, RenameFlags, renameat_with};
        let mut stage = stage;
        renameat_with(CWD, &*stage, CWD, &dest, RenameFlags::NOREPLACE)?;
        stage.disable_cleanup(true);
        Ok(())
    }
    #[cfg(not(target_os = "android"))]
    stage.persist_noclobber(dest).map_err(|e| e.error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn same_directory_exclusive_publication() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let make = || tempfile::NamedTempFile::new_in(dir.path()).map(|f| f.into_temp_path());
        let dest = dir.path().join("output");
        let other = tempfile::tempdir_in(dir.path())?;
        assert_eq!(
            publish(make()?, &other.path().join("x"))
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidInput
        );
        let stage = make()?;
        fs::write(&stage, b"first")?;
        publish(stage, &dest)?;
        assert!(publish(make()?, &dest).is_err());
        assert_eq!(fs::read(dest)?, b"first");
        Ok(())
    }
}
