//! Only operator-selected storage outside the checkout. The index is disposable.
use alchemi_core::fingerprint;
use alchemi_graph::{Facts, Files};
use anyhow::{Result, ensure};
use rusqlite::{Connection, OpenFlags, Transaction, params};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    time::Duration,
};

const PYTHON_DIGEST_TAG: &str = "py-load-v1:";

const SCHEMA: &str = "
    CREATE TABLE identity(root TEXT PRIMARY KEY, version INTEGER NOT NULL) STRICT;
    CREATE TABLE files(path TEXT PRIMARY KEY, digest TEXT NOT NULL, facts TEXT NOT NULL, checksum TEXT NOT NULL) STRICT;
    CREATE VIEW symbols AS SELECT files.path AS path, value AS site FROM files, json_each(facts,'$.symbols');
    CREATE VIEW imports AS SELECT files.path AS path, value AS site FROM files, json_each(facts,'$.imports');
    CREATE VIEW calls AS SELECT files.path AS path, value AS site FROM files, json_each(facts,'$.calls');
    CREATE VIEW routes AS SELECT files.path AS path, value AS site FROM files, json_each(facts,'$.routes');
";

fn connection(path: &Path) -> Result<Connection> {
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    db.busy_timeout(Duration::from_secs(3))?;
    db.execute_batch("PRAGMA trusted_schema = OFF; PRAGMA temp_store = MEMORY;")?;
    Ok(db)
}

pub fn open(root: &Path, cache: &Path) -> Result<Connection> {
    let dir = cache.canonicalize()?;
    ensure!(
        dir.is_dir() && !dir.starts_with(root),
        "choose an existing cache directory outside the project"
    );
    let id = alchemi_core::source_sha256(root.as_os_str().as_encoded_bytes());
    let path = dir.join(format!("alchemi-graph-v1-{id}.sqlite3"));
    if !path.try_exists()? {
        let temp = tempfile::NamedTempFile::new_in(&dir)?;
        let db = connection(temp.path())?;
        db.execute_batch(SCHEMA)?;
        db.execute("INSERT INTO identity VALUES (?1,1)", [&id])?;
        drop(db);
        // Another invocation may have initialized this project concurrently.
        if let Err(e) = temp.persist_noclobber(&path)
            && e.error.kind() != std::io::ErrorKind::AlreadyExists
        {
            return Err(e.error.into());
        }
    }
    let metadata = fs::symlink_metadata(&path)?;
    ensure!(metadata.is_file(), "index must be a regular file");
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ensure!(
            metadata.nlink() == 1 && metadata.mode() & 0o077 == 0,
            "index must be private and unlinked from other files"
        );
    }
    let db = connection(&path)?;
    let owner: (String, i64) = db.query_row("SELECT root,version FROM identity", [], |r| {
        Ok((r.get(0)?, r.get(1)?))
    })?;
    ensure!(
        owner == (id, 1),
        "index belongs to another project or version"
    );
    Ok(db)
}

#[derive(Default)]
pub struct Cache {
    pub files: Files,
    pub digests: BTreeMap<String, String>,
    checksums: BTreeMap<String, String>,
}

impl Cache {
    pub fn load(tx: &Transaction) -> Result<Self> {
        let mut data = Self::default();
        let mut query = tx.prepare("SELECT path,digest,facts,checksum FROM files")?;
        let mut rows = query.query([])?;
        let mut bytes = 0;
        while let Some(row) = rows.next()? {
            let path: String = row.get(0)?;
            let digest: String = row.get(1)?;
            let text: String = row.get(2)?;
            let checksum: String = row.get(3)?;
            bytes += text.len();
            ensure!(
                data.files.len() < 20_000 && bytes <= 128 * 1024 * 1024,
                "index exceeds size limit"
            );
            ensure!(
                fingerprint([path.as_str(), &digest, &text]) == checksum,
                "damaged index entry"
            );
            let facts: Facts = serde_json::from_str(&text)?;
            data.files.insert(path.clone(), facts);
            // New extractors must reparse legacy Python rows, even when the
            // source is identical. Keep the public snapshot content-only.
            if path.ends_with(".py") {
                if let Some(raw) = digest.strip_prefix(PYTHON_DIGEST_TAG) {
                    data.digests.insert(path.clone(), raw.to_owned());
                }
            } else {
                data.digests.insert(path.clone(), digest);
            }
            data.checksums.insert(path, checksum);
        }
        Ok(data)
    }

    pub fn save(&self, tx: &Transaction) -> Result<BTreeSet<String>> {
        let mut updated = BTreeSet::new();
        let mut update = tx.prepare(
            "INSERT OR REPLACE INTO files(path,digest,facts,checksum) VALUES (?1,?2,?3,?4)",
        )?;
        for path in self
            .checksums
            .keys()
            .filter(|p| !self.files.contains_key(*p))
        {
            tx.execute("DELETE FROM files WHERE path=?1", [path])?;
        }
        let mut bytes = 0;
        for (path, facts) in &self.files {
            let raw = &self.digests[path];
            let tagged;
            let digest = if path.ends_with(".py") {
                tagged = format!("{PYTHON_DIGEST_TAG}{raw}");
                &tagged
            } else {
                raw
            };
            let text = serde_json::to_string(facts)?;
            bytes += text.len();
            ensure!(bytes <= 128 * 1024 * 1024, "index exceeds size limit");
            let checksum = fingerprint([path.as_str(), digest, &text]);
            if self.checksums.get(path) != Some(&checksum) {
                update.execute(params![path, digest, text, checksum])?;
                updated.insert(path.clone());
            }
        }
        Ok(updated)
    }
}
