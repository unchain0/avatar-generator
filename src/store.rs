use crate::models::AvatarRecord;
use chrono::{DateTime, Utc};
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub avatars: usize,
    pub bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            avatars: crate::models::MAX_TOTAL_AVATARS,
            bytes: crate::models::MAX_TOTAL_BYTES,
        }
    }
}

pub struct Store {
    data_dir: PathBuf,
    index_path: PathBuf,
    limits: Limits,
    records: Mutex<HashMap<String, AvatarRecord>>,
    pending: Mutex<HashMap<String, usize>>,
}

fn is_valid_id(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok()
}

fn storage_full(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::StorageFull, message.to_string())
}

impl Store {
    pub fn new(data_dir: PathBuf) -> io::Result<Self> {
        Self::with_limits(data_dir, Limits::default())
    }

    pub fn with_limits(data_dir: PathBuf, limits: Limits) -> io::Result<Self> {
        std::fs::create_dir_all(&data_dir)?;
        let index_path = data_dir.join("index.json");
        let mut records = load_index(&index_path)?;
        let store = Self {
            data_dir,
            index_path,
            limits,
            records: Mutex::new(HashMap::new()),
            pending: Mutex::new(HashMap::new()),
        };
        store.reconcile_on_startup(&mut records)?;
        *store.lock() = records;
        Ok(store)
    }

    /// Repair crash windows left by interrupted saves: finish pending renames,
    /// drop index entries whose PNG never landed, and scrub orphan temps.
    fn reconcile_on_startup(&self, records: &mut HashMap<String, AvatarRecord>) -> io::Result<()> {
        let mut changed = false;
        let mut drop_ids = Vec::new();

        for id in records.keys().cloned().collect::<Vec<_>>() {
            let Some(final_path) = self.image_path(&id) else {
                drop_ids.push(id);
                continue;
            };
            if final_path.exists() {
                continue;
            }
            let temp_path = self.temp_image_path(&id);
            if temp_path.exists() {
                match std::fs::rename(&temp_path, &final_path) {
                    Ok(()) => {}
                    Err(_) => {
                        let _ = std::fs::remove_file(&temp_path);
                        drop_ids.push(id);
                        changed = true;
                    }
                }
            } else {
                drop_ids.push(id);
                changed = true;
            }
        }

        for id in drop_ids {
            records.remove(&id);
            changed = true;
        }

        // Orphan temps that are not claimed by any remaining record.
        if let Ok(entries) = std::fs::read_dir(&self.data_dir) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let Some(name) = name.to_str() else {
                    continue;
                };
                let Some(id) = name
                    .strip_prefix(".tmp_")
                    .and_then(|s| s.strip_suffix(".png"))
                else {
                    continue;
                };
                if records.contains_key(id) {
                    // Missing finals were repaired above, so any leftover temp
                    // for a kept record is junk.
                    let _ = std::fs::remove_file(entry.path());
                    continue;
                }
                let _ = std::fs::remove_file(entry.path());
            }
        }

        if changed {
            self.persist(records)?;
        }
        Ok(())
    }

    fn temp_image_path(&self, id: &str) -> PathBuf {
        self.data_dir.join(format!(".tmp_{id}.png"))
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn image_path(&self, id: &str) -> Option<PathBuf> {
        is_valid_id(id).then(|| self.data_dir.join(format!("{id}.png")))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, AvatarRecord>> {
        self.records.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn persist(&self, records: &HashMap<String, AvatarRecord>) -> io::Result<()> {
        let json = serde_json::to_vec_pretty(records).expect("stored records always serialize");
        let tmp = self.index_path.with_extension("json.tmp");
        std::fs::write(&tmp, json)?;
        std::fs::rename(&tmp, &self.index_path)?;
        Ok(())
    }

    pub fn save(&self, mut record: AvatarRecord, bytes: &[u8]) -> io::Result<()> {
        let path = self
            .image_path(&record.id)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid avatar id"))?;

        let temp_path = self.temp_image_path(&record.id);
        record.bytes = bytes.len() as u64;

        let mut guard = self.lock();
        let mut next = guard.clone();
        let is_new = !next.contains_key(&record.id);
        if is_new {
            let session_count = next
                .values()
                .filter(|r| r.session_id == record.session_id)
                .count();
            if session_count >= crate::models::MAX_SESSION_AVATARS {
                return Err(io::Error::other("session avatar cap exceeded"));
            }
        }
        let avatar_id = record.id.clone();
        next.insert(avatar_id.clone(), record);

        // The global ceilings are enforced on the same lock the insert takes,
        // so two concurrent requests cannot both squeeze past them.
        if next.len() > self.limits.avatars {
            return Err(storage_full("avatar count quota reached"));
        }
        let used_bytes: u64 = next.values().map(|record| record.bytes).sum();
        if used_bytes > self.limits.bytes {
            return Err(storage_full("avatar byte quota reached"));
        }

        std::fs::write(&temp_path, bytes)?;

        if self.persist(&next).is_err() {
            let _ = std::fs::remove_file(&temp_path);
            return Err(io::Error::other("index persist failed; PNG removed"));
        }

        match std::fs::rename(&temp_path, &path) {
            Ok(()) => {
                *guard = next;
                Ok(())
            }
            Err(_e) => {
                // Rename failed after index persisted — roll back the index
                // on disk and in memory so the gallery does not render a broken card.
                next.remove(&avatar_id);
                let _ = self.persist(&next);
                let _ = std::fs::remove_file(&temp_path);
                Err(io::Error::other(
                    "rename failed after index persist; index rolled back",
                ))
            }
        }
    }

    /// Refuse a batch before its upstream render when the count ceiling is
    /// already reached. Expired records do not count: reads ignore them.
    pub fn can_admit(&self, additional: usize) -> io::Result<()> {
        let now = Utc::now();
        let live = self
            .lock()
            .values()
            .filter(|record| record.expires_at > now)
            .count();
        if live + additional > self.limits.avatars {
            return Err(storage_full("avatar count quota reached"));
        }
        Ok(())
    }

    pub fn get(&self, id: &str) -> Option<AvatarRecord> {
        let now = Utc::now();
        self.lock()
            .get(id)
            .filter(|record| record.expires_at > now)
            .cloned()
    }

    /// Read an avatar the session owns. A different owner gets `None`, the
    /// same answer as a missing record, so callers cannot tell the id exists.
    pub fn read_owned_image(&self, id: &str, session_id: &str) -> io::Result<Option<Vec<u8>>> {
        let Some(record) = self.get(id) else {
            return Ok(None);
        };
        if record.session_id != session_id {
            return Ok(None);
        }
        // `get` above proves the id is valid, so the file name is safe.
        let path = self.data_dir.join(format!("{id}.png"));
        match std::fs::read(path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Removes the record and its files. Returns whether the record was
    /// deleted; an unusable id or a failed index write is reported as `false`.
    pub fn delete(&self, id: &str) -> bool {
        let Some(path) = self.image_path(id) else {
            return false;
        };

        let mut guard = self.lock();
        if !guard.contains_key(id) {
            return false;
        }

        let mut next = guard.clone();
        next.remove(id);

        if self.persist(&next).is_err() {
            return false;
        }

        // Index and memory stay aligned even if the file unlink fails; an
        // orphan PNG is preferred over resurrecting a deleted record later.
        *guard = next;
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(self.temp_image_path(id));

        true
    }

    pub fn list_session(&self, session_id: &str) -> Vec<AvatarRecord> {
        let now = Utc::now();
        let records = self.lock();
        let mut matched: Vec<AvatarRecord> = records
            .values()
            .filter(|r| r.session_id == session_id && r.expires_at > now)
            .cloned()
            .collect();
        matched.sort_by_key(|r| std::cmp::Reverse(r.created_at));
        matched
    }

    pub fn count_session(&self, session_id: &str) -> usize {
        let now = Utc::now();
        self.lock()
            .values()
            .filter(|r| r.session_id == session_id && r.expires_at > now)
            .count()
    }

    /// Atomically reserve capacity for a session. Returns Ok(()) if the session
    /// can accommodate `additional` more avatars, otherwise returns an error.
    /// The reservation is not persisted; it only ensures the check and the
    /// subsequent save happen atomically with respect to other reservations.
    pub fn reserve_capacity(&self, session_id: &str, additional: usize) -> io::Result<()> {
        let guard = self.lock();
        let mut pend = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        let now = Utc::now();
        let session_count = guard
            .values()
            .filter(|r| r.session_id == session_id && r.expires_at > now)
            .count();
        let reserved = pend.get(session_id).copied().unwrap_or(0);
        if session_count + reserved + additional > crate::models::MAX_SESSION_AVATARS {
            return Err(io::Error::other(
                "session would exceed the maximum avatar cap",
            ));
        }
        *pend.entry(session_id.to_string()).or_insert(0) += additional;
        Ok(())
    }

    pub fn release_reservation(&self, session_id: &str, count: usize) {
        let mut pend = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(v) = pend.get_mut(session_id) {
            *v = v.saturating_sub(count);
            if *v == 0 {
                pend.remove(session_id);
            }
        }
    }

    pub fn clear_session(&self, session_id: &str) -> io::Result<usize> {
        let mut guard = self.lock();
        let ids: Vec<String> = guard
            .values()
            .filter(|r| r.session_id == session_id)
            .map(|r| r.id.clone())
            .collect();

        if ids.is_empty() {
            return Ok(0);
        }

        let mut next = guard.clone();
        next.retain(|_, r| r.session_id != session_id);

        if self.persist(&next).is_err() {
            return Err(io::Error::other("index persist failed; no files deleted"));
        }

        // Commit memory as soon as the index is durable so a later PNG unlink
        // failure cannot resurrect a cleared session via a subsequent save.
        *guard = next;
        self.remove_image_files(&ids);
        Ok(ids.len())
    }

    pub fn cleanup_expired(&self, now: DateTime<Utc>) -> io::Result<usize> {
        let mut guard = self.lock();
        let expired: Vec<String> = guard
            .values()
            .filter(|r| r.expires_at <= now)
            .map(|r| r.id.clone())
            .collect();

        if expired.is_empty() {
            return Ok(0);
        }

        let mut next = guard.clone();
        next.retain(|_, r| r.expires_at > now);

        if self.persist(&next).is_err() {
            return Err(io::Error::other("index persist failed; no files deleted"));
        }

        *guard = next;
        self.remove_image_files(&expired);
        Ok(expired.len())
    }

    fn remove_image_files(&self, ids: &[String]) {
        for id in ids {
            let _ = std::fs::remove_file(self.data_dir.join(format!("{id}.png")));
            let _ = std::fs::remove_file(self.temp_image_path(id));
        }
    }
}

fn load_index(path: &Path) -> io::Result<HashMap<String, AvatarRecord>> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(HashMap::new()),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{Background, RoboSet};
    use tempfile::tempdir;

    const ID_A: &str = "11111111-1111-1111-1111-111111111111";
    const ID_B: &str = "22222222-2222-2222-2222-222222222222";
    const ID_C: &str = "33333333-3333-3333-3333-333333333333";

    fn record(id: &str, session: &str, expires_at: DateTime<Utc>) -> AvatarRecord {
        AvatarRecord {
            id: id.into(),
            seed: format!("seed-{id}"),
            options: crate::models::AvatarOptions {
                set: RoboSet::Set1,
                background: Background::Bg1,
                size: 200,
            },
            created_at: Utc::now(),
            expires_at,
            session_id: session.into(),
            bytes: 0,
        }
    }

    #[test]
    fn image_path_rejects_non_uuid_ids() {
        let dir = tempdir().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        assert!(store.image_path(ID_A).is_some());
        for bad in ["abc", "../../etc/passwd", "a/b", ""] {
            assert!(store.image_path(bad).is_none(), "accepted {bad:?}");
        }
    }

    #[test]
    fn save_then_read_roundtrips_bytes() {
        let dir = tempdir().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();

        store
            .save(
                record(ID_A, "s1", Utc::now() + chrono::Duration::days(1)),
                b"png-bytes",
            )
            .unwrap();

        assert_eq!(
            store.read_owned_image(ID_A, "s1").unwrap().unwrap(),
            b"png-bytes"
        );
        assert!(store.get(ID_A).is_some());
    }

    #[test]
    fn cleanup_removes_only_expired_records_and_files() {
        let dir = tempdir().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        let now = Utc::now();

        store
            .save(record(ID_A, "s1", now - chrono::Duration::hours(1)), b"old")
            .unwrap();
        store
            .save(
                record(ID_B, "s1", now + chrono::Duration::hours(1)),
                b"fresh",
            )
            .unwrap();

        let removed = store.cleanup_expired(now).unwrap();
        assert_eq!(removed, 1);
        assert!(store.get(ID_A).is_none());
        assert!(store.get(ID_B).is_some());
        assert!(!store.image_path(ID_A).unwrap().exists());
        assert!(store.image_path(ID_B).unwrap().exists());
    }

    #[test]
    fn clear_session_leaves_other_sessions_untouched() {
        let dir = tempdir().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        let future = Utc::now() + chrono::Duration::days(1);

        store
            .save(record(ID_A, "session-a", future), b"a1")
            .unwrap();
        store
            .save(record(ID_B, "session-a", future), b"a2")
            .unwrap();
        store
            .save(record(ID_C, "session-b", future), b"b1")
            .unwrap();

        assert_eq!(store.clear_session("session-a").unwrap(), 2);
        assert_eq!(store.list_session("session-a").len(), 0);
        assert_eq!(store.list_session("session-b").len(), 1);
    }

    #[test]
    fn index_survives_reopen() {
        let dir = tempdir().unwrap();
        let path = dir.path().to_path_buf();
        {
            let store = Store::new(path.clone()).unwrap();
            store
                .save(
                    record(ID_A, "s1", Utc::now() + chrono::Duration::days(1)),
                    b"x",
                )
                .unwrap();
        }

        let reopened = Store::new(path).unwrap();
        assert!(reopened.get(ID_A).is_some());
    }

    #[test]
    fn corrupt_index_fails_to_open() {
        let dir = tempdir().unwrap();
        std::fs::write(dir.path().join("index.json"), b"not json").unwrap();
        assert!(Store::new(dir.path().to_path_buf()).is_err());
    }

    #[test]
    fn delete_reports_missing_record() {
        let dir = tempdir().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        assert!(!store.delete(ID_A));
    }

    /// When persist() fails, clear_session must leave the in-memory index
    /// intact (guard unchanged) and not touch any PNG files. Otherwise a
    /// failed clear would empty the session in memory while the on-disk index
    /// and PNGs still reference them, permanently orphaning the avatars.
    #[test]
    fn clear_session_keeps_index_on_persist_failure() {
        let dir = tempdir().unwrap();
        let mut store = Store::new(dir.path().to_path_buf()).unwrap();
        let future = Utc::now() + chrono::Duration::days(1);

        store
            .save(record(ID_A, "session-a", future), b"a1")
            .unwrap();
        store
            .save(record(ID_B, "session-a", future), b"a2")
            .unwrap();

        store.index_path = dir.path().join("missing/index.json");

        let result = store.clear_session("session-a");
        assert!(
            result.is_err(),
            "clear_session must fail when persist fails"
        );

        // Guard must be unchanged: both records survive in memory and on disk.
        assert_eq!(store.list_session("session-a").len(), 2);
        assert!(store.get(ID_A).is_some());
        assert!(store.get(ID_B).is_some());
        assert!(store.image_path(ID_A).unwrap().exists());
        assert!(store.image_path(ID_B).unwrap().exists());
    }

    /// cleanup_expired must persist the proposed index BEFORE unlinking PNGs.
    /// If persistence fails, the expired record must remain in the index and
    /// its PNG must stay on disk (no broken-image state).
    #[test]
    fn cleanup_expired_keeps_index_on_persist_failure() {
        let dir = tempdir().unwrap();
        let mut store = Store::new(dir.path().to_path_buf()).unwrap();
        let now = Utc::now();

        store
            .save(record(ID_A, "s1", now - chrono::Duration::hours(1)), b"old")
            .unwrap();
        store
            .save(
                record(ID_B, "s1", now + chrono::Duration::hours(1)),
                b"fresh",
            )
            .unwrap();

        store.index_path = dir.path().join("missing/index.json");

        let result = store.cleanup_expired(now);
        assert!(
            result.is_err(),
            "cleanup_expired must fail when persist fails"
        );

        // The expired record must NOT be unlinked: still in the index and on
        // disk, even though reads now hide it.
        assert!(store.image_path(ID_A).unwrap().exists());
        let on_disk = load_index(&dir.path().join("index.json")).unwrap();
        assert!(on_disk.contains_key(ID_A));
        assert!(store.get(ID_B).is_some());
    }

    #[test]
    fn list_session_is_ordered_newest_first() {
        let dir = tempdir().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        let future = Utc::now() + chrono::Duration::days(1);

        let mut older = record(ID_A, "s", future);
        older.created_at = Utc::now() - chrono::Duration::minutes(5);
        let mut newer = record(ID_B, "s", future);
        newer.created_at = Utc::now();

        store.save(older, b"o").unwrap();
        store.save(newer, b"n").unwrap();

        let list = store.list_session("s");
        assert_eq!(list[0].id, ID_B);
        assert_eq!(list[1].id, ID_A);
        assert_eq!(store.count_session("s"), 2);
    }

    /// After the cleared index is durable, memory must match it even if a PNG
    /// unlink fails — otherwise a later save rewrites the stale map and
    /// resurrects a partial gallery.
    #[test]
    fn clear_session_commits_memory_before_file_unlink() {
        let dir = tempdir().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        let future = Utc::now() + chrono::Duration::days(1);

        store
            .save(record(ID_A, "session-a", future), b"a1")
            .unwrap();
        store
            .save(record(ID_B, "session-a", future), b"a2")
            .unwrap();

        // Replace PNGs with non-empty directories so unlink fails.
        for id in [ID_A, ID_B] {
            let path = store.image_path(id).unwrap();
            std::fs::remove_file(&path).unwrap();
            std::fs::create_dir(&path).unwrap();
            std::fs::write(path.join("keep"), b"x").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o555)).unwrap();
            }
        }

        let removed = store.clear_session("session-a").unwrap();
        assert_eq!(removed, 2);
        assert_eq!(store.list_session("session-a").len(), 0);

        store
            .save(record(ID_C, "session-b", future), b"b1")
            .unwrap();
        assert!(store.get(ID_A).is_none());
        assert!(store.get(ID_B).is_none());
        assert!(store.get(ID_C).is_some());

        let reopened = Store::new(dir.path().to_path_buf()).unwrap();
        assert!(reopened.get(ID_A).is_none());
        assert!(reopened.get(ID_B).is_none());
        assert!(reopened.get(ID_C).is_some());

        for id in [ID_A, ID_B] {
            let path = store.image_path(id).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755));
            }
            let _ = std::fs::remove_dir_all(&path);
        }
    }

    /// Crash between index persist and final PNG rename: on reopen the temp
    /// file is promoted so the gallery does not serve a broken card.
    #[test]
    fn startup_recovers_pending_temp_png() {
        let dir = tempdir().unwrap();
        let path = dir.path().to_path_buf();
        let future = Utc::now() + chrono::Duration::days(1);

        {
            let store = Store::new(path.clone()).unwrap();
            store.save(record(ID_A, "s1", future), b"png-a").unwrap();
        }

        let final_png = path.join(format!("{ID_A}.png"));
        let temp_png = path.join(format!(".tmp_{ID_A}.png"));
        std::fs::rename(&final_png, &temp_png).unwrap();
        assert!(!final_png.exists());
        assert!(temp_png.exists());

        let recovered = Store::new(path).unwrap();
        assert!(recovered.get(ID_A).is_some());
        assert_eq!(
            recovered.read_owned_image(ID_A, "s1").unwrap().unwrap(),
            b"png-a"
        );
        assert!(final_png.exists());
        assert!(!temp_png.exists());
    }

    /// Crash with index entry but neither final nor temp PNG drops the record.
    #[test]
    fn startup_drops_index_entry_without_png() {
        let dir = tempdir().unwrap();
        let path = dir.path().to_path_buf();
        let future = Utc::now() + chrono::Duration::days(1);

        {
            let store = Store::new(path.clone()).unwrap();
            store.save(record(ID_A, "s1", future), b"png-a").unwrap();
        }

        std::fs::remove_file(path.join(format!("{ID_A}.png"))).unwrap();

        let recovered = Store::new(path.clone()).unwrap();
        assert!(recovered.get(ID_A).is_none());

        std::fs::write(path.join(format!(".tmp_{ID_B}.png")), b"orphan").unwrap();
        let scrubbed = Store::new(path).unwrap();
        assert!(!scrubbed
            .data_dir()
            .join(format!(".tmp_{ID_B}.png"))
            .exists());
    }
}

#[cfg(test)]
mod extra_tests {
    use super::*;
    use chrono::{Duration, Utc};
    use std::os::unix::fs::PermissionsExt;

    fn chmod(path: &Path, mode: u32) {
        let mut permissions = std::fs::metadata(path).unwrap().permissions();
        permissions.set_mode(mode);
        std::fs::set_permissions(path, permissions).unwrap();
    }

    fn record(id: &str, session: &str) -> AvatarRecord {
        AvatarRecord {
            id: id.to_string(),
            seed: "seed".to_string(),
            options: crate::models::AvatarOptions {
                set: crate::models::RoboSet::Set1,
                background: crate::models::Background::None,
                size: 100,
            },
            created_at: Utc::now(),
            expires_at: Utc::now() + Duration::days(1),
            session_id: session.to_string(),
            bytes: 0,
        }
    }

    #[test]
    fn new_reports_an_unusable_data_directory() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("file");
        std::fs::write(&file, b"x").unwrap();
        assert!(Store::new(file).is_err());
    }

    #[test]
    fn startup_drops_records_with_unusable_ids_and_orphan_temps() {
        let dir = tempfile::tempdir().unwrap();
        let invalid = "not-a-uuid";
        std::fs::write(
            dir.path().join("index.json"),
            serde_json::to_vec(&serde_json::json!({
                invalid: record(invalid, "s")
            }))
            .unwrap(),
        )
        .unwrap();
        std::fs::write(dir.path().join(format!(".tmp_{invalid}.png")), b"x").unwrap();
        let orphan = uuid::Uuid::now_v7().to_string();
        std::fs::write(dir.path().join(format!(".tmp_{orphan}.png")), b"x").unwrap();

        let store = Store::new(dir.path().to_path_buf()).unwrap();
        assert!(store.list_session("s").is_empty());
        assert!(!dir.path().join(format!(".tmp_{orphan}.png")).exists());
    }

    #[test]
    fn startup_recovers_a_pending_rename_and_ignores_extra_temps() {
        let dir = tempfile::tempdir().unwrap();
        let id = uuid::Uuid::now_v7().to_string();
        std::fs::write(
            dir.path().join("index.json"),
            serde_json::to_vec(&serde_json::json!({ id.clone(): record(&id, "s") })).unwrap(),
        )
        .unwrap();
        std::fs::write(dir.path().join(format!(".tmp_{id}.png")), b"png").unwrap();

        let store = Store::new(dir.path().to_path_buf()).unwrap();
        assert_eq!(
            store.read_owned_image(&id, "s").unwrap(),
            Some(b"png".to_vec())
        );
        assert!(!dir.path().join(format!(".tmp_{id}.png")).exists());

        // A leftover temp next to a live final file is junk.
        std::fs::write(dir.path().join(format!(".tmp_{id}.png")), b"tmp").unwrap();
        let reopened = Store::new(dir.path().to_path_buf()).unwrap();
        assert_eq!(
            reopened.read_owned_image(&id, "s").unwrap(),
            Some(b"png".to_vec())
        );
        assert!(!dir.path().join(format!(".tmp_{id}.png")).exists());
    }

    #[test]
    fn startup_reports_a_failed_repair_rename() {
        let dir = tempfile::tempdir().unwrap();
        let id = uuid::Uuid::now_v7().to_string();
        std::fs::write(
            dir.path().join("index.json"),
            serde_json::to_vec(&serde_json::json!({ id.clone(): record(&id, "s") })).unwrap(),
        )
        .unwrap();
        std::fs::write(dir.path().join(format!(".tmp_{id}.png")), b"png").unwrap();
        chmod(dir.path(), 0o555);

        let result = Store::new(dir.path().to_path_buf());
        chmod(dir.path(), 0o755);
        assert!(result.is_err());
    }

    #[test]
    fn save_reports_unwritable_storage_and_capacity() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        chmod(dir.path(), 0o555);
        let id = uuid::Uuid::now_v7().to_string();
        assert!(store.save(record(&id, "s"), b"png").is_err());
        chmod(dir.path(), 0o755);

        for _ in 0..crate::models::MAX_SESSION_AVATARS {
            let id = uuid::Uuid::now_v7().to_string();
            store.save(record(&id, "full"), b"png").unwrap();
        }
        let extra = uuid::Uuid::now_v7().to_string();
        assert!(store.save(record(&extra, "full"), b"png").is_err());
    }

    #[test]
    fn save_reports_a_failed_index_persist() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        std::fs::create_dir(dir.path().join("index.json")).unwrap();
        let id = uuid::Uuid::now_v7().to_string();
        assert!(store.save(record(&id, "s"), b"png").is_err());
    }

    #[test]
    fn delete_ignores_unknown_and_unusable_ids() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        assert!(!store.delete("not-a-uuid"));
        let id = uuid::Uuid::now_v7().to_string();
        assert!(!store.delete(&id));
    }

    #[test]
    fn cleanup_without_expired_records_is_a_no_op() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        store
            .save(record(&uuid::Uuid::now_v7().to_string(), "s"), b"png")
            .unwrap();
        assert_eq!(store.cleanup_expired(Utc::now()).unwrap(), 0);
    }

    #[test]
    fn index_errors_are_reported_when_unreadable() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("index.json");
        std::fs::write(&path, b"{}").unwrap();
        chmod(&path, 0o000);
        let result = load_index(&path);
        chmod(&path, 0o644);
        assert!(result.is_err());
    }

    #[test]
    fn poisoned_storage_locks_are_recovered() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = store.records.lock().unwrap();
            panic!("poison records");
        }));
        assert!(store.list_session("s").is_empty());
    }

    #[test]
    fn release_reservation_survives_a_poisoned_pending_map() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        store.reserve_capacity("s", 1).unwrap();
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = store.pending.lock().unwrap();
            panic!("poison pending");
        }));
        store.release_reservation("s", 1);
        assert!(store.reserve_capacity("s", 1).is_ok());
    }
}

#[cfg(test)]
mod failure_tests {
    use super::*;
    use chrono::{Duration, Utc};
    use std::os::unix::fs::PermissionsExt;

    fn chmod(path: &Path, mode: u32) {
        let mut permissions = std::fs::metadata(path).unwrap().permissions();
        permissions.set_mode(mode);
        std::fs::set_permissions(path, permissions).unwrap();
    }

    fn record(id: &str, session: &str) -> AvatarRecord {
        AvatarRecord {
            id: id.to_string(),
            seed: "seed".to_string(),
            options: crate::models::AvatarOptions {
                set: crate::models::RoboSet::Set1,
                background: crate::models::Background::None,
                size: 100,
            },
            created_at: Utc::now(),
            expires_at: Utc::now() + Duration::days(1),
            session_id: session.to_string(),
            bytes: 0,
        }
    }

    #[test]
    fn startup_ignores_files_whose_names_are_not_utf8() {
        let dir = tempfile::tempdir().unwrap();
        {
            let store = Store::new(dir.path().to_path_buf()).unwrap();
            assert!(store.list_session("s").is_empty());
        }
        use std::os::unix::ffi::OsStrExt;
        let name = std::ffi::OsStr::from_bytes(b"\xff\xfe.png");
        std::fs::write(dir.path().join(name), b"x").unwrap();

        let store = Store::new(dir.path().to_path_buf()).unwrap();
        assert!(store.list_session("s").is_empty());
    }

    #[test]
    fn save_rejects_an_unusable_id() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        assert!(store.save(record("not-a-uuid", "s"), b"png").is_err());
    }

    #[test]
    fn save_rolls_back_when_the_final_rename_fails() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().to_path_buf()).unwrap();
        let id = uuid::Uuid::now_v7().to_string();
        store.save(record(&id, "s"), b"png").unwrap();

        std::fs::remove_file(dir.path().join(format!("{id}.png"))).unwrap();
        std::fs::create_dir(dir.path().join(format!("{id}.png"))).unwrap();

        assert!(store.save(record(&id, "s"), b"png").is_err());
        assert!(store.get(&id).is_some(), "the record stays after rollback");

        std::fs::remove_dir(dir.path().join(format!("{id}.png"))).unwrap();
    }

    #[test]
    fn startup_survives_a_data_directory_it_cannot_list() {
        let dir = tempfile::tempdir().unwrap();
        {
            let store = Store::new(dir.path().to_path_buf()).unwrap();
            store
                .save(record(&uuid::Uuid::now_v7().to_string(), "s"), b"png")
                .unwrap();
        }
        chmod(dir.path(), 0o111);

        let reopened = Store::new(dir.path().to_path_buf());
        chmod(dir.path(), 0o755);

        assert!(reopened.is_ok());
    }

    #[test]
    fn save_refuses_a_record_over_the_global_count_ceiling() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::with_limits(
            dir.path().to_path_buf(),
            Limits {
                avatars: 1,
                bytes: 1024,
            },
        )
        .unwrap();
        let first = uuid::Uuid::now_v7().to_string();
        let second = uuid::Uuid::now_v7().to_string();

        store.save(record(&first, "s"), b"a").unwrap();
        let error = store
            .save(record(&second, "s"), b"b")
            .expect_err("the ceiling is one avatar");

        assert_eq!(error.kind(), std::io::ErrorKind::StorageFull);
        assert!(error.to_string().contains("count quota"));
        assert!(store.get(&second).is_none());
    }
}
