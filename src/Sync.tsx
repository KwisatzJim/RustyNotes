import { useEffect, useRef, useState } from "react";
import type { SyncSummary } from "./syncTypes";

export function Sync({ onClose, onSync }: { onClose: () => void; onSync: (includeNew: boolean) => Promise<SyncSummary> }) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [includeNew, setIncludeNew] = useState(false);
  const [busy, setBusy] = useState(false);
  const [summary, setSummary] = useState<SyncSummary | null>(null);
  const [error, setError] = useState("");
  useEffect(() => { dialog.current?.showModal(); }, []);

  async function sync() {
    if (busy || summary || error) return;
    setBusy(true);
    try { setSummary(await onSync(includeNew)); }
    catch (failure) {
      setError(typeof failure === "string" ? failure : "Sync could not be confirmed. Check Nextcloud and refresh before trying again.");
    } finally { setBusy(false); }
  }

  const finished = summary !== null || error !== "";
  return <dialog ref={dialog} className="settings-dialog" aria-labelledby="sync-title" onCancel={(event) => { if (busy) event.preventDefault(); else onClose(); }}>
    <h2 id="sync-title">Sync with Nextcloud</h2>
    {!finished && <>
      <p>Download changes from Nextcloud and send local edits to notes already linked to this account. If both copies changed, review them under Saved conflicts.</p>
      <label><input type="checkbox" checked={includeNew} disabled={busy} onChange={event => setIncludeNew(event.target.checked)} /> Upload all unlinked local notes to this account</label>
      <p>To sync a deletion, open Trash and confirm it for the individual note.</p>
    </>}
    {busy && <p role="status">Saving local edits, then downloading and uploading changes…</p>}
    {error && <p role="alert">{error}</p>}
    {summary && <>
      <p role="status">Downloaded {summary.refresh.added} new notes and {summary.refresh.updated} updates. Confirmed {summary.uploaded} local edits and created {summary.created} notes on Nextcloud. Saved {summary.refresh.conflicts} conflicts for review.</p>
      {summary.refresh.server_trashed > 0 && <p>Moved {summary.refresh.server_trashed} unchanged notes deleted on Nextcloud to local Trash.</p>}
      {summary.refresh.server_missing > 0 && <p>Kept {summary.refresh.server_missing} local copies of notes missing from Nextcloud.</p>}
      {summary.refresh.read_only_edits > 0 && <p>{summary.refresh.read_only_edits} edited notes are now read-only on Nextcloud. Their edits are still saved locally.</p>}
      {summary.uploads_deferred > 0 && <p role="status">The upload time limit was reached. {summary.uploads_deferred} edits are still queued locally. Run Sync again to continue.</p>}
      {summary.upload_issues.length > 0 && <>
        <p role="alert">Could not confirm {summary.upload_issues.length} uploads. The local edits are saved.</p>
        <ul>{summary.upload_issues.map(issue => <li key={issue.id}><strong>{issue.title || "Untitled"}</strong> — {issue.message}</li>)}</ul>
      </>}
    </>}
    <div className="settings-actions">
      <button disabled={busy} onClick={onClose}>{finished ? "Close" : "Cancel"}</button>
      {!finished && <button disabled={busy} onClick={() => void sync()}>Sync now</button>}
    </div>
  </dialog>;
}
