import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";

export interface TrashedNote {
  id: number; title: string; content: string; category: string;
  favorite: boolean; modified_at: number; linked: boolean;
}

export function Trash({ onClose, onRestore }: { onClose: () => void; onRestore: (id: number) => Promise<void> }) {
  const dialog = useRef<HTMLDialogElement>(null);
  const locked = useRef(false);
  const [notes, setNotes] = useState<TrashedNote[]>([]);
  const [busy, setBusy] = useState(true);
  const [error, setError] = useState("");
  const [message, setMessage] = useState("");
  const [deleteId, setDeleteId] = useState<number | null>(null);
  useEffect(() => {
    dialog.current?.showModal();
    let canceled = false;
    void invoke<TrashedNote[]>("list_trashed_notes").then((result) => {
      if (!canceled) setNotes(result);
    }).catch(() => { if (!canceled) setError("Could not load Trash. Close and try again."); })
      .finally(() => { if (!canceled) setBusy(false); });
    return () => { canceled = true; };
  }, []);
  async function restore(note: TrashedNote) {
    if (locked.current) return;
    locked.current = true;
    setBusy(true); setError(""); setMessage("");
    try {
      await onRestore(note.id);
      setNotes((current) => current.filter((item) => item.id !== note.id));
      setMessage(`Restored “${note.title}”. Close to view it. Nextcloud was not changed.`);
    } catch (failure) {
      setError(typeof failure === "string" ? failure : "Restore could not be confirmed. Close and check your local notes before trying again.");
    } finally { locked.current = false; setBusy(false); }
  }
  async function syncDeletion(note: TrashedNote) {
    if (locked.current || deleteId !== note.id) return;
    locked.current = true;
    setBusy(true); setError(""); setMessage("");
    try {
      await invoke("sync_trashed_deletion", { id: note.id, confirmed: true });
      setNotes(current => current.map(item => item.id === note.id ? { ...item, linked: false } : item));
      setMessage("Nextcloud confirmed the deletion. The local copy is still in Trash.");
    } catch (failure) {
      setError(typeof failure === "string" ? failure : "Deletion could not be confirmed. Check Nextcloud before retrying.");
    } finally {
      setDeleteId(null);
      locked.current = false;
      setBusy(false);
    }
  }
  return <dialog ref={dialog} className="settings-dialog" aria-labelledby="trash-title" onCancel={(event) => { if (busy) event.preventDefault(); else onClose(); }}>
    <h2 id="trash-title">Local Trash</h2>
    <p>Notes here are kept on this computer. Restore brings a note back to the editor. To propagate a deletion, choose Sync deletion for that note.</p>

    {busy && <p role="status">Working…</p>}
    {!busy && !error && notes.length === 0 && <p>Trash is empty.</p>}
    {notes.map((note) => <details key={note.id}>
      <summary>{note.title || "Untitled"} — {note.category}</summary>
      <pre style={{ whiteSpace: "pre-wrap", overflowWrap: "anywhere", maxHeight: "12rem", overflow: "auto" }}>{note.content}</pre>
      <button disabled={busy} onClick={() => void restore(note)}>Restore {note.title || "Untitled"}</button>
      {note.linked && deleteId !== note.id && <button disabled={busy} onClick={() => setDeleteId(note.id)}>Sync deletion…</button>}
      {deleteId === note.id && <div>
        <p>Delete this note on Nextcloud? The local copy stays in Trash. RustyNotes checks the server version first, but Nextcloud can accept another edit between that check and deletion.</p>
        <button disabled={busy} onClick={() => setDeleteId(null)}>Cancel</button>
        <button disabled={busy} onClick={() => void syncDeletion(note)}>Delete on Nextcloud</button>
      </div>}
    </details>)}
    {message && <p role="status">{message}</p>}
    {error && <p role="alert">{error}</p>}
    <div className="settings-actions"><button disabled={busy} onClick={onClose}>Close</button></div>
  </dialog>;
}
