import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";
import { applyLocalChanges, mergeLocalChangeRequest, type LocalChange } from "./localChanges";

export function useLocalChanges(enabled: boolean, waitForSaves: () => Promise<void>) {
  const [changes, setChanges] = useState<LocalChange[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState(false);
  const [revision, setRevision] = useState(0);
  // A null ID list requests a full snapshot. An absent request means the cache is current.
  const pending = useRef<{ ids: number[] | null } | null>({ ids: null });
  const enabledNow = useRef(enabled);
  enabledNow.current = enabled;

  function invalidate(ids: number[] | null = null) {
    pending.current = mergeLocalChangeRequest(pending.current, ids);
    if (enabledNow.current) setRevision(value => value + 1);
  }

  useEffect(() => {
    if (!enabled) {
      pending.current = { ids: null };
      setLoading(true);
      return;
    }

    const request = pending.current;
    if (!request) return;
    let active = true;
    const isCurrent = () => active && enabledNow.current && pending.current === request;
    setLoading(true);
    const timer = window.setTimeout(async () => {
      await waitForSaves();
      if (!isCurrent()) return;
      try {
        const result = await invoke<LocalChange[]>("list_local_changes", { ids: request.ids });
        if (isCurrent()) {
          pending.current = null;
          setChanges(previous => applyLocalChanges(previous, request.ids, result));
          setError(false);
          setLoading(false);
        }
      } catch {
        if (isCurrent()) {
          setError(true);
          setLoading(false);
        }
      }
    }, 150);

    return () => { active = false; window.clearTimeout(timer); };
  }, [enabled, revision, waitForSaves]);

  return { changes, loading, error, invalidate };
}
