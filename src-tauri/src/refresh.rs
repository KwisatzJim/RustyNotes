//! Three-way refresh that preserves local edits and identifies upload candidates.
use crate::{db::Note, notes_api::RemoteNote};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use serde::Serialize;
use std::collections::HashSet;

#[derive(Default, Serialize)]
pub struct RefreshSummary {
    pub added: usize,
    pub updated: usize,
    pub local_preserved: usize,
    pub conflicts: usize,
    pub unchanged: usize,
    pub locally_deleted: usize,
    pub server_missing: usize,
    pub server_trashed: usize,
    pub read_only_edits: usize,
    #[serde(skip)]
    pub(crate) upload_candidates: Vec<UploadCandidate>,
}

pub(crate) struct UploadCandidate {
    pub(crate) id: i64,
    pub(crate) title: String,
}

#[derive(Default, Serialize)]
pub struct SyncSummary {
    pub(crate) refresh: RefreshSummary,
    pub(crate) uploaded: usize,
    pub(crate) created: usize,
    pub(crate) uploads_deferred: usize,
    pub(crate) upload_issues: Vec<UploadIssue>,
}

#[derive(Serialize)]
pub(crate) struct UploadIssue {
    pub(crate) id: i64,
    pub(crate) title: String,
    pub(crate) message: String,
}

fn key(title: &str, content: &str, category: &str, favorite: bool) -> String {
    // A lossless comparison key, not a hash. Timestamps aren't edit evidence.
    serde_json::json!([title, content, category, favorite]).to_string()
}
fn remote_key(note: &RemoteNote) -> String {
    key(&note.title, &note.content, &note.category, note.favorite)
}

fn archive_conflicts(db: &Connection, local_id: i64) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO conflict_resolutions(conflict_id,action)
         SELECT id,'superseded' FROM refresh_conflicts WHERE local_id=?1
         ON CONFLICT(conflict_id) DO NOTHING",
        [local_id],
    )?;
    Ok(())
}

fn comparison_key(db: &Connection, local_id: i64, local_key: &str) -> rusqlite::Result<String> {
    let generation: i64 = db.query_row(
        "SELECT COALESCE(MAX(r.conflict_id),0) FROM conflict_resolutions r
         JOIN refresh_conflicts c ON c.id=r.conflict_id WHERE c.local_id=?1",
        [local_id],
        |r| r.get(0),
    )?;
    Ok(if generation == 0 {
        local_key.to_owned()
    } else {
        serde_json::json!([local_key, generation]).to_string()
    })
}

fn apply(
    connection: &mut Connection,
    server: &str,
    account: &str,
    notes: &[RemoteNote],
    sync_deletions: bool,
) -> Result<RefreshSummary, Box<dyn std::error::Error>> {
    let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS imported_notes (
        server TEXT NOT NULL, account TEXT NOT NULL, remote_id INTEGER NOT NULL,
        local_id INTEGER NOT NULL UNIQUE, original_snapshot TEXT NOT NULL,
        PRIMARY KEY(server, account, remote_id));",
    )?;
    let mut summary = RefreshSummary::default();
    let mut seen = HashSet::new();
    for remote in notes {
        if remote.id <= 0 || remote.modified < 0 || !seen.insert(remote.id) {
            return Err("Invalid remote batch".into());
        }
        let mapping: Option<(i64, String)> = tx.query_row(
            "SELECT local_id, original_snapshot FROM imported_notes WHERE server=?1 AND account=?2 AND remote_id=?3",
            (server, account, remote.id), |r| Ok((r.get(0)?, r.get(1)?)),
        ).optional()?;
        let Some((local_id, baseline)) = mapping else {
            let remote_snapshot = serde_json::to_string(remote)?;
            tx.execute("INSERT INTO notes (title, content, category, favorite, modified_at) VALUES (?1,?2,?3,?4,?5)",
                (&remote.title, &remote.content, &remote.category, remote.favorite, remote.modified))?;
            tx.execute("INSERT INTO imported_notes (server,account,remote_id,local_id,original_snapshot) VALUES (?1,?2,?3,?4,?5)",
                (server, account, remote.id, tx.last_insert_rowid(), remote_snapshot))?;
            summary.added += 1;
            continue;
        };
        let local: Option<Note> = tx
            .query_row(
                "SELECT id,title,content,category,favorite,modified_at FROM notes WHERE id=?1",
                [local_id],
                |r| {
                    Ok(Note {
                        id: r.get(0)?,
                        title: r.get(1)?,
                        content: r.get(2)?,
                        category: r.get(3)?,
                        favorite: r.get(4)?,
                        modified_at: r.get(5)?,
                    })
                },
            )
            .optional()?;
        let mut base: RemoteNote = serde_json::from_str(&baseline)?;
        if base.id != remote.id {
            return Err("Invalid baseline identity".into());
        }
        let readonly = remote.readonly.or(base.readonly);
        // Permissions can change even when local edits prevent advancing the common content.
        if base.readonly != readonly {
            base.readonly = readonly;
            tx.execute(
                "UPDATE imported_notes SET original_snapshot=?1 WHERE local_id=?2",
                (serde_json::to_string(&base)?, local_id),
            )?;
        }
        let Some(local) = local else {
            summary.locally_deleted += 1;
            continue;
        };
        let remote_snapshot = if remote.readonly == readonly {
            serde_json::to_string(remote)?
        } else {
            serde_json::to_string(&RemoteNote {
                readonly,
                ..remote.clone()
            })?
        };
        let local_key = key(
            &local.title,
            &local.content,
            &local.category,
            local.favorite,
        );
        let server_key = remote_key(remote);
        let base_key = remote_key(&base);
        if local_key == server_key {
            summary.unchanged += 1;
        } else if local_key == base_key {
            tx.execute("UPDATE notes SET title=?1,content=?2,category=?3,favorite=?4,modified_at=?5 WHERE id=?6",
                (&remote.title,&remote.content,&remote.category,remote.favorite,remote.modified,local_id))?;
            summary.updated += 1;
        } else if server_key == base_key {
            archive_conflicts(&tx, local_id)?;
            summary.local_preserved += 1;
            if readonly == Some(true) {
                summary.read_only_edits += 1;
            } else {
                summary.upload_candidates.push(UploadCandidate {
                    id: local_id,
                    title: local.title,
                });
            }
            continue;
        } else {
            let current: Option<(String, String)> = tx
                .query_row(
                    "SELECT c.local_key,c.server_key FROM refresh_conflicts c
                 LEFT JOIN conflict_resolutions r ON r.conflict_id=c.id
                 WHERE c.local_id=?1 AND r.conflict_id IS NULL ORDER BY c.id DESC LIMIT 1",
                    [local_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let key = comparison_key(&tx, local_id, &local_key)?;
            if current.as_ref() != Some(&(key, server_key.clone())) {
                archive_conflicts(&tx, local_id)?;
                let key = comparison_key(&tx, local_id, &local_key)?;
                tx.execute(
                    "INSERT INTO refresh_conflicts (local_id,base_snapshot,local_snapshot,server_snapshot,local_key,server_key)
                     VALUES (?1,?2,?3,?4,?5,?6)",
                    (local_id, &baseline, serde_json::to_string(&local)?, &remote_snapshot, key, server_key),
                )?;
            }
            summary.conflicts += 1;
            continue;
        }
        archive_conflicts(&tx, local_id)?;
        // Only advance the common baseline after adopting/converging versions.
        tx.execute(
            "UPDATE imported_notes SET original_snapshot=?1 WHERE local_id=?2",
            (&remote_snapshot, local_id),
        )?;
    }
    let missing = {
        let mut query = tx.prepare(
            "SELECT remote_id,local_id FROM imported_notes JOIN notes ON notes.id=imported_notes.local_id
             WHERE server=?1 AND account=?2",
        )?;
        let ids = query
            .query_map((server, account), |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        ids.into_iter().filter(|(id, _)| !seen.contains(id))
    };
    for (_, local_id) in missing {
        if sync_deletions && trash_missing_copy(&tx, local_id)? {
            summary.server_trashed += 1;
        } else {
            summary.server_missing += 1;
        }
    }
    tx.commit()?;
    Ok(summary)
}

fn trash_missing_copy(db: &Connection, id: i64) -> rusqlite::Result<bool> {
    let moved = db.execute(
        "INSERT INTO trashed_notes
         SELECT n.id,n.title,n.content,n.category,n.favorite,n.modified_at
         FROM notes n JOIN imported_notes i ON i.local_id=n.id
         WHERE n.id=?1 AND CASE WHEN json_valid(i.original_snapshot) THEN
             n.title=json_extract(i.original_snapshot,'$.title')
         AND n.content=json_extract(i.original_snapshot,'$.content')
         AND n.category=json_extract(i.original_snapshot,'$.category')
         AND n.favorite=json_extract(i.original_snapshot,'$.favorite')
         ELSE 0 END
         AND NOT EXISTS(SELECT 1 FROM refresh_conflicts c
             LEFT JOIN conflict_resolutions r ON r.conflict_id=c.id
             WHERE c.local_id=n.id AND r.conflict_id IS NULL)",
        [id],
    )?;
    if moved == 0 {
        return Ok(false);
    }
    db.execute("DELETE FROM notes WHERE id=?1", [id])?;
    db.execute("DELETE FROM imported_notes WHERE local_id=?1", [id])?;
    Ok(true)
}

pub(crate) fn store_sync(
    connection: &mut Connection,
    server: &str,
    account: &str,
    notes: &[RemoteNote],
) -> Result<RefreshSummary, String> {
    apply(connection, server, account, notes, true).map_err(|_| {
        "Could not safely apply changes from Nextcloud. No local sync changes were committed."
            .into()
    })
}

pub fn store_refresh(
    connection: &mut Connection,
    server: &str,
    account: &str,
    notes: &[RemoteNote],
) -> Result<RefreshSummary, String> {
    apply(connection, server, account, notes, false).map_err(|_| "Could not safely apply the refresh. No refresh changes were committed; please retry. Existing notes and conflicts were preserved.".into())
}

#[derive(Serialize)]
pub struct ConflictSummary {
    id: i64,
    local_id: i64,
    title: String,
    resolution: Option<String>,
}
#[derive(Serialize)]
pub struct ConflictDetail {
    local: Note,
    server: RemoteNote,
    resolution: Option<String>,
}

#[tauri::command]
pub fn list_refresh_conflicts() -> Result<Vec<ConflictSummary>, String> {
    let connection =
        crate::db::open_database().map_err(|_| "Could not open conflict storage.".to_string())?;
    let mut query = connection
        .prepare("SELECT c.id,c.local_id,c.local_snapshot,r.action FROM refresh_conflicts c LEFT JOIN conflict_resolutions r ON r.conflict_id=c.id ORDER BY c.id DESC")
        .map_err(|_| "Could not read saved conflicts.".to_string())?;
    let rows = query
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
            ))
        })
        .map_err(|_| "Could not list saved conflicts.".to_string())?;
    let mut result = Vec::new();
    for row in rows {
        let (id, local_id, snapshot, resolution) =
            row.map_err(|_| "Could not read a saved conflict.".to_string())?;
        let local: Note = serde_json::from_str(&snapshot)
            .map_err(|_| "Invalid conflict snapshot.".to_string())?;
        result.push(ConflictSummary {
            id,
            local_id,
            title: local.title,
            resolution,
        });
    }
    Ok(result)
}

#[tauri::command]
pub fn get_refresh_conflict(id: i64) -> Result<ConflictDetail, String> {
    let connection =
        crate::db::open_database().map_err(|_| "Could not open conflict storage.".to_string())?;
    let (local, server): (String, String) = connection
        .query_row(
            "SELECT local_snapshot,server_snapshot FROM refresh_conflicts WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|_| "Saved conflict not found.".to_string())?;
    Ok(ConflictDetail {
        local: serde_json::from_str(&local).map_err(|_| "Invalid local snapshot.".to_string())?,
        server: serde_json::from_str(&server)
            .map_err(|_| "Invalid server snapshot.".to_string())?,
        resolution: connection
            .query_row(
                "SELECT action FROM conflict_resolutions WHERE conflict_id=?1",
                [id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|_| "Could not read resolution history.".to_string())?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn remote(content: &str) -> RemoteNote {
        RemoteNote {
            id: 1,
            title: "Title".into(),
            content: content.into(),
            category: "Work".into(),
            favorite: false,
            modified: 10,
            etag: Some("etag".into()),
            readonly: Some(false),
        }
    }
    fn setup() -> Connection {
        let mut db = Connection::open_in_memory().unwrap();
        crate::db::initialize_database(&db).unwrap();
        crate::import::store_batch(&mut db, "https://cloud/", "jim", &[remote("base")]).unwrap();
        db
    }
    fn refresh(db: &mut Connection, content: &str) -> RefreshSummary {
        store_refresh(db, "https://cloud/", "jim", &[remote(content)]).unwrap()
    }
    fn content(db: &Connection) -> String {
        db.query_row("SELECT content FROM notes WHERE id=1", [], |r| r.get(0))
            .unwrap()
    }
    fn conflict_count(db: &Connection) -> i64 {
        db.query_row("SELECT COUNT(*) FROM refresh_conflicts", [], |r| r.get(0))
            .unwrap()
    }
    #[test]
    fn remote_only_change_updates_and_repeat_is_unchanged() {
        let mut db = setup();
        assert_eq!(refresh(&mut db, "server edit").updated, 1);
        assert_eq!(content(&db), "server edit");
        assert_eq!(refresh(&mut db, "server edit").unchanged, 1);
    }
    #[test]
    fn local_only_change_is_never_overwritten() {
        let mut db = setup();
        db.execute("UPDATE notes SET content='local edit'", [])
            .unwrap();
        assert_eq!(refresh(&mut db, "base").local_preserved, 1);
        assert_eq!(content(&db), "local edit");
        assert_eq!(conflict_count(&db), 0);
    }
    #[test]
    fn read_only_changes_are_saved_even_when_local_edits_exist() {
        let mut db = setup();
        db.execute("UPDATE notes SET content='local edit'", [])
            .unwrap();
        let mut incoming = remote("base");
        incoming.readonly = Some(true);
        let run = |db: &mut Connection, remote| {
            store_refresh(db, "https://cloud/", "jim", &[remote]).unwrap()
        };
        let result = run(&mut db, incoming.clone());
        assert_eq!(result.read_only_edits, 1);
        assert!(result.upload_candidates.is_empty());
        assert!(crate::db::is_read_only(&db, 1).unwrap());
        assert!(crate::trash::move_note(&mut db, 1).is_err());
        assert_eq!(content(&db), "local edit");

        incoming.readonly = None;
        assert!(run(&mut db, incoming.clone()).upload_candidates.is_empty());
        assert!(crate::db::is_read_only(&db, 1).unwrap());

        incoming.readonly = Some(false);
        assert_eq!(run(&mut db, incoming).upload_candidates.len(), 1);
        assert!(!crate::db::is_read_only(&db, 1).unwrap());
    }

    #[test]
    fn sync_candidates_include_only_linked_local_edits_with_an_unchanged_server_copy() {
        let mut db = setup();
        let note = |id, content| RemoteNote {
            id,
            ..remote(content)
        };
        crate::import::store_batch(
            &mut db,
            "https://cloud/",
            "jim",
            &[
                note(2, "base"),
                note(3, "base"),
                note(4, "base"),
                note(5, "base"),
            ],
        )
        .unwrap();
        db.execute_batch(
            "UPDATE notes SET content='local edit' WHERE id IN (1,3,4);
             DELETE FROM notes WHERE id=5;
             INSERT INTO notes(title,content,modified_at) VALUES ('Unlinked','local only',1);",
        )
        .unwrap();

        let summary = store_refresh(
            &mut db,
            "https://cloud/",
            "jim",
            &[
                note(1, "base"),
                note(2, "server edit"),
                note(3, "conflicting server edit"),
                note(5, "base"),
                note(6, "new server note"),
            ],
        )
        .unwrap();
        let candidates: Vec<_> = summary
            .upload_candidates
            .iter()
            .map(|note| note.id)
            .collect();
        assert_eq!(candidates, vec![1]);
        assert_eq!(
            (summary.added, summary.updated, summary.conflicts),
            (1, 1, 1)
        );
        assert_eq!((summary.server_missing, summary.locally_deleted), (1, 1));
        assert_eq!(content(&db), "local edit");
    }
    #[test]
    fn both_changed_preserves_both_and_repeat_does_not_duplicate_conflict() {
        let mut db = setup();
        db.execute("UPDATE notes SET content='local edit'", [])
            .unwrap();
        assert_eq!(refresh(&mut db, "server edit").conflicts, 1);
        assert_eq!(content(&db), "local edit");
        db.execute("UPDATE notes SET modified_at=999", []).unwrap();
        assert_eq!(refresh(&mut db, "server edit").conflicts, 1);
        assert_eq!(conflict_count(&db), 1);
        let (local, server, base): (String, String, String) = db
            .query_row(
                "SELECT local_snapshot,server_snapshot,base_snapshot FROM refresh_conflicts",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Note>(&local).unwrap().content,
            "local edit"
        );
        assert_eq!(
            serde_json::from_str::<RemoteNote>(&server).unwrap().content,
            "server edit"
        );
        assert_eq!(
            serde_json::from_str::<RemoteNote>(&base).unwrap().content,
            "base"
        );
        assert_eq!(refresh(&mut db, "another server version").conflicts, 1);
        assert_eq!(conflict_count(&db), 2);
    }
    #[test]
    fn converged_edits_advance_baseline_without_conflict() {
        let mut db = setup();
        db.execute("UPDATE notes SET content='same edit'", [])
            .unwrap();
        assert_eq!(refresh(&mut db, "same edit").unchanged, 1);
        assert_eq!(refresh(&mut db, "next server edit").updated, 1);
        assert_eq!(conflict_count(&db), 0);
    }
    #[test]
    fn timestamp_only_local_save_is_not_a_conflict() {
        let mut db = setup();
        db.execute("UPDATE notes SET modified_at=9999", []).unwrap();
        assert_eq!(refresh(&mut db, "remote").updated, 1);
    }
    #[test]
    fn categories_titles_and_favorites_are_part_of_comparison() {
        let mut db = setup();
        db.execute("UPDATE notes SET favorite=1,category='Personal'", [])
            .unwrap();
        assert_eq!(refresh(&mut db, "remote").conflicts, 1);
        let mut incoming = remote("base");
        incoming.title = "Renamed".into();
        assert_eq!(
            store_refresh(&mut db, "https://cloud/", "jim", &[incoming])
                .unwrap()
                .conflicts,
            1
        );
        assert_eq!(conflict_count(&db), 2);
    }
    #[test]
    fn sync_archives_only_unchanged_notes_missing_from_nextcloud() {
        let mut db = setup();
        let mut other = remote("base");
        other.id = 2;
        crate::import::store_batch(&mut db, "https://cloud/", "jim", &[other]).unwrap();
        db.execute("UPDATE notes SET content='unsent' WHERE id=2", [])
            .unwrap();
        let result = store_sync(&mut db, "https://cloud/", "jim", &[]).unwrap();
        assert_eq!((result.server_trashed, result.server_missing), (1, 1));
        assert_eq!(
            db.query_row("SELECT content FROM trashed_notes WHERE id=1", [], |r| {
                r.get::<_, String>(0)
            })
            .unwrap(),
            "base"
        );
        assert_eq!(
            db.query_row("SELECT content FROM notes WHERE id=2", [], |r| r
                .get::<_, String>(0))
                .unwrap(),
            "unsent"
        );
        assert_eq!(
            store_sync(&mut db, "https://cloud/", "jim", &[])
                .unwrap()
                .server_trashed,
            0
        );
    }

    #[test]
    fn local_and_server_deletions_are_preserved() {
        let mut db = setup();
        assert_eq!(
            store_refresh(&mut db, "https://cloud/", "jim", &[])
                .unwrap()
                .server_missing,
            1
        );
        assert_eq!(content(&db), "base");
        db.execute("DELETE FROM notes WHERE id=1", []).unwrap();
        assert_eq!(refresh(&mut db, "remote").locally_deleted, 1);
        assert_eq!(
            db.query_row("SELECT COUNT(*) FROM notes", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
    }
    #[test]
    fn other_accounts_and_local_only_notes_are_untouched() {
        let mut db = setup();
        assert_eq!(
            store_refresh(
                &mut db,
                "https://cloud/",
                "other",
                &[remote("other account")]
            )
            .unwrap()
            .added,
            1
        );
        assert_eq!(content(&db), "base");
        db.execute(
            "INSERT INTO notes(title,content,modified_at) VALUES ('local','mine',1)",
            [],
        )
        .unwrap();
        assert_eq!(refresh(&mut db, "base").unchanged, 1);
        assert_eq!(
            db.query_row("SELECT content FROM notes WHERE title='local'", [], |r| {
                r.get::<_, String>(0)
            })
            .unwrap(),
            "mine"
        );
    }
    #[test]
    fn mid_transaction_failure_rolls_back_remote_update_and_baseline() {
        let mut db = setup();
        db.execute_batch("CREATE TRIGGER fail_insert BEFORE INSERT ON notes BEGIN SELECT RAISE(ABORT,'test failure'); END;").unwrap();
        let mut new = remote("new");
        new.id = 2;
        assert!(store_refresh(&mut db, "https://cloud/", "jim", &[remote("remote"), new]).is_err());
        assert_eq!(content(&db), "base");
        let baseline: String = db
            .query_row(
                "SELECT original_snapshot FROM imported_notes WHERE local_id=1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            serde_json::from_str::<RemoteNote>(&baseline)
                .unwrap()
                .content,
            "base"
        );
    }
    #[test]
    fn malformed_baseline_aborts_without_changes() {
        let mut db = setup();
        db.execute("UPDATE imported_notes SET original_snapshot='invalid'", [])
            .unwrap();
        assert!(store_refresh(&mut db, "https://cloud/", "jim", &[remote("remote")]).is_err());
        assert_eq!(content(&db), "base");
    }
}
