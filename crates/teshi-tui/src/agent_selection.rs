//! Last explicit backend choice, separate from conversation snapshots.

use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "backend", rename_all = "snake_case")]
pub(crate) enum Selection {
    Native,
    Acp { agent_id: String },
}

fn selection_path(root: &Path, directory: Option<&Path>) -> Result<PathBuf> {
    let Some(directory) = directory else {
        return Ok(root.join("last-selection.json"));
    };
    let identity = teshi_engine::ProjectIdentity::new(directory)?;
    let key = Sha256::digest(identity.root().as_os_str().as_encoded_bytes());
    Ok(root
        .join("directory-selections")
        .join(format!("{key:x}.json")))
}

pub(crate) fn load(root: &Path, directory: Option<&Path>) -> Result<Option<Selection>> {
    match std::fs::read(selection_path(root, directory)?) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub(crate) fn save(root: &Path, directory: Option<&Path>, selection: &Selection) -> Result<()> {
    teshi_engine::write_atomic(&selection_path(root, directory)?, selection)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_native_replaces_acp_and_missing_is_distinct() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(load(root.path(), None).unwrap(), None);
        let acp = Selection::Acp {
            agent_id: "alpha".into(),
        };
        save(root.path(), None, &acp).unwrap();
        assert_eq!(load(root.path(), None).unwrap(), Some(acp));
        save(root.path(), None, &Selection::Native).unwrap();
        assert_eq!(load(root.path(), None).unwrap(), Some(Selection::Native));
        std::fs::write(root.path().join("last-selection.json"), "invalid").unwrap();
        assert!(load(root.path(), None).is_err());
    }
}
