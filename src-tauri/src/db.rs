use rusqlite::{Connection, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Note {
    pub id: i64,
    pub title: String,
    pub content: String,
    pub category: String,
    pub favorite: bool,
    pub modified_at: i64,
}

pub(crate) fn database_path() -> PathBuf {
    // macOS keeps the existing ~/Library/Application Support location.
    // Linux uses XDG_DATA_HOME, falling back to ~/.local/share.
    let data_dir = dirs::data_local_dir().expect("Could not determine application data directory");
    database_path_in(&data_dir)
}

fn database_path_in(data_dir: &std::path::Path) -> PathBuf {
    data_dir.join("RustyNotes").join("rustynotes.db")
}

pub fn open_database() -> Result<Connection> {
    let path = database_path();

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("Could not create RustyNotes application directory");
    }

    let connection = Connection::open(path)?;
    connection.busy_timeout(std::time::Duration::from_secs(5))?;

    initialize_database(&connection)?;

    Ok(connection)
}

pub(crate) fn initialize_database(connection: &Connection) -> Result<()> {
    connection.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS notes (
            id          INTEGER PRIMARY KEY AUTOINCREMENT,
            title       TEXT NOT NULL,
            content     TEXT NOT NULL,
            category    TEXT NOT NULL DEFAULT 'Personal',
            favorite    INTEGER NOT NULL DEFAULT 0,
            modified_at INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS refresh_conflicts (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            local_id INTEGER NOT NULL,
            base_snapshot TEXT NOT NULL,
            local_snapshot TEXT NOT NULL,
            server_snapshot TEXT NOT NULL,
            local_key TEXT NOT NULL,
            server_key TEXT NOT NULL,
            UNIQUE(local_id, local_key, server_key)
        );
        CREATE TABLE IF NOT EXISTS trashed_notes (
            id INTEGER PRIMARY KEY,
            title TEXT NOT NULL,
            content TEXT NOT NULL,
            category TEXT NOT NULL,
            favorite INTEGER NOT NULL,
            modified_at INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS conflict_resolutions (
            conflict_id INTEGER PRIMARY KEY,
            action TEXT NOT NULL,
            copy_id INTEGER
        );
        CREATE TABLE IF NOT EXISTS imported_notes (
            server TEXT NOT NULL,
            account TEXT NOT NULL,
            remote_id INTEGER NOT NULL,
            local_id INTEGER NOT NULL UNIQUE,
            original_snapshot TEXT NOT NULL,
            PRIMARY KEY (server, account, remote_id)
        );
        CREATE TABLE IF NOT EXISTS note_creation_attempts (
            local_id INTEGER PRIMARY KEY,
            server TEXT NOT NULL,
            account TEXT NOT NULL,
            local_snapshot TEXT NOT NULL,
            server_snapshot TEXT,
            completed INTEGER NOT NULL DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS creation_recoveries (
            local_id INTEGER PRIMARY KEY,
            copy_id INTEGER NOT NULL,
            review_snapshot TEXT NOT NULL
        );
        "#,
    )?;

    Ok(())
}

#[derive(Serialize)]
pub struct ListedNote {
    #[serde(flatten)]
    pub(crate) note: Note,
    pub(crate) read_only: bool,
}

const READ_ONLY: &str = "CASE WHEN json_valid(i.original_snapshot)
    THEN COALESCE(json_type(i.original_snapshot, '$.readonly') = 'true', 0) ELSE 0 END";

pub(crate) fn is_read_only(db: &Connection, id: i64) -> Result<bool> {
    db.query_row(
        &format!(
            "SELECT EXISTS(SELECT 1 FROM imported_notes i WHERE local_id=?1 AND ({READ_ONLY}))"
        ),
        [id],
        |row| row.get(0),
    )
}

pub fn get_notes() -> Result<Vec<ListedNote>> {
    let connection = open_database()?;
    let mut statement = connection.prepare(&format!(
        "SELECT n.id,n.title,n.content,n.category,n.favorite,n.modified_at,{READ_ONLY}
         FROM notes n LEFT JOIN imported_notes i ON i.local_id=n.id
         ORDER BY n.modified_at DESC"
    ))?;
    let notes = statement
        .query_map([], |row| {
            Ok(ListedNote {
                note: Note {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    content: row.get(2)?,
                    category: row.get(3)?,
                    favorite: row.get(4)?,
                    modified_at: row.get(5)?,
                },
                read_only: row.get(6)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(notes)
}

pub(crate) fn require_writable(db: &Connection, id: i64) -> Result<()> {
    if is_read_only(db, id)? {
        return Err(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_READONLY),
            Some("This note is read-only on Nextcloud.".into()),
        ));
    }
    Ok(())
}

pub fn create_note(title: &str, content: &str, category: &str) -> Result<Note> {
    let connection = open_database()?;

    let modified_at = chrono::Utc::now().timestamp();

    connection.execute(
        r#"
        INSERT INTO notes
            (title, content, category, favorite, modified_at)
        VALUES
            (?1, ?2, ?3, 0, ?4)
        "#,
        (title, content, category, modified_at),
    )?;

    let id = connection.last_insert_rowid();

    Ok(Note {
        id,
        title: title.to_string(),
        content: content.to_string(),
        category: category.to_string(),
        favorite: false,
        modified_at,
    })
}

pub fn update_note(note: Note, expected: Note) -> Result<Note> {
    update_note_in(&mut open_database()?, note, &expected)
}

fn update_note_in(connection: &mut Connection, mut note: Note, expected: &Note) -> Result<Note> {
    if note.id != expected.id {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    let tx = connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    require_writable(&tx, note.id)?;
    note.modified_at = chrono::Utc::now().timestamp();
    let updated = tx.execute(
        "UPDATE notes SET title=?1, content=?2, category=?3, favorite=?4, modified_at=?5
         WHERE id=?6 AND title=?7 AND content=?8 AND category=?9 AND favorite=?10",
        (
            &note.title,
            &note.content,
            &note.category,
            note.favorite,
            note.modified_at,
            note.id,
            &expected.title,
            &expected.content,
            &expected.category,
            expected.favorite,
        ),
    )?;
    if updated != 1 {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    tx.commit()?;
    Ok(note)
}

pub fn delete_note(id: i64) -> Result<()> {
    crate::trash::move_note(&mut open_database()?, id)
}

#[cfg(test)]
mod path_tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn linux_default_data_directory_keeps_database_under_app_folder() {
        assert_eq!(
            database_path_in(Path::new("/home/test/.local/share")),
            PathBuf::from("/home/test/.local/share/RustyNotes/rustynotes.db")
        );
    }

    fn trial_note(id: i64) -> Note {
        Note {
            id,
            title: "one".into(),
            content: "old".into(),
            category: "Personal".into(),
            favorite: false,
            modified_at: 0,
        }
    }

    #[test]
    fn editing_a_server_read_only_note_is_rejected() {
        let mut db = Connection::open_in_memory().unwrap();
        initialize_database(&db).unwrap();
        db.execute_batch(
            r#"INSERT INTO notes VALUES(1,'one','old','Personal',0,0);
               INSERT INTO imported_notes VALUES('server','account',7,1,'{"readonly":true}');"#,
        )
        .unwrap();
        let expected = trial_note(1);
        let edited = Note {
            content: "new".into(),
            ..expected.clone()
        };
        assert!(update_note_in(&mut db, edited, &expected).is_err());
        let content: String = db
            .query_row("SELECT content FROM notes WHERE id=1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(content, "old");
    }

    #[test]
    fn updating_missing_note_returns_an_error() {
        let mut connection = Connection::open_in_memory().unwrap();
        initialize_database(&connection).unwrap();
        assert!(matches!(
            update_note_in(&mut connection, trial_note(99), &trial_note(99)),
            Err(rusqlite::Error::QueryReturnedNoRows)
        ));
        assert_eq!(
            connection
                .query_row("SELECT count(*) FROM notes", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            0
        );
    }

    #[test]
    fn updating_existing_note_changes_exactly_that_row() {
        let mut connection = Connection::open_in_memory().unwrap();
        initialize_database(&connection).unwrap();
        connection.execute(
            "INSERT INTO notes(id,title,content,category,favorite,modified_at) VALUES(1,'one','old','Personal',0,0),(2,'two','keep','Work',0,0)",
            [],
        ).unwrap();
        let expected = trial_note(1);
        let changed = Note {
            title: "one changed".into(),
            content: "new".into(),
            category: "Work".into(),
            favorite: true,
            ..expected.clone()
        };
        let updated = update_note_in(&mut connection, changed, &expected).unwrap();
        assert!(matches!(
            update_note_in(&mut connection, expected.clone(), &expected),
            Err(rusqlite::Error::QueryReturnedNoRows)
        ));
        assert_eq!(
            (
                updated.id,
                updated.title.as_str(),
                updated.content.as_str(),
                updated.favorite
            ),
            (1, "one changed", "new", true)
        );
        assert_eq!(
            connection
                .query_row("SELECT content FROM notes WHERE id=2", [], |row| row
                    .get::<_, String>(0))
                .unwrap(),
            "keep"
        );
    }

    #[test]
    fn custom_data_directory_is_preserved_including_spaces() {
        assert_eq!(
            database_path_in(Path::new("/mnt/user data")),
            PathBuf::from("/mnt/user data/RustyNotes/rustynotes.db")
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn actual_macos_path_is_identical_to_original_location() {
        let original = dirs::home_dir()
            .unwrap()
            .join("Library")
            .join("Application Support")
            .join("RustyNotes")
            .join("rustynotes.db");
        assert_eq!(database_path(), original);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_uses_absolute_xdg_override_or_home_fallback() {
        let base = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .unwrap_or_else(|| dirs::home_dir().unwrap().join(".local/share"));
        assert_eq!(database_path(), base.join("RustyNotes/rustynotes.db"));
    }
}
