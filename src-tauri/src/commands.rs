use crate::db::{self, Note};
use tauri::command;

#[derive(serde::Serialize)]
pub struct BuildInfo {
    version: &'static str,
    operating_system: &'static str,
    architecture: &'static str,
    profile: &'static str,
}

#[command]
pub fn get_build_info() -> BuildInfo {
    BuildInfo {
        version: env!("CARGO_PKG_VERSION"),
        operating_system: std::env::consts::OS,
        architecture: std::env::consts::ARCH,
        profile: if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        },
    }
}

#[command]
pub fn get_notes() -> Result<Vec<db::ListedNote>, String> {
    db::get_notes().map_err(|error| error.to_string())
}

#[command]
pub fn create_note(title: String, content: String, category: String) -> Result<Note, String> {
    db::create_note(&title, &content, &category).map_err(|error| error.to_string())
}

#[command]
pub fn update_note(note: Note, expected: Note) -> Result<Note, String> {
    db::update_note(note, expected).map_err(|error| match error {
        rusqlite::Error::QueryReturnedNoRows => "This note changed in another RustyNotes window or was moved to Trash. Your edits are still in the editor. Copy them before reloading RustyNotes.".into(),
        rusqlite::Error::SqliteFailure(code, Some(message)) if code.code == rusqlite::ErrorCode::ReadOnly => format!("{message} Your edits are still in the editor. Copy them before refreshing."),
        _ => "Save failed. Your edits remain in the editor. Retry before closing.".into(),
    })
}

#[command]
pub fn delete_note(id: i64) -> Result<(), String> {
    db::delete_note(id).map_err(|error| error.to_string())
}
