use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::file_digest;

/// `Baseline` pins the executable identity and reproduction instructions.
///
/// @type
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Baseline {
    schema_version: u32,
    pub sha256: String,
    pub revision: String,
    pub recipe: String,
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// `verify` checks a frozen executable against its registry entry.
///
/// @param: directory - immutable registration directory
/// @return: validated metadata or an artifact error
pub fn verify(directory: &Path) -> io::Result<Baseline> {
    let metadata_path = directory.join("baseline.json");
    if !fs::symlink_metadata(&metadata_path)?.is_file() {
        return Err(invalid("baseline metadata must be a regular file"));
    }

    let metadata: Baseline = serde_json::from_reader(File::open(metadata_path)?)?;
    if metadata.schema_version != 1
        || metadata.sha256.len() != 64
        || !metadata
            .sha256
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        || metadata.revision.trim().is_empty()
        || metadata.recipe.trim().is_empty()
    {
        return Err(invalid("unsupported or invalid baseline manifest"));
    }

    let binary = directory.join(&metadata.sha256);
    if !fs::symlink_metadata(&binary)?.is_file() {
        return Err(invalid("baseline executable must be a regular file"));
    }
    if file_digest(&binary)? != metadata.sha256 {
        return Err(invalid("baseline executable digest mismatch"));
    }

    Ok(metadata)
}

/// `register` freezes a binary and its build identity.
///
/// @param: directory - new registration directory
/// @param: binary - executable to preserve
/// @param: revision - source revision
/// @param: recipe - reproducible build command
/// @return: verified registration or an artifact error
/// @side-effects: creates a new directory and writes the executable and manifest
pub fn register(
    directory: &Path,
    binary: &Path,
    revision: &str,
    recipe: &str,
) -> io::Result<Baseline> {
    if revision.trim().is_empty() || recipe.trim().is_empty() {
        return Err(invalid("source revision and build recipe are required"));
    }
    if !binary.is_file() {
        return Err(invalid("source executable is missing"));
    }

    let digest = file_digest(binary)?;
    let metadata = Baseline {
        schema_version: 1,
        sha256: digest.clone(),
        revision: revision.into(),
        recipe: recipe.into(),
    };

    // Atomic directory creation refuses both existing manifests and abandoned
    // registrations. A failed copy leaves an invalid artifact for inspection.
    fs::create_dir(directory)?;
    let destination = directory.join(&digest);
    let mut source = File::open(binary)?;
    let mut target = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&destination)?;
    io::copy(&mut source, &mut target)?;
    target.sync_all()?;
    fs::set_permissions(&destination, fs::metadata(binary)?.permissions())?;
    if file_digest(&destination)? != digest || file_digest(binary)? != digest {
        return Err(invalid("source changed during baseline registration"));
    }

    let mut manifest = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(directory.join("baseline.json"))?;
    manifest.write_all(&serde_json::to_vec_pretty(&metadata)?)?;
    manifest.write_all(b"\n")?;
    manifest.sync_all()?;
    verify(directory)
}

#[cfg(test)]
mod tests {
    use std::env;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::process;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    static NEXT: AtomicU64 = AtomicU64::new(0);

    struct Temporary(PathBuf);

    impl Temporary {
        fn new() -> Self {
            let path = env::temp_dir().join(format!(
                "kit-baseline-{}-{}",
                process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Temporary {
        /// @impl: Drop::drop
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn registers_immutable_identity_and_rejects_modified_or_missing_artifacts() {
        let temp = Temporary::new();
        let binary = temp.0.join("source");
        fs::write(&binary, b"engine-v1").unwrap();
        let directory = temp.0.join("v1");
        let metadata = register(&directory, &binary, "abc123", "cargo build --release").unwrap();
        assert_eq!(verify(&directory).unwrap().sha256, metadata.sha256);
        assert!(register(&directory, &binary, "abc123", "recipe").is_err());
        assert_eq!(
            fs::read(directory.join(&metadata.sha256)).unwrap(),
            b"engine-v1"
        );

        fs::write(directory.join(&metadata.sha256), b"tampered").unwrap();
        assert!(verify(&directory).is_err());
        fs::remove_file(directory.join(&metadata.sha256)).unwrap();
        assert!(verify(&directory).is_err());
    }

    #[test]
    fn rejects_unsupported_manifest_and_path_escape() {
        let temp = Temporary::new();
        for hash in ["../../escape", "A", ""] {
            fs::write(
                temp.0.join("baseline.json"),
                format!(r#"{{"schema_version":1,"sha256":"{hash}","revision":"x","recipe":"y"}}"#),
            )
            .unwrap();
            assert!(verify(&temp.0).is_err());
        }

        fs::write(
            temp.0.join("baseline.json"),
            r#"{"schema_version":2,"sha256":"","revision":"x","recipe":"y"}"#,
        )
        .unwrap();
        assert!(verify(&temp.0).is_err());
        assert!(register(&temp.0.join("bad"), &temp.0.join("missing"), "x", "recipe").is_err());
        assert!(!temp.0.join("bad").exists());
    }

    #[cfg(unix)]
    #[test]
    fn preserves_executable_permissions() {
        let temp = Temporary::new();
        let binary = temp.0.join("engine");
        fs::write(&binary, b"executable").unwrap();
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o755)).unwrap();
        let metadata = register(&temp.0.join("registered"), &binary, "commit", "recipe").unwrap();
        let mode = fs::metadata(temp.0.join("registered").join(metadata.sha256))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o755);
    }
}
