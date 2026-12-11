//! Status from local storage only; never claims to know the live server state.
use crate::notes_api::RemoteNote;
use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    LocalOnly,
    LocalChanges,
    MatchesSnapshot,
    ConflictSaved,
    RecoveryNeeded,
}
#[derive(Serialize)]
pub struct Status {
    kind: Kind,
    server: Option<String>,
    account: Option<String>,
}

fn read(db: &mut Connection, id: i64) -> Result<Status, String> {
    // One consistent database snapshot for flags, association and note contents.
    let tx = db
        .transaction()
        .map_err(|_| "Could not read sync status.".to_string())?;
    read_snapshot(&tx, id)?.ok_or_else(|| "Note not found.".into())
}

fn read_snapshot(tx: &Connection, id: i64) -> Result<Option<Status>, String> {
    let note: Option<(String, String, String, bool)> = tx
        .query_row(
            "SELECT title,content,category,favorite FROM notes WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()
        .map_err(|_| "Could not read note fields.".to_string())?;
    let Some((title, content, category, favorite)) = note else {
        return Ok(None);
    };
    let recovery: Option<(String, String)> = tx
        .query_row(
            "SELECT server,account FROM note_creation_attempts WHERE local_id=?1 AND completed=0",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(|_| "Could not check interrupted uploads.".to_string())?;
    if let Some((server, account)) = recovery {
        return Ok(Some(Status {
            kind: Kind::RecoveryNeeded,
            server: Some(server),
            account: Some(account),
        }));
    }
    let mapping:Option<(String,String,i64,String)>=tx.query_row("SELECT server,account,remote_id,original_snapshot FROM imported_notes WHERE local_id=?1",[id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).optional().map_err(|_| "Could not read the server association.".to_string())?;
    let Some((server, account, remote_id, snapshot)) = mapping else {
        return Ok(Some(Status {
            kind: Kind::LocalOnly,
            server: None,
            account: None,
        }));
    };
    let conflict:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM refresh_conflicts c LEFT JOIN conflict_resolutions r ON r.conflict_id=c.id WHERE c.local_id=?1 AND r.conflict_id IS NULL)",[id],|r|r.get(0)).map_err(|_| "Could not check saved conflicts.".to_string())?;
    let kind = if conflict {
        Kind::ConflictSaved
    } else {
        let baseline: RemoteNote = serde_json::from_str(&snapshot)
            .map_err(|_| "Invalid saved server snapshot.".to_string())?;
        if baseline.id != remote_id || remote_id <= 0 {
            return Err("Invalid saved server identity.".into());
        }
        if title == baseline.title
            && content == baseline.content
            && category == baseline.category
            && favorite == baseline.favorite
        {
            Kind::MatchesSnapshot
        } else {
            Kind::LocalChanges
        }
    };
    Ok(Some(Status {
        kind,
        server: Some(server),
        account: Some(account),
    }))
}

#[derive(Serialize)]
pub struct LocalChange {
    id: i64,
    // Unknown status must not silently hide a note that needs review.
    kind: Option<Kind>,
}

fn local_changes(
    db: &mut Connection,
    requested: Option<Vec<i64>>,
) -> Result<Vec<LocalChange>, String> {
    let tx = db
        .transaction()
        .map_err(|_| "Could not read local changes.")?;
    let ids: Vec<i64> = if let Some(mut requested) = requested {
        requested.sort_unstable();
        requested.dedup();
        requested
    } else {
        tx.prepare("SELECT id FROM notes ORDER BY id")
            .and_then(|mut s| s.query_map([], |r| r.get(0))?.collect())
            .map_err(|_| "Could not list local notes.")?
    };
    let mut result = Vec::new();
    for id in ids {
        let kind = match read_snapshot(&tx, id) {
            Ok(Some(status)) if status.kind != Kind::MatchesSnapshot => Some(status.kind),
            Ok(_) => continue,
            Err(_) => None,
        };
        result.push(LocalChange { id, kind });
    }
    Ok(result)
}

#[tauri::command]
pub async fn list_local_changes(ids: Option<Vec<i64>>) -> Result<Vec<LocalChange>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut db = crate::db::open_database().map_err(|_| "Could not open local storage.")?;
        local_changes(&mut db, ids)
    })
    .await
    .map_err(|_| "Could not check local changes.".to_string())?
}
#[tauri::command]
pub fn get_note_sync_status(id: i64) -> Result<Status, String> {
    let mut db =
        crate::db::open_database().map_err(|_| "Could not open local storage.".to_string())?;
    read(&mut db, id)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filter_includes_local_edits_and_unknowns_but_not_matching_or_trashed_notes() {
        let mut db = setup();
        assert!(local_changes(&mut db, None).unwrap().is_empty());
        db.execute(
            "INSERT INTO notes(title,content,modified_at) VALUES('new','text',1)",
            [],
        )
        .unwrap();
        let changes = local_changes(&mut db, None).unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].id, 2);
        assert_eq!(changes[0].kind, Some(Kind::LocalOnly));
        db.execute("UPDATE notes SET favorite=1 WHERE id=1", [])
            .unwrap();
        assert_eq!(
            local_changes(&mut db, None).unwrap()[0].kind,
            Some(Kind::LocalChanges)
        );
        db.execute("UPDATE imported_notes SET original_snapshot='broken'", [])
            .unwrap();
        assert_eq!(local_changes(&mut db, None).unwrap()[0].kind, None);
        db.execute_batch("INSERT INTO trashed_notes SELECT * FROM notes WHERE id=2; DELETE FROM notes WHERE id=2;").unwrap();
        assert_eq!(local_changes(&mut db, None).unwrap().len(), 1);
    }
    #[test]
    fn targeted_filter_ignores_unrequested_duplicate_and_trashed_ids() {
        let mut db = setup();
        db.execute_batch(
            "UPDATE notes SET content='edited' WHERE id=1;
             INSERT INTO notes(title,content,modified_at) VALUES('other','unrequested',1);
             INSERT INTO notes(title,content,modified_at) VALUES('trash','deleted',1);
             INSERT INTO trashed_notes SELECT * FROM notes WHERE id=3;
             DELETE FROM notes WHERE id=3;",
        )
        .unwrap();
        let changes = local_changes(&mut db, Some(vec![3, 1, 1, 999])).unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].id, 1);
        assert_eq!(changes[0].kind, Some(Kind::LocalChanges));
        assert_eq!(local_changes(&mut db, None).unwrap().len(), 2);
    }

    #[test]
    fn filter_includes_conflicts_and_interrupted_uploads() {
        let mut db = setup();
        db.execute("UPDATE notes SET content='local'", []).unwrap();
        let mut server = remote();
        server.content = "server".into();
        crate::refresh::store_refresh(&mut db, "https://cloud/", "jim", &[server]).unwrap();
        assert_eq!(
            local_changes(&mut db, None).unwrap()[0].kind,
            Some(Kind::ConflictSaved)
        );
        db.execute(
            "INSERT INTO notes(title,content,modified_at) VALUES('new','text',1)",
            [],
        )
        .unwrap();
        crate::create_remote::begin(&mut db, "https://cloud/", "jim", 2).unwrap();
        assert_eq!(
            local_changes(&mut db, None).unwrap()[1].kind,
            Some(Kind::RecoveryNeeded)
        );
    }
    fn remote() -> RemoteNote {
        RemoteNote {
            id: 7,
            title: "Note".into(),
            content: "text".into(),
            category: "Personal".into(),
            favorite: false,
            modified: 1,
            etag: Some("tag".into()),
            readonly: Some(false),
        }
    }
    fn setup() -> Connection {
        let mut db = Connection::open_in_memory().unwrap();
        crate::db::initialize_database(&db).unwrap();
        crate::import::store_batch(&mut db, "https://cloud/", "jim", &[remote()]).unwrap();
        db
    }
    #[test]
    fn matches_saved_snapshot_without_claiming_live_sync() {
        let mut db = setup();
        let status = read(&mut db, 1).unwrap();
        assert_eq!(status.kind, Kind::MatchesSnapshot);
        assert_eq!(status.server.as_deref(), Some("https://cloud/"));
        assert_eq!(status.account.as_deref(), Some("jim"));
        db.execute("UPDATE notes SET modified_at=999", []).unwrap();
        assert_eq!(read(&mut db, 1).unwrap().kind, Kind::MatchesSnapshot);
    }
    #[test]
    fn every_editable_field_affects_status() {
        for assignment in [
            "title='different'",
            "content='different'",
            "category='Work'",
            "favorite=1",
        ] {
            let mut db = setup();
            db.execute(&format!("UPDATE notes SET {assignment}"), [])
                .unwrap();
            assert_eq!(read(&mut db, 1).unwrap().kind, Kind::LocalChanges);
        }
    }
    #[test]
    fn local_only_and_interrupted_creation_have_distinct_statuses() {
        let mut db = setup();
        db.execute(
            "INSERT INTO notes(title,content,modified_at) VALUES ('local','text',1)",
            [],
        )
        .unwrap();
        assert_eq!(read(&mut db, 2).unwrap().kind, Kind::LocalOnly);
        crate::create_remote::begin(&mut db, "https://cloud/", "jim", 2).unwrap();
        assert_eq!(read(&mut db, 2).unwrap().kind, Kind::RecoveryNeeded);
    }
    #[test]
    fn conflict_wins_over_local_changes_but_resolved_history_does_not() {
        let mut db = setup();
        db.execute("UPDATE notes SET content='local'", []).unwrap();
        let mut server = remote();
        server.content = "server".into();
        crate::refresh::store_refresh(&mut db, "https://cloud/", "jim", &[server]).unwrap();
        assert_eq!(read(&mut db, 1).unwrap().kind, Kind::ConflictSaved);
        crate::resolution::apply(&mut db, 1, crate::resolution::Choice::KeepLocal).unwrap();
        assert_eq!(read(&mut db, 1).unwrap().kind, Kind::LocalChanges);
    }
    #[test]
    fn using_server_resolves_to_snapshot_status() {
        let mut db = setup();
        db.execute("UPDATE notes SET content='local'", []).unwrap();
        let mut server = remote();
        server.content = "server".into();
        crate::refresh::store_refresh(&mut db, "https://cloud/", "jim", &[server]).unwrap();
        crate::resolution::apply(&mut db, 1, crate::resolution::Choice::UseServer).unwrap();
        assert_eq!(read(&mut db, 1).unwrap().kind, Kind::MatchesSnapshot);
    }
    #[test]
    fn missing_or_corrupt_data_never_reports_synced() {
        let mut db = setup();
        assert!(read(&mut db, 999).is_err());
        db.execute("UPDATE imported_notes SET original_snapshot='invalid'", [])
            .unwrap();
        assert!(read(&mut db, 1).is_err());
    }
}
