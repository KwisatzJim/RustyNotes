// Learn more about Tauri commands at https://tauri.app/develop/calling-rust/

mod auth;
mod backup;
mod backup_preview;
mod browser;
mod commands;
mod create_remote;
mod db;
mod export;
mod import;
mod markdown_import;
mod notes_api;
mod recovery;
mod refresh;
mod resolution;
mod restore;
mod settings;
mod sync_status;
mod trash;
mod upload;

use std::sync::Mutex;
use tauri::{Emitter, Manager, RunEvent, State, WebviewWindow, WindowEvent};

const CLOSE_EVENT: &str = "rustynotes-close-request";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CloseIntent {
    Window,
    Application,
}

#[derive(Default)]
struct CloseGuard {
    armed: bool,
    pending: Option<CloseIntent>,
}

impl CloseGuard {
    fn request(&mut self, intent: CloseIntent) -> Option<bool> {
        if !self.armed {
            return None;
        }
        let notify = self.pending.is_none();
        if notify || intent == CloseIntent::Application {
            self.pending = Some(intent);
        }
        Some(notify)
    }
}

fn request_guarded_close(app: &tauri::AppHandle, intent: CloseIntent) -> bool {
    let guard = app.state::<Mutex<CloseGuard>>();
    let request = guard.lock().unwrap().request(intent);
    if request == Some(true) {
        if let Err(error) = app.emit_to("main", CLOSE_EVENT, ()) {
            eprintln!("Could not notify the main window of a close request: {error}");
            // Let the next native close request try to notify the editor again.
            guard.lock().unwrap().pending = None;
        }
    }
    request.is_some()
}

#[cfg(target_os = "macos")]
mod macos_close {
    use super::{request_guarded_close, CloseIntent};
    use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
    use objc2::{class, ffi, msg_send, sel};
    use std::sync::OnceLock;
    use tauri::{AppHandle, Manager};

    static APP: OnceLock<AppHandle> = OnceLock::new();
    // NSApplicationTerminateReply is an NSUInteger on macOS.
    const TERMINATE_CANCEL: usize = 0;
    const TERMINATE_NOW: usize = 1;
    type TerminateMethod = extern "C-unwind" fn(&AnyObject, Sel, &AnyObject) -> usize;

    extern "C-unwind" fn should_terminate(
        _delegate: &AnyObject,
        _selector: Sel,
        _application: &AnyObject,
    ) -> usize {
        // Keep Rust unwinding out of AppKit. Deny termination if the guard has failed.
        std::panic::catch_unwind(|| {
            if let Some(app) = APP.get() {
                if app.get_webview_window("main").is_some()
                    && request_guarded_close(app, CloseIntent::Application)
                {
                    return TERMINATE_CANCEL;
                }
            }
            TERMINATE_NOW
        })
        .unwrap_or(TERMINATE_CANCEL)
    }

    fn register(delegate_class: &AnyClass) -> Result<(), &'static str> {
        let selector = sel!(applicationShouldTerminate:);
        if delegate_class.instance_method(selector).is_some() {
            return Err("The current macOS delegate already handles termination.");
        }
        // The runtime stores a generic IMP. The encoding is NSUInteger (Q), self (@),
        // selector (:), and one NSApplication argument (@), matching TerminateMethod.
        let method = should_terminate as TerminateMethod;
        let implementation = unsafe { std::mem::transmute::<TerminateMethod, Imp>(method) };
        let added = unsafe {
            ffi::class_addMethod(
                std::ptr::from_ref(delegate_class).cast_mut(),
                selector,
                implementation,
                c"Q@:@".as_ptr(),
            )
        };
        if added.as_bool() {
            Ok(())
        } else {
            Err("Could not add the macOS termination callback.")
        }
    }

    pub fn install(app: &AppHandle) -> Result<(), &'static str> {
        // Builder::build has installed Tao's delegate. Its event loop owns that
        // same delegate instance for the lifetime of the application.
        let application: *mut AnyObject =
            unsafe { msg_send![class!(NSApplication), sharedApplication] };
        let delegate: *mut AnyObject = unsafe { msg_send![application, delegate] };
        let current = unsafe { delegate.as_ref() }.ok_or("No macOS application delegate.")?;
        register(current.class())?;
        APP.set(app.clone())
            .map_err(|_| "macOS close protection is already installed.")?;
        // Refresh AppKit's optional-selector bookkeeping before starting the event loop.
        let _: () =
            unsafe { msg_send![application, setDelegate: std::ptr::null_mut::<AnyObject>()] };
        let _: () = unsafe { msg_send![application, setDelegate: delegate] };
        Ok(())
    }

    pub fn installed() -> bool {
        APP.get().is_some()
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use objc2::{rc::Retained, runtime::ClassBuilder};

        #[test]
        fn appkit_selector_dispatches_with_the_expected_reply_type() {
            let delegate_class =
                ClassBuilder::new(c"RustyNotesCloseGuardFixture", class!(NSObject))
                    .unwrap()
                    .register();
            register(delegate_class).unwrap();
            assert!(register(delegate_class).is_err());
            let delegate: Retained<AnyObject> = unsafe { msg_send![delegate_class, new] };
            let reply: usize =
                unsafe { msg_send![&*delegate, applicationShouldTerminate: &*delegate] };
            assert_eq!(reply, TERMINATE_NOW);
        }
    }
}

#[tauri::command]
fn arm_close_guard(
    window: WebviewWindow,
    guard: State<'_, Mutex<CloseGuard>>,
) -> Result<bool, String> {
    if window.label() != "main" {
        return Err("Close protection is only available in the main window.".into());
    }
    #[cfg(target_os = "macos")]
    if !macos_close::installed() {
        return Err("Could not protect unsaved edits during macOS Quit.".into());
    }
    let mut guard = guard.lock().unwrap();
    guard.armed = true;
    Ok(guard.pending.is_some())
}

#[tauri::command]
fn finish_guarded_close(
    window: WebviewWindow,
    guard: State<'_, Mutex<CloseGuard>>,
    approved: bool,
) -> Result<(), String> {
    if window.label() != "main" {
        return Err("Close protection is only available in the main window.".into());
    }
    let mut state = guard.lock().unwrap();
    let intent = state.pending.take();
    if !approved {
        return Ok(());
    }
    let intent = intent.ok_or("No native close request is pending.")?;
    state.armed = false;
    drop(state);
    match intent {
        CloseIntent::Window => {
            if let Err(error) = window.destroy() {
                let mut state = guard.lock().unwrap();
                state.armed = true;
                state.pending = Some(intent);
                return Err(error.to_string());
            }
        }
        CloseIntent::Application => window.app_handle().exit(0),
    }
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        .manage(Mutex::new(CloseGuard::default()))
        .manage(auth::LoginState::default())
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main"
                    && request_guarded_close(window.app_handle(), CloseIntent::Window)
                {
                    api.prevent_close();
                }
            }
        })
        .manage(backup_preview::PreviewState::default())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            arm_close_guard,
            finish_guarded_close,
            commands::get_build_info,
            commands::get_notes,
            commands::create_note,
            commands::update_note,
            commands::delete_note,
            trash::list_trashed_notes,
            trash::restore_note,
            settings::get_server_url,
            settings::save_server_url,
            auth::begin_login,
            auth::poll_login,
            auth::cancel_login,
            auth::sign_out,
            auth::get_auto_sync,
            auth::set_auto_sync,
            auth::sync_trashed_deletion,
            settings::list_recent_servers,
            auth::get_login_status,
            notes_api::check_notes_connection,
            notes_api::import_server_notes,
            notes_api::refresh_server_notes,
            notes_api::sync_server_notes,
            refresh::list_refresh_conflicts,
            refresh::get_refresh_conflict,
            resolution::resolve_conflict,
            upload::upload_note,
            create_remote::is_local_only_note,
            create_remote::create_server_note,
            export::export_note,
            backup::backup_local_data,
            backup::open_local_data_folder,
            backup_preview::preview_local_backup,
            restore::restore_local_backup,
            markdown_import::import_markdown,
            recovery::list_creation_recoveries,
            recovery::get_creation_recovery,
            recovery::recover_creation,
            sync_status::get_note_sync_status,
            sync_status::list_local_changes,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application");
    #[cfg(target_os = "macos")]
    if let Err(error) = macos_close::install(app.handle()) {
        eprintln!("Could not install macOS close protection: {error}");
    }
    app.run(|app, event| {
        if let RunEvent::ExitRequested { api, .. } = event {
            if app.get_webview_window("main").is_some()
                && request_guarded_close(app, CloseIntent::Application)
            {
                api.prevent_exit();
            }
        }
    });
}

#[cfg(test)]
mod close_tests {
    use super::*;

    #[test]
    fn guard_only_intercepts_after_listener_is_ready_and_coalesces_requests() {
        let mut guard = CloseGuard::default();
        assert_eq!(guard.request(CloseIntent::Window), None);
        assert_eq!(guard.pending, None);
        guard.armed = true;
        assert_eq!(guard.request(CloseIntent::Window), Some(true));
        assert_eq!(guard.request(CloseIntent::Application), Some(false));
        assert_eq!(guard.request(CloseIntent::Window), Some(false));
        assert_eq!(guard.pending.take(), Some(CloseIntent::Application));
        assert_eq!(guard.request(CloseIntent::Window), Some(true));
    }
}
