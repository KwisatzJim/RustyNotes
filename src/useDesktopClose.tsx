import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { useEffect, useRef, useState } from "react";
import { cancelCloseAndCheckPending, closeAfterSaves } from "./saveQueue";

type ClosePhase = "idle" | "waiting" | "failed";

export function useDesktopClose(
  waitForSaves: () => Promise<void>,
  failedCount: () => number,
  retryFailed: () => Promise<void>,
) {
  const [ready, setReady] = useState(false);
  const [setupFailed, setSetupFailed] = useState(false);
  const [phase, setPhase] = useState<ClosePhase>("idle");
  const [closeError, setCloseError] = useState("");
  const closing = useRef(false);

  async function finish(approved: boolean) {
    if (approved) {
      await invoke("finish_guarded_close", { approved: true });
    } else {
      await cancelCloseAndCheckPending(
        () => invoke("finish_guarded_close", { approved: false }),
        () => { closing.current = false; setPhase("idle"); },
        () => invoke<boolean>("arm_close_guard"),
        () => onRequest.current(),
      );
    }
  }

  async function attemptClose(retry: boolean) {
    setCloseError("");
    setPhase("waiting");
    try {
      if (retry) await retryFailed();
      const approved = await closeAfterSaves(waitForSaves, failedCount, () => finish(true));
      if (!approved) setPhase("failed");
    } catch {
      setCloseError("RustyNotes could not complete the close request. Your edits are still available.");
      setPhase("failed");
    }
  }

  const onRequest = useRef<() => void>(() => {});
  onRequest.current = () => {
    if (closing.current) return;
    closing.current = true;
    void attemptClose(false);
  };

  useEffect(() => {
    let active = true;
    let unlisten: UnlistenFn | undefined;
    void (async () => {
      try {
        const stop = await listen("rustynotes-close-request", () => {
          if (active) onRequest.current();
        });
        if (!active) {
          stop();
          return;
        }
        unlisten = stop;
        const pending = await invoke<boolean>("arm_close_guard");
        if (!active) return;
        setReady(true);
        if (pending) onRequest.current();
      } catch {
        if (active) setSetupFailed(true);
      }
    })();
    return () => { active = false; unlisten?.(); };
  }, []);

  function keepOpen() {
    void finish(false).catch(() => {
      setCloseError("RustyNotes could not cancel the close request. Your edits are still available.");
    });
  }

  function discard() {
    setPhase("waiting");
    void finish(true).catch(() => {
      setCloseError("RustyNotes could not close. Your edits are still available.");
      setPhase("failed");
    });
  }

  return {
    ready, setupFailed, closing, phase, closeError,
    keepOpen, retry: () => { void attemptClose(true); }, discard,
  };
}

export function ClosePendingEdits({
  phase, error, count, onKeepOpen, onRetry, onDiscard,
}: {
  phase: Exclude<ClosePhase, "idle">;
  error: string;
  count: number;
  onKeepOpen: () => void;
  onRetry: () => void;
  onDiscard: () => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    if (dialog.current && !dialog.current.open) dialog.current.showModal();
  }, []);

  return (
    <dialog ref={dialog} className="settings-dialog" aria-labelledby="close-edits-title"
      onCancel={event => { event.preventDefault(); if (phase === "failed") onKeepOpen(); }}>
      <h2 id="close-edits-title">{phase === "waiting" ? "Saving before closing" : "RustyNotes is still open"}</h2>
      {phase === "waiting" ? <p role="status">Waiting for local saves to finish…</p> : <>
        {error && <p role="alert">{error}</p>}
        {count > 0 && <p role="alert">Could not save edits to {count} {count === 1 ? "note" : "notes"}. Retry the saves, keep working, or discard the unsaved edits and close.</p>}
        <div className="settings-actions">
          <button autoFocus onClick={onKeepOpen}>Keep Open</button>
          <button onClick={onRetry}>{count > 0 ? "Retry Saves" : "Retry Close"}</button>
          {count > 0 && <button onClick={onDiscard}>Discard Unsaved Edits and Close</button>}
        </div>
      </>}
    </dialog>
  );
}
