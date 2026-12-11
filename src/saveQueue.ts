/** Keep writes in order, including after a failed write. */
export function createSaveQueue() {
  let tail: Promise<unknown> = Promise.resolve();
  function enqueue<T>(write: () => Promise<T>): Promise<T> {
    const result = tail.then(write);
    tail = result.catch(() => undefined);
    return result;
  }
  enqueue.whenIdle = async () => {
    let observed;
    do {
      observed = tail;
      await observed;
    } while (observed !== tail);
  };
  return enqueue;
}

export async function closeAfterSaves(
  waitForSaves: () => Promise<void>,
  failedCount: () => number,
  approve: () => Promise<void>,
): Promise<boolean> {
  await waitForSaves();
  if (failedCount()) return false;
  await approve();
  return true;
}

export async function cancelCloseAndCheckPending(
  cancel: () => Promise<unknown>,
  release: () => void,
  checkPending: () => Promise<boolean>,
  request: () => void,
): Promise<void> {
  await cancel();
  release();
  // A new request may have arrived while the previous cancellation was in flight.
  if (await checkPending()) request();
}

/** Only acknowledge the submitted snapshot; never replace newer editor text. */
export function acknowledgeSave<T extends { modified_at: number }>(
  current: T,
  submitted: T,
  saved: T,
): T {
  const unchanged = Object.keys(submitted).every(
    (key) => key === "modified_at" ||
      current[key as keyof T] === submitted[key as keyof T],
  );
  return unchanged ? { ...current, modified_at: saved.modified_at } : current;
}
