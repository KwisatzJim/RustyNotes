//! Local-only Trash. Sync mappings remain intact while active notes are absent.
use crate::db::{self, Note};
use rusqlite::{Connection, Result, TransactionBehavior};

fn read_note(row: &rusqlite::Row<'_>) -> Result<Note> {
    Ok(Note {
        id: row.get(0)?,
        title: row.get(1)?,
        content: row.get(2)?,
        category: row.get(3)?,
        favorite: row.get(4)?,
        modified_at: row.get(5)?,
    })
}

pub(crate) fn move_note(connection: &mut Connection, id: i64) -> Result<()> {
    let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    db::require_writable(&tx, id)?;
    // Both changes commit together, or neither happens. Never replace a saved copy.
    let added = tx.execute("INSERT INTO trashed_notes SELECT id,title,content,category,favorite,modified_at FROM notes WHERE id=?1", [id])?;
    if added == 0 {
        // Retrying an already completed move is harmless.
        tx.query_row("SELECT id FROM trashed_notes WHERE id=?1", [id], |row| {
            row.get::<_, i64>(0)
        })?;
    } else {
        tx.execute("DELETE FROM notes WHERE id=?1", [id])?;
    }
    tx.commit()
}

fn restore(connection: &mut Connection, id: i64) -> Result<Note> {
    let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let note = tx.query_row(
        "SELECT id,title,content,category,favorite,modified_at FROM trashed_notes WHERE id=?1",
        [id],
        read_note,
    )?;
    tx.execute("INSERT INTO notes SELECT id,title,content,category,favorite,modified_at FROM trashed_notes WHERE id=?1", [id])?;
    tx.execute("DELETE FROM trashed_notes WHERE id=?1", [id])?;
    tx.commit()?;
    Ok(note)
}

pub(crate) fn deletion_baseline(
    id: i64,
    server: &str,
    account: &str,
) -> std::result::Result<crate::notes_api::RemoteNote, String> {
    let db = db::open_database().map_err(|_| "Could not open Trash.")?;
    let (remote_id, snapshot): (i64, String) = db
        .query_row(
            "SELECT i.remote_id,i.original_snapshot FROM trashed_notes t
         JOIN imported_notes i ON t.id=i.local_id WHERE t.id=?1 AND i.server=?2 AND i.account=?3",
            (id, server, account),
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .map_err(|_| "This trashed note is not linked to the active Nextcloud account.")?;
    let baseline: crate::notes_api::RemoteNote = serde_json::from_str(&snapshot)
        .map_err(|_| "Could not read the saved Nextcloud version.")?;
    if baseline.id != remote_id || remote_id <= 0 || baseline.readonly == Some(true) {
        return Err("This note is read-only or its saved Nextcloud link is invalid.".into());
    }
    let conflict: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM refresh_conflicts c LEFT JOIN conflict_resolutions r
         ON r.conflict_id=c.id WHERE c.local_id=?1 AND r.conflict_id IS NULL)",
            [id],
            |row| row.get(0),
        )
        .map_err(|_| "Could not check for conflicts.")?;
    if conflict {
        return Err(
            "Restore the note and resolve its saved conflict before syncing the deletion.".into(),
        );
    }
    Ok(baseline)
}

pub(crate) fn finish_deletion(
    id: i64,
    server: &str,
    account: &str,
    remote_id: i64,
) -> std::result::Result<(), String> {
    let db = db::open_database()
        .map_err(|_| "Nextcloud confirmed deletion, but local storage could not be opened.")?;
    db.execute(
        "DELETE FROM imported_notes WHERE local_id=?1 AND server=?2 AND account=?3 AND remote_id=?4",
        (id, server, account, remote_id),
    ).map_err(|_| "Nextcloud confirmed deletion, but the local link could not be cleared.")?;
    Ok(())
}

#[derive(serde::Serialize)]
pub struct TrashedNote {
    #[serde(flatten)]
    note: Note,
    linked: bool,
}

#[tauri::command]
pub fn list_trashed_notes() -> std::result::Result<Vec<TrashedNote>, String> {
    let connection = db::open_database().map_err(|e| e.to_string())?;
    let mut statement = connection.prepare("SELECT t.id,t.title,t.content,t.category,t.favorite,t.modified_at,i.local_id IS NOT NULL FROM trashed_notes t LEFT JOIN imported_notes i ON i.local_id=t.id ORDER BY t.modified_at DESC,t.id DESC").map_err(|e| e.to_string())?;
    let notes = statement
        .query_map([], |row| {
            Ok(TrashedNote {
                note: read_note(row)?,
                linked: row.get(6)?,
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>>>()
        .map_err(|e| e.to_string())?;
    Ok(notes)
}

#[tauri::command]
pub fn restore_note(id: i64) -> std::result::Result<db::ListedNote, String> {
    let mut connection = db::open_database().map_err(|e| e.to_string())?;
    let note = restore(&mut connection, id).map_err(|e| e.to_string())?;
    let read_only = db::is_read_only(&connection, id).map_err(|e| e.to_string())?;
    Ok(db::ListedNote { note, read_only })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn setup() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        db::initialize_database(&c).unwrap();
        c.execute(
            "INSERT INTO notes VALUES(1,'Title','# Text','Work',1,123)",
            [],
        )
        .unwrap();
        c.execute(
            "INSERT INTO imported_notes VALUES('server','account',42,1,'snapshot')",
            [],
        )
        .unwrap();
        c
    }
    fn count(c: &Connection, table: &str) -> i64 {
        c.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    }
    #[test]
    fn round_trip_preserves_fields_and_sync_mapping() {
        let mut c = setup();
        move_note(&mut c, 1).unwrap();
        move_note(&mut c, 1).unwrap();
        assert_eq!(count(&c, "notes"), 0);
        assert_eq!(count(&c, "imported_notes"), 1);
        let note = restore(&mut c, 1).unwrap();
        assert_eq!(
            (
                note.id,
                note.title.as_str(),
                note.content.as_str(),
                note.category.as_str(),
                note.favorite,
                note.modified_at
            ),
            (1, "Title", "# Text", "Work", true, 123)
        );
        assert_eq!(count(&c, "trashed_notes"), 0);
        assert!(restore(&mut c, 1).is_err());
        assert_eq!(count(&c, "notes"), 1);
    }
    #[test]
    fn failed_move_rolls_back_saved_copy() {
        let mut c = setup();
        c.execute_batch(
            "CREATE TRIGGER fail BEFORE DELETE ON notes BEGIN SELECT RAISE(ABORT,'test'); END;",
        )
        .unwrap();
        assert!(move_note(&mut c, 1).is_err());
        assert_eq!(count(&c, "notes"), 1);
        assert_eq!(count(&c, "trashed_notes"), 0);
    }
    #[test]
    fn failed_restore_keeps_trash_and_rolls_back_active_copy() {
        let mut c = setup();
        move_note(&mut c, 1).unwrap();
        c.execute_batch("CREATE TRIGGER fail BEFORE DELETE ON trashed_notes BEGIN SELECT RAISE(ABORT,'test'); END;").unwrap();
        assert!(restore(&mut c, 1).is_err());
        assert_eq!(count(&c, "notes"), 0);
        assert_eq!(count(&c, "trashed_notes"), 1);
    }
    #[test]
    fn new_notes_do_not_reuse_trashed_id() {
        let mut c = setup();
        move_note(&mut c, 1).unwrap();
        c.execute(
            "INSERT INTO notes(title,content,modified_at) VALUES('Other','Other',124)",
            [],
        )
        .unwrap();
        assert_ne!(c.last_insert_rowid(), 1);
        restore(&mut c, 1).unwrap();
        assert_eq!(count(&c, "notes"), 2);
    }
    #[test]
    fn trash_survives_reopen() {
        let file = tempfile::NamedTempFile::new().unwrap();
        {
            let mut c = Connection::open(file.path()).unwrap();
            db::initialize_database(&c).unwrap();
            c.execute(
                "INSERT INTO notes VALUES(1,'Title','Text','Personal',0,123)",
                [],
            )
            .unwrap();
            move_note(&mut c, 1).unwrap();
        }
        let mut c = Connection::open(file.path()).unwrap();
        db::initialize_database(&c).unwrap();
        assert_eq!(count(&c, "notes"), 0);
        assert_eq!(restore(&mut c, 1).unwrap().content, "Text");
    }
    #[test]
    fn refresh_skips_trash_then_uses_original_baseline_after_restore() {
        let mut c = Connection::open_in_memory().unwrap();
        db::initialize_database(&c).unwrap();
        let mut remote = crate::notes_api::RemoteNote {
            id: 42,
            title: "Title".into(),
            content: "base".into(),
            category: "Work".into(),
            favorite: false,
            modified: 123,
            etag: Some("tag".into()),
            readonly: Some(false),
        };
        crate::import::store_batch(&mut c, "server", "account", std::slice::from_ref(&remote))
            .unwrap();
        c.execute("UPDATE notes SET content='local edit' WHERE id=1", [])
            .unwrap();
        move_note(&mut c, 1).unwrap();
        remote.content = "server edit".into();
        assert_eq!(
            crate::import::store_batch(&mut c, "server", "account", std::slice::from_ref(&remote))
                .unwrap()
                .skipped,
            1
        );
        assert_eq!(
            crate::refresh::store_refresh(
                &mut c,
                "server",
                "account",
                std::slice::from_ref(&remote)
            )
            .unwrap()
            .locally_deleted,
            1
        );
        assert_eq!(count(&c, "notes"), 0);
        assert_eq!(restore(&mut c, 1).unwrap().content, "local edit");
        crate::refresh::store_refresh(&mut c, "server", "account", &[remote]).unwrap();
        assert_eq!(count(&c, "refresh_conflicts"), 1);
        let content: String = c
            .query_row("SELECT content FROM notes WHERE id=1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(content, "local edit");
    }
}
