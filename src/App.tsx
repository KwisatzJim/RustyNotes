import { matchesNoteFilter, noteFilterLabel, type NoteFilter } from "./noteFilters";
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useMemo, useRef, useState } from "react";
import "./App.css";
import { createSaveQueue } from "./saveQueue";
import { useNoteSaving } from "./useNoteSaving";
import { Settings } from "./Settings";
import { Conflicts } from "./Conflicts";
import { Upload } from "./Upload";
import { Refresh } from "./Refresh";
import { Sync } from "./Sync";
import { Export } from "./Export";
import { Backup } from "./Backup";
import { MarkdownPreview, PreviewBoundary } from "./MarkdownPreview";
import { localChangeIds, localChangeLabel } from "./localChanges";
import { useLocalChanges } from "./useLocalChanges";
import { ClosePendingEdits, useDesktopClose } from "./useDesktopClose";
import { oppositeTheme, saveTheme, THEME_KEY, type Theme } from "./theme";
import { ImportMarkdown } from "./ImportMarkdown";
import { Recovery } from "./Recovery";
import { NoteSyncStatus } from "./NoteSyncStatus";
import { Trash } from "./Trash";
import { About } from "./About";
import type { ConflictSummary, RefreshSummary, ResolutionChoice, SyncSummary } from "./syncTypes";
import { formatHeading, formatBulletedList, formatNumberedList, formatChecklist, applyPendingLink, type FormattingResult, insertMarkdownTable, storedTextOffset, editorTextOffset } from "./editorFormatting";

interface Note {
  id: number;
  title: string;
  content: string;
  category: string;
  favorite: boolean;
  modified_at: number;
  read_only?: boolean;
}

function App() {
  const [aboutOpen, setAboutOpen] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [theme, setTheme] = useState<Theme>(() => document.documentElement.dataset.theme === "dark" ? "dark" : "light");
  const [themeSaveFailed, setThemeSaveFailed] = useState(false);
  function toggleTheme() {
    const next = oppositeTheme(theme);
    document.documentElement.dataset.theme = next;
    setTheme(next);
    setThemeSaveFailed(!saveTheme(next, value => localStorage.setItem(THEME_KEY, value)));
  }
  const [backupOpen, setBackupOpen] = useState(false);
  const [refreshOpen, setRefreshOpen] = useState(false);
  const [autoSync, setAutoSync] = useState(false);
  const [autoSyncBusy, setAutoSyncBusy] = useState(false);
  const [autoSyncMessage, setAutoSyncMessage] = useState("");
  useEffect(() => {
    if (settingsOpen || backupOpen) return;
    let active = true;
    void invoke<boolean>("get_auto_sync")
      .then(enabled => { if (active) setAutoSync(enabled); })
      .catch(() => { if (active) setAutoSync(false); });
    return () => { active = false; };
  }, [settingsOpen, backupOpen]);
  const [syncOpen, setSyncOpen] = useState(false);
  const [conflictsOpen, setConflictsOpen] = useState(false);
  const [uploadTarget, setUploadTarget] = useState<{ id: number; title: string } | null>(null);
  const [exportTarget, setExportTarget] = useState<{ id: number; title: string } | null>(null);
  const [importMarkdownOpen, setImportMarkdownOpen] = useState(false);
  const [recoveryOpen, setRecoveryOpen] = useState(false);
  const [trashOpen, setTrashOpen] = useState(false);
  const [trashBusy, setTrashBusy] = useState(false);
  const trashLocked = useRef(false);
  const [trashError, setTrashError] = useState("");
  const [conflicts, setConflicts] = useState<ConflictSummary[]>([]);
  const unresolvedConflicts = conflicts.filter(conflict => conflict.resolution === null).length;
  const [reloadRequired, setReloadRequired] = useState(false);
  const enqueueSave = useMemo(() => createSaveQueue(), []);
  const [notes, setNotes] = useState<Note[]>([]);
  const [selectedNoteId, setSelectedNoteId] = useState<number | null>(null);
  const [search, setSearch] = useState("");
  const [selectedCategory, updateSelectedCategory] = useState<NoteFilter>({ kind: "all" });
  const [localChangesOnly, setLocalChangesOnly] = useState(false);
  const {
    changes, loading: changesLoading, error: changesError, invalidate: invalidateChanges,
  } = useLocalChanges(localChangesOnly, enqueueSave.whenIdle);
  const {
    saveNote, failedSaves, saveError, pendingSaves, rememberSavedNote,
    replaceSavedNotes: replaceNotes, retryFailedSaves,
  } = useNoteSaving(setNotes, enqueueSave, id => invalidateChanges([id]));
  const close = useDesktopClose(enqueueSave.whenIdle, () => failedSaves.current.size, retryFailedSaves);
  const editingPaused = !close.ready || close.phase !== "idle";

  function replaceSavedNotes(storedNotes: Note[]) {
    replaceNotes(storedNotes);
    invalidateChanges();
  }

  function setSelectedCategory(category: NoteFilter) {
    setLocalChangesOnly(false);
    updateSelectedCategory(category);
  }
  const changedIds = useMemo(() => localChangeIds(changes, failedSaves.current.keys()), [changes, saveError, pendingSaves]);
  const [deleteConfirmation, setDeleteConfirmation] = useState<number | null>(null);
  const [pendingLink, setPendingLink] = useState<{
    noteId: number;
    start: number;
    end: number;
    text: string;
    content: string;
    url: string;
  } | null>(null);

  const editorRef = useRef<HTMLTextAreaElement>(null);
  const [previewMode, setPreviewMode] = useState(false);
  const [livePreview, setLivePreview] = useState(false);
  const editorPosition = useRef<{ id: number; start: number; end: number; scroll: number } | null>(null);
  const focusEditor = useRef(false);
  function changeEditorMode(preview: boolean) {
    if (preview === previewMode) return;
    if (preview && selectedNoteId !== null && editorRef.current) {
      const editor = editorRef.current;
      editorPosition.current = { id: selectedNoteId, start: editor.selectionStart, end: editor.selectionEnd, scroll: editor.scrollTop };
      setPendingLink(null);
    }
    focusEditor.current = !preview;
    setPreviewMode(preview);
  }
  useEffect(() => {
    if (previewMode || !focusEditor.current || !editorRef.current) return;
    focusEditor.current = false;
    const editor = editorRef.current;
    editor.focus();
    const saved = editorPosition.current;
    if (saved?.id === selectedNoteId) {
      editor.setSelectionRange(saved.start, saved.end);
      editor.scrollTop = saved.scroll;
    }
  }, [previewMode, selectedNoteId]);

  useEffect(() => {
    setPendingLink(null);
    setDeleteConfirmation(null);
  }, [selectedNoteId]);

  useEffect(() => {
    loadNotes();
    void invoke<ConflictSummary[]>("list_refresh_conflicts").then(setConflicts).catch(() => undefined);
  }, []);

  useEffect(() => {
    function handleShortcut(event: KeyboardEvent) {
      if (!(event.metaKey || event.ctrlKey) || event.altKey || event.repeat) return;
      if (document.querySelector("dialog[open]") || autoSyncBusy || !close.ready || close.closing.current) return;
      const key = event.key.toLowerCase();
      if (key === "f") {
        event.preventDefault();
        document.querySelector<HTMLInputElement>(".search-box input")?.focus();
      } else if (key === "n" && !reloadRequired && !trashBusy) {
        event.preventDefault();
        void createNote();
      }
    }
    window.addEventListener("keydown", handleShortcut);
    return () => window.removeEventListener("keydown", handleShortcut);
  }, [reloadRequired, trashBusy, autoSyncBusy, close.ready]);

  async function loadNotes() {
    try {
      const storedNotes = await invoke<Note[]>("get_notes");
      replaceSavedNotes(storedNotes);

      if (storedNotes.length > 0) {
        setSelectedNoteId(storedNotes[0].id);
      }
    } catch (error) {
      console.error("Failed to load notes:", error);
    }
  }

  async function refreshImportedNotes() {
    const storedNotes = await invoke<Note[]>("get_notes");
    // Seed only new rows so this read cannot acknowledge someone else's edits.
    for (const note of storedNotes) {
      if (!notes.some(current => current.id === note.id)) rememberSavedNote(note);
    }
    setNotes((current) => {
      const existing = new Set(current.map((note) => note.id));
      return [...storedNotes.filter((note) => !existing.has(note.id)), ...current];
    });
    invalidateChanges();
    setSelectedNoteId((current) => current ?? storedNotes[0]?.id ?? null);
    setSearch("");
    setSelectedCategory({ kind: "all" });
  }

  function refreshFromServer() {
    return updateFromServer(() => invoke<RefreshSummary>("refresh_server_notes"));
  }

  function syncWithServer(includeNew: boolean, automatic = false) {
    return updateFromServer(() => invoke<SyncSummary>("sync_server_notes", { includeNew, automatic }), automatic);
  }

  const automaticSyncTick = useRef<() => void>(() => {});
  const automaticSyncRunning = useRef(false);
  automaticSyncTick.current = () => {
    const focused = document.activeElement;
    if (!close.ready || close.closing.current || automaticSyncRunning.current || pendingSaves || failedSaves.current.size || reloadRequired || trashBusy ||
        document.hidden || !navigator.onLine || document.querySelector("dialog[open]") ||
        focused?.matches("input, textarea, [contenteditable=true]")) return;
    automaticSyncRunning.current = true;
    setAutoSyncBusy(true);
    setAutoSyncMessage("Syncing with Nextcloud…");
    void syncWithServer(false, true).then(summary => {
      const issues = summary.upload_issues.length + summary.refresh.conflicts + summary.refresh.read_only_edits;
      setAutoSyncMessage(issues || summary.uploads_deferred
        ? "Automatic sync needs attention. Open Sync with Nextcloud or Saved conflicts to review."
        : "Automatic sync finished.");
    }).catch(() => {
      setAutoSyncMessage("Automatic sync could not finish. Open Sync with Nextcloud for details.");
    }).finally(() => {
      automaticSyncRunning.current = false;
      setAutoSyncBusy(false);
    });
  };
  useEffect(() => {
    if (!autoSync) return;
    let nextRun = Date.now() + 3000;
    const timer = window.setInterval(() => {
      if (Date.now() < nextRun) return;
      automaticSyncTick.current();
      if (automaticSyncRunning.current) nextRun = Date.now() + 180_000;
    }, 1000);
    return () => window.clearInterval(timer);
  }, [autoSync]);

  async function updateFromServer<T>(operation: () => Promise<T>, automatic = false): Promise<T> {
    return enqueueSave(async () => {
      if (failedSaves.current.size > 0 || reloadRequired) {
        throw "Close this dialog and retry failed saves or reload local notes before continuing.";
      }
      setPendingLink(null);
      try {
        const summary = await operation();
        const storedNotes = await invoke<Note[]>("get_notes");
        // The modal and save queue keep this replacement from racing with local edits.
        replaceSavedNotes(storedNotes);
        setSelectedNoteId(current => storedNotes.some(note => note.id === current) ? current : storedNotes[0]?.id ?? null);
        if (!automatic) {
          setSearch("");
          setSelectedCategory({ kind: "all" });
        }
        setConflicts(await invoke<ConflictSummary[]>("list_refresh_conflicts"));
        return summary;
      } catch (error) {
        // A transport error can obscure whether the database commit succeeded.
        // Reload before permitting edits, or fail closed to avoid stale saves.
        try { replaceSavedNotes(await invoke<Note[]>("get_notes")); }
        catch { setReloadRequired(true); }
        throw error;
      }
    });
  }

  async function resolveConflict(id: number, choice: ResolutionChoice): Promise<void> {
    return enqueueSave(async () => {
      if (failedSaves.current.size > 0 || reloadRequired) throw "Reload or retry failed local saves before resolving.";
      setPendingLink(null);
      try {
        await invoke("resolve_conflict", { id, choice });
        replaceSavedNotes(await invoke<Note[]>("get_notes"));
        setConflicts(await invoke<ConflictSummary[]>("list_refresh_conflicts"));
      } catch (error) {
        try { replaceSavedNotes(await invoke<Note[]>("get_notes")); }
        catch { setReloadRequired(true); }
        throw error;
      }
    });
  }

  async function recoverCreation(id: number, copyId: number, token: string): Promise<void> {
    return enqueueSave(async () => {
      if (failedSaves.current.size > 0 || reloadRequired) throw "Close Recovery and retry failed saves or reload before recovering.";
      await invoke("recover_creation", { id, copyId, token });
      replaceSavedNotes(await invoke<Note[]>("get_notes"));
    });
  }

  async function exportNote(id: number): Promise<string | null> {
    return enqueueSave(async () => {
      if (failedSaves.current.size > 0 || reloadRequired) throw "Close Export and retry failed saves or reload local notes before exporting.";
      // The modal prevents editing while pending saves finish and the native
      // dialog is open. Rust reads the saved note, not a stale React snapshot.
      return invoke<string | null>("export_note", { id });
    });
  }

  async function backupLocalData(): Promise<string | null> {
    return enqueueSave(async () => {
      if (failedSaves.current.size > 0 || reloadRequired) throw "Close Backup and retry failed saves or reload local notes before backing up.";
      return invoke<string | null>("backup_local_data");
    });
  }

  async function restoreLocalBackup(token: string): Promise<string> {
    return enqueueSave(async () => {
      if (failedSaves.current.size > 0 || reloadRequired) throw "Close Backup and retry failed saves or reload local notes before restoring.";
      setPendingLink(null);
      setDeleteConfirmation(null);
      async function reloadRestoredData() {
        const restored = await invoke<Note[]>("get_notes");
        const comparisons = await invoke<ConflictSummary[]>("list_refresh_conflicts");
        replaceSavedNotes(restored);
        setSelectedNoteId(restored[0]?.id ?? null);
        setConflicts(comparisons);
        setSearch(""); setSelectedCategory({ kind: "all" });
      }
      let safety: string | null = null;
      try {
        safety = await invoke<string>("restore_local_backup", { token, confirmed: true });
        await reloadRestoredData();
        return safety;
      } catch (error) {
        // IPC can fail after a committed restore. Never let stale editor state
        // overwrite the database, even when the operation reports an error.
        try { await reloadRestoredData(); } catch { setReloadRequired(true); }
        throw safety ? `Restore completed, but reloading the screen failed. Reload local notes before continuing. Safety backup: ${safety}` : error;
      }
    });
  }

  async function importMarkdown(): Promise<string | null> {
    return enqueueSave(async () => {
      if (failedSaves.current.size > 0 || reloadRequired) throw "Close Import and retry failed saves or reload before importing.";
      try {
        const note = await invoke<Note | null>("import_markdown");
        if (!note) return null;
        rememberSavedNote(note);
        invalidateChanges();
        setNotes((current) => [note, ...current.filter((item) => item.id !== note.id)]);
        setSearch("");
        setSelectedCategory({ kind: "all" });
        setSelectedNoteId(note.id);
        return note.title;
      } catch (error) {
        // An IPC failure can hide a successful insert. Reload, never retry it.
        try { replaceSavedNotes(await invoke<Note[]>("get_notes")); }
        catch { setReloadRequired(true); }
        throw error;
      }
    });
  }

  async function uploadNote(id: number, createNew: boolean): Promise<void> {
    return enqueueSave(async () => {
      if (failedSaves.current.size > 0 || reloadRequired) throw "Retry failed local saves or reload before uploading.";
      setPendingLink(null);
      try {
        await invoke(createNew ? "create_server_note" : "upload_note", { id });
        replaceSavedNotes(await invoke<Note[]>("get_notes"));
      } catch (error) {
        try { replaceSavedNotes(await invoke<Note[]>("get_notes")); }
        catch { setReloadRequired(true); }
        throw error;
      }
    });
  }

  const selectedNote = notes.find(
    (note) => note.id === selectedNoteId,
  );

  const categories = useMemo(() => {
    const values = notes
      .map((note) => note.category)
      .filter((category) => category.trim() !== "");

    return Array.from(new Set(values)).sort();
  }, [notes]);

  const filteredNotes = useMemo(() => {
    const query = search.toLowerCase();

    return notes.filter((note) => {
      const matchesSearch =
        note.title.toLowerCase().includes(query) ||
        note.content.toLowerCase().includes(query);

      const matchesCategory = localChangesOnly ? changedIds.has(note.id) :
        matchesNoteFilter(note, selectedCategory);

      return matchesSearch && matchesCategory;
    });
  }, [notes, search, selectedCategory, localChangesOnly, changedIds]);

  function formatSelection(prefix: string, suffix: string = prefix) {
    const textarea = editorRef.current;

    if (!textarea || !selectedNote) return;

    const start = storedTextOffset(selectedNote.content, textarea.selectionStart);
    const end = storedTextOffset(selectedNote.content, textarea.selectionEnd);

    const selectedText = selectedNote.content.slice(start, end);

    const newText =
      selectedText.length > 0
        ? prefix + selectedText + suffix
        : prefix + suffix;

    const updatedContent =
      selectedNote.content.slice(0, start) +
      newText +
      selectedNote.content.slice(end);

    updateNoteField("content", updatedContent);

    requestAnimationFrame(() => {
      textarea.focus();

      if (selectedText.length > 0) {
        textarea.setSelectionRange(
          editorTextOffset(updatedContent, start + prefix.length),
          editorTextOffset(updatedContent, start + prefix.length + selectedText.length),
        );
      } else {
        const cursorPosition = editorTextOffset(updatedContent, start + prefix.length);
        textarea.setSelectionRange(
          cursorPosition,
          cursorPosition,
        );
      }
    });
  }

  function formatLink() {
    const textarea = editorRef.current;

    if (!textarea || !selectedNote) return;

    const start = storedTextOffset(selectedNote.content, textarea.selectionStart);
    const end = storedTextOffset(selectedNote.content, textarea.selectionEnd);

    const selectedText = selectedNote.content.slice(start, end);

    if (selectedText.length === 0) return;

    setPendingLink({ noteId: selectedNote.id, start, end, text: selectedText, content: selectedNote.content, url: "" });
  }

  function applyLink() {
    const textarea = editorRef.current;

    if (!textarea || !selectedNote || !pendingLink) return;
    if (pendingLink.noteId !== selectedNote.id) return;

    const url = pendingLink.url.trim();

    if (!url) return;

    const updatedContent = applyPendingLink(selectedNote.content, pendingLink);
    if (updatedContent === null) { setPendingLink(null); return; }
    updateNoteField("content", updatedContent);

    setPendingLink(null);

    requestAnimationFrame(() => {
      textarea.focus();

      textarea.setSelectionRange(
        editorTextOffset(updatedContent, pendingLink.start + 1),
        editorTextOffset(updatedContent, pendingLink.start + 1 + pendingLink.text.length),
      );
    });
  }

  function applyFormatting(transform: (content: string, start: number, end: number) => FormattingResult | null) {
    const editor = editorRef.current;
    if (!editor || !selectedNote) return;
    const start = storedTextOffset(selectedNote.content, editor.selectionStart);
    const end = storedTextOffset(selectedNote.content, editor.selectionEnd);
    const result = transform(selectedNote.content, start, end);
    if (!result) return;
    updateNoteField("content", result.content);
    requestAnimationFrame(() => {
      editor.focus();
      editor.setSelectionRange(
        editorTextOffset(result.content, result.selectionStart),
        editorTextOffset(result.content, result.selectionEnd),
      );
    });
  }

  function updateNoteField(
    field: "title" | "content" | "category",
    value: string,
  ) {
    if (!close.ready || close.closing.current || automaticSyncRunning.current || !selectedNote || selectedNote.read_only) return;

    if (field === "content") setPendingLink(null);
    void saveNote({ ...selectedNote, [field]: value });

    setNotes((currentNotes) =>
      currentNotes.map((note) =>
        note.id === selectedNote.id
          ? { ...note, [field]: value }
          : note,
      ),
    );
  }

  function toggleFavorite() {
    if (!close.ready || close.closing.current || automaticSyncRunning.current || !selectedNote || selectedNote.read_only) return;

    const updatedFavorite = !selectedNote.favorite;

    setNotes((currentNotes) =>
      currentNotes.map((note) =>
        note.id === selectedNote.id
          ? { ...note, favorite: updatedFavorite }
          : note,
      ),
    );

    saveNote({
      ...selectedNote,
      favorite: updatedFavorite,
    });
  }

  async function saveCurrentNote() {
    if (!close.ready || close.closing.current || automaticSyncRunning.current || !selectedNote || selectedNote.read_only) return;
    await saveNote(selectedNote);
  }

  async function createNote() {
    if (!close.ready || close.closing.current || automaticSyncRunning.current) return;
    try {
      const newNote = await invoke<Note>("create_note", {
        title: "Untitled Note",
        content: "# Untitled Note\n\n",
        category: "Personal",
        favorite: false,
      });

      rememberSavedNote(newNote);
      invalidateChanges([newNote.id]);
      setNotes((currentNotes) => [newNote, ...currentNotes]);
      setSelectedNoteId(newNote.id);
      setPreviewMode(false);
      focusEditor.current = true;
      setSelectedCategory({ kind: "all" });
    } catch (error) {
      console.error("Failed to create note:", error);
    }
  }

  async function deleteNote() {
    if (!close.ready || close.closing.current || automaticSyncRunning.current || !selectedNote || selectedNote.read_only) return;
    if (deleteConfirmation !== selectedNote.id) return;
    if (trashLocked.current) return;
    trashLocked.current = true;
    setTrashBusy(true);
    setTrashError("");

    try {
      await enqueueSave(async () => {
        if (failedSaves.current.size > 0 || reloadRequired) throw "Save your changes successfully before moving a note to Trash.";
        await invoke("delete_note", { id: selectedNote.id });
      });

      const remainingNotes = notes.filter(
        (note) => note.id !== selectedNote.id,
      );

      setNotes((current) => current.filter((note) => note.id !== selectedNote.id));
      invalidateChanges([selectedNote.id]);
      setSelectedNoteId((current) => current === selectedNote.id
        ? remainingNotes[0]?.id ?? null : current);
      setDeleteConfirmation(null);
    } catch (error) {
      console.error("Failed to delete note:", error);
      setTrashError(typeof error === "string" ? error : "Could not move the note to Trash. Check Trash before trying again.");
    } finally {
      trashLocked.current = false;
      setTrashBusy(false);
    }
  }

  async function restoreNote(id: number) {
    await enqueueSave(async () => {
      if (failedSaves.current.size > 0 || reloadRequired) throw "Save your changes successfully before restoring a note.";
      const restored = await invoke<Note>("restore_note", { id });
      rememberSavedNote(restored);
      invalidateChanges([restored.id]);
      setNotes((current) => [restored, ...current.filter((note) => note.id !== id)]);
      setSelectedNoteId(id);
      setSelectedCategory({ kind: "all" });
      setSearch("");
      setTrashError("");
    });
  }

  function formatDate(timestamp: number) {
    if (!timestamp) return "";

    return new Date(timestamp * 1000).toLocaleDateString(
      undefined,
      {
        month: "short",
        day: "numeric",
        year: "numeric",
      },
    );
  }

  return (
    <div className="app">
      <header className="topbar" inert={editingPaused || trashBusy || autoSyncBusy}>
        <div className="topbar-row">
          <div className="brand">
            <div className="brand-mark">R</div>
            <span>RustyNotes</span>
          </div>

          <div className="topbar-actions" role="group" aria-label="Nextcloud synchronization">
            <button disabled={reloadRequired || syncOpen} onClick={() => setSyncOpen(true)}>Sync with Nextcloud…</button>
            <button disabled={reloadRequired || refreshOpen} title="Refresh from Nextcloud (download only)" onClick={() => setRefreshOpen(true)}>↻ Refresh</button>
            <button disabled={!selectedNote || selectedNote.read_only || reloadRequired} onClick={() => { if (selectedNote) setUploadTarget({ id: selectedNote.id, title: selectedNote.title }); }}>Upload selected note…</button>
            <button onClick={() => setConflictsOpen(true)}>Saved conflicts{unresolvedConflicts > 0 ? ` (${unresolvedConflicts})` : ""}</button>
            <button disabled={reloadRequired} onClick={() => setRecoveryOpen(true)}>Recover uploads…</button>
          </div>
        </div>
        <div className="topbar-row topbar-row-secondary">
          <div className="topbar-actions" role="group" aria-label="Import, export, and backup">
            <button disabled={reloadRequired} onClick={() => setBackupOpen(true)}>Back up local data…</button>
            <button disabled={reloadRequired} onClick={() => setImportMarkdownOpen(true)}>Import Markdown…</button>
            <button disabled={!selectedNote || reloadRequired} onClick={() => { if (selectedNote) setExportTarget({ id: selectedNote.id, title: selectedNote.title }); }}>Export Markdown…</button>
          </div>
          <div className="topbar-actions" role="group" aria-label="Application controls">
            <button className="theme-toggle" onClick={toggleTheme} title={`Switch to ${oppositeTheme(theme)} theme`} aria-label={`Switch to ${oppositeTheme(theme)} theme`}>
              <span aria-hidden="true">{theme === "dark" ? "☀" : "☾"}</span> {theme === "dark" ? "Light" : "Dark"}
            </button>
            {themeSaveFailed && <span role="status" className="theme-save-warning">Theme changed, but could not be saved for next launch.</span>}
            <button
              className="icon-button"
              title="Search (Ctrl/Cmd+F)"
              aria-keyshortcuts="Control+F Meta+F"
              onClick={() =>
                document
                  .querySelector<HTMLInputElement>(".search-box input")
                  ?.focus()
              }
            >
              ⌕
            </button>

            <button className="icon-button" title="About RustyNotes" aria-label="About RustyNotes" onClick={() => setAboutOpen(true)}>
              ⓘ
            </button>
            <button className="icon-button" title="Settings" disabled={reloadRequired} onClick={() => setSettingsOpen(true)}>
              ⚙
            </button>
          </div>
        </div>
      </header>
      {aboutOpen && <About onClose={() => setAboutOpen(false)} />}
      {settingsOpen && <Settings onClose={() => setSettingsOpen(false)} onImported={refreshImportedNotes} onRefresh={refreshFromServer} autoSync={autoSync} onAutoSync={setAutoSync} />}
      {refreshOpen && <Refresh onClose={() => setRefreshOpen(false)} onRefresh={refreshFromServer} />}
      {syncOpen && <Sync onClose={() => setSyncOpen(false)} onSync={syncWithServer} />}
      {exportTarget && <Export title={exportTarget.title} onClose={() => setExportTarget(null)} onExport={() => exportNote(exportTarget.id)} />}
      {backupOpen && <Backup onClose={() => setBackupOpen(false)} onBackup={backupLocalData} onRestore={restoreLocalBackup} />}
      {importMarkdownOpen && <ImportMarkdown onClose={() => setImportMarkdownOpen(false)} onImport={importMarkdown} />}
      {conflictsOpen && <Conflicts onClose={() => setConflictsOpen(false)} onResolve={resolveConflict} />}
      {recoveryOpen && <Recovery onClose={() => setRecoveryOpen(false)} onRecover={recoverCreation} />}
      {trashOpen && <Trash onClose={() => setTrashOpen(false)} onRestore={restoreNote} />}
      {uploadTarget && <Upload id={uploadTarget.id} title={uploadTarget.title} onClose={() => setUploadTarget(null)} onUpload={(createNew) => uploadNote(uploadTarget.id, createNew)} />}
      {reloadRequired && <div role="alert">Local notes could not be reloaded. Editing is paused to protect your notes. <button onClick={() => window.location.reload()}>Reload local notes</button></div>}

      {close.setupFailed && <p role="alert">RustyNotes could not protect unsaved edits during closing. Restart the app to edit notes.</p>}
      {close.phase !== "idle" && <ClosePendingEdits phase={close.phase} error={close.closeError}
        count={failedSaves.current.size} onKeepOpen={close.keepOpen} onRetry={close.retry} onDiscard={close.discard} />}

      {autoSync && autoSyncMessage && <div className="sync-status" role="status">{autoSyncMessage}</div>}
      {trashError && <p role="alert">{trashError}</p>}
      <div className="workspace" inert={editingPaused || reloadRequired || trashBusy || autoSyncBusy}>
        <aside className="sidebar">
          <button
            className="new-note-button"
            title="New Note (Ctrl/Cmd+N)"
            aria-keyshortcuts="Control+N Meta+N"
            onClick={createNote}
          >
            <span>＋</span>
            New Note
          </button>

          <nav className="navigation">
            <button className="nav-item" onClick={() => setTrashOpen(true)}>🗑 Local Trash</button>
            <button
              className={`nav-item ${
                !localChangesOnly && selectedCategory.kind === "all" ? "active" : ""
              }`}
              onClick={() => setSelectedCategory({ kind: "all" })}
            >
              <span>▤</span>
              All Notes
              <span className="nav-count">{notes.length}</span>
            </button>

            <button
              className={`nav-item ${
                !localChangesOnly && selectedCategory.kind === "favorites" ? "active" : ""
              }`}
              onClick={() => setSelectedCategory({ kind: "favorites" })}
            >
              <span>★</span>
              Favorites
              <span className="nav-count">
                {notes.filter((note) => note.favorite).length}
              </span>
            </button>
            <button className={`nav-item ${localChangesOnly ? "active" : ""}`} onClick={() => { setLocalChangesOnly(true); setSearch(""); }} title="Local-only notes, local edits, conflicts, and upload-recovery or unknown status. No server requests.">
              <span>↥</span>Local changes
              {localChangesOnly && <span className="nav-count">{changesLoading ? "…" : changesError ? "?" : notes.filter(note => changedIds.has(note.id)).length}</span>}
            </button>
          </nav>

          <div className="sidebar-section">
            <div className="section-title">Categories</div>

            {categories.map((category) => (
              <button
                key={category}
                className={`nav-item ${
                  !localChangesOnly && (selectedCategory.kind === "category" && selectedCategory.name === category) ? "active" : ""
                }`}
                onClick={() => setSelectedCategory({ kind: "category", name: category })}
              >
                <span className="category-dot" />
                {category}
              </button>
            ))}
          </div>

          <div className="sidebar-footer">
            <div className="sync-status">
              <span className="status-dot" />
              <div>
                <strong>Local</strong>
                <small>Offline ready</small>
              </div>
            </div>
          </div>
        </aside>

        <section className="note-list">
          <div className="note-list-header">
            <div>
              <h1>{localChangesOnly ? "Local changes" : noteFilterLabel(selectedCategory)}</h1>
              <span>{localChangesOnly && changesLoading ? "Checking local changes…" : `${filteredNotes.length} notes`}</span>
            </div>
          </div>

          {localChangesOnly && <div className="local-changes-help">
            <p>Local notes, unsent edits, and sync issues needing review.</p>
            {saveError && <p role="status">Some edits need to be saved before upload.</p>}
            {changesError && <p role="alert">Could not update this list. It may be incomplete. <button onClick={() => invalidateChanges()}>Retry</button></p>}
            {!changesLoading && !changesError && filteredNotes.length === 0 && <p role="status">{search ? "No local changes match this search." : "No local changes or sync issues found in saved local data. This is not a live server check."}</p>}
          </div>}
          <div className="search-box">
            <span>⌕</span>

            <input
              type="text"
              placeholder="Search notes..."
              value={search}
              onChange={(event) =>
                setSearch(event.target.value)
              }
            />

            {search && (
              <button
                onClick={() => setSearch("")}
                className="clear-search"
              >
                ×
              </button>
            )}
          </div>

          <div className="notes">
            {filteredNotes.map((note) => (
              <button
                key={note.id}
                className={`note-item ${
                  selectedNoteId === note.id ? "selected" : ""
                }`}
                onClick={() => setSelectedNoteId(note.id)}
              >
                <div className="note-item-title">
                  {note.favorite && (
                    <span className="favorite-star">★</span>
                  )}

                  {note.title || "Untitled Note"}
                </div>

                <div className="note-item-preview">
                  {note.content
                    .replace(/^#+\s*/gm, "")
                    .replace(/\*\*/g, "")
                    .replace(/\*/g, "")
                    .replace(/`/g, "")
                    .slice(0, 90)}
                </div>

                <div className="note-item-meta">
                  <span>{note.category}</span>
                  <span>{formatDate(note.modified_at)}</span>
                </div>
                {localChangesOnly && <div className="note-change-reason">{failedSaves.current.has(note.id) ? "Local save needs retry" : changesLoading ? "Checking status…" : localChangeLabel(changes.find(change => change.id === note.id)?.kind)}</div>}
              </button>
            ))}
          </div>
        </section>

        <main className="editor">
          {selectedNote ? (
            <>
              <div className="editor-header">
                <div className="editor-title">
                  <input
                    value={selectedNote.title}
                    readOnly={selectedNote.read_only}
                    onChange={(event) =>
                      updateNoteField(
                        "title",
                        event.target.value,
                      )
                    }
                  />

                  <input
                    className="category-input"
                    value={selectedNote.category}
                    readOnly={selectedNote.read_only}
                    onChange={(event) =>
                      updateNoteField(
                        "category",
                        event.target.value,
                      )
                    }
                    aria-label="Category"
                  />
                </div>

                <div className="editor-actions">
                  <button
                    className={`editor-icon-button ${
                      selectedNote.favorite ? "favorited" : ""
                    }`}
                    onClick={toggleFavorite}
                    disabled={selectedNote.read_only}
                    title="Favorite"
                  >
                    {selectedNote.favorite ? "★" : "☆"}
                  </button>

                  <button
                    className="editor-icon-button"
                    onClick={() => setDeleteConfirmation(selectedNote.id)}
                    disabled={selectedNote.read_only}
                    title="Move note to local Trash"
                  >
                    🗑
                  </button>
                </div>
              </div>

              {!selectedNote.read_only && deleteConfirmation === selectedNote.id && (
                <div className="link-editor" role="alert">
                  <span>Move “{selectedNote.title}” to local Trash? You can restore it later. Nextcloud is unchanged.</span>
                  <button onClick={deleteNote}>Move to Trash</button>
                  <button onClick={() => setDeleteConfirmation(null)}>Cancel</button>
                </div>
              )}

              <div className="editor-mode" role="group" aria-label="Editor display mode">
                <button aria-pressed={!previewMode} onClick={() => changeEditorMode(false)}>Edit</button>
                <button aria-pressed={previewMode} onClick={() => changeEditorMode(true)}>Preview</button>
                {!previewMode && <button aria-pressed={livePreview} onClick={() => setLivePreview(value => !value)}>Live preview</button>}
              </div>
              {!previewMode && !selectedNote.read_only && <div className="formatting-toolbar" onMouseDown={(event) => event.preventDefault()}>
                <button
                  title="Bold"
                  onClick={() => formatSelection("**")}><strong>B</strong></button>

                <button
                  title="Italic"
                  onKeyDown={(event) => {
                    if (event.key === "Enter" || event.key === " ") {
                      event.preventDefault();
                      formatSelection("*");
                    }
                  }}
                  onMouseDown={(event) => {
                    event.preventDefault();
                    formatSelection("*");
                  }}
                  >
                    <em>I</em>
                </button>

                <button
                  title="Strikethrough"
                  onKeyDown={(event) => {
                    if (event.key === "Enter" || event.key === " ") {
                      event.preventDefault();
                      formatSelection("~~");
                    }
                  }}
                  onMouseDown={(event) => {
                    event.preventDefault();
                    formatSelection("~~");
                  }}
                >
                  <s>S</s>
                </button>

                <button title="Underline (++text++)" onClick={() => formatSelection("++")}>
                  <u>U</u>
                </button>

                <span className="toolbar-divider" />

                <button
                  title="Heading"
                  onClick={() => applyFormatting(formatHeading)}>H</button>
                <button 
                  title="Bulleted list"
                  onClick={() => applyFormatting(formatBulletedList)}>☷</button>
                <button 
                  title="Numbered list"
                  onClick={() => applyFormatting(formatNumberedList)}>☰</button>
                <button 
                  title="Checklist"
                  onClick={() => applyFormatting(formatChecklist)}>☑</button>
                <button
                  title="Insert table"
                  aria-label="Insert table"
                  onClick={() => applyFormatting(insertMarkdownTable)}>▦</button>



                <button
                  type="button"
                  title="Link"
                  onKeyDown={(event) => {
                    if (event.key === "Enter" || event.key === " ") {
                      event.preventDefault();
                      formatLink();
                    }
                  }}
                  onMouseDown={(event) => {
                    event.preventDefault();
                    formatLink();
                  }}
                >
                  ↗
                </button>

                <button
                  type="button"
                  title="Code"
                  onClick={() => formatSelection("`")}
                >
                  &lt;/&gt;
                </button>
              </div>}

              {pendingLink && !previewMode && !selectedNote.read_only && (
                <form
                  className="link-editor"
                  onSubmit={(event) => {
                    event.preventDefault();
                    applyLink();
                  }}
                >
                  <span>URL</span>
                  <input
                    autoFocus
                    aria-label="Link URL"
                    type="url"
                    placeholder="https://example.com"
                    value={pendingLink.url}
                    onChange={(event) =>
                      setPendingLink({
                        ...pendingLink,
                        url: event.target.value,
                      })
                    }
                  />
                  <button type="submit">Apply</button>
                  <button
                    type="button"
                    onClick={() => setPendingLink(null)}
                  >
                    Cancel
                  </button>
                </form>
              )}

              {previewMode ? <section key={selectedNote.id} className="markdown-preview" aria-label="Markdown preview" tabIndex={0}>
                <PreviewBoundary key={selectedNote.id}><MarkdownPreview content={selectedNote.content} /></PreviewBoundary>
              </section> : <div className={livePreview ? "editor-split" : "editor-source"}>
                <textarea
                ref={editorRef}
                className="editor-content"
                value={selectedNote.content}
                readOnly={selectedNote.read_only}
                onChange={(event) =>
                  updateNoteField(
                    "content",
                    event.target.value,
                  )
                }
                spellCheck={false}
              />
                {livePreview && <section className="markdown-preview" aria-label="Live Markdown preview" tabIndex={0}>
                  <PreviewBoundary key={selectedNote.id}><MarkdownPreview content={selectedNote.content} interactive={false} /></PreviewBoundary>
                </section>}
              </div>}

              <div className="editor-footer">
                <NoteSyncStatus note={selectedNote} saving={pendingSaves > 0}
                  paused={settingsOpen || refreshOpen || conflictsOpen || recoveryOpen || trashOpen || trashBusy || importMarkdownOpen || !!exportTarget || !!uploadTarget}
                  saveFailed={!!saveError || reloadRequired}
                  onConflicts={() => setConflictsOpen(true)} onRecovery={() => setRecoveryOpen(true)} />
                {selectedNote.read_only && <span>Read-only on Nextcloud</span>}
                <span>Markdown</span>
                <span>•</span>
                <span role="status">{saveError ?? (pendingSaves > 0 ? "Saving…" : "Saved locally")}</span>
                {saveError && <button onClick={saveCurrentNote}>Retry save</button>}
              </div>
            </>
          ) : (
            <div className="empty-editor">
              <div className="empty-icon">✎</div>
              <h2>No note selected</h2>
              <p>Create a new note to get started.</p>

              <button
                className="new-note-button"
                onClick={createNote}
              >
                <span>＋</span>
                New Note
              </button>
            </div>
          )}
        </main>
      </div>
    </div>
  );
}

export default App;
