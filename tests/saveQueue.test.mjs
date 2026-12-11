import { test } from 'node:test';
import assert from 'node:assert/strict';
import { acknowledgeSave, cancelCloseAndCheckPending, closeAfterSaves, createSaveQueue } from '../src/saveQueue.ts';

test('writes finish in submission order even when the first write is delayed', async () => {
  const enqueue = createSaveQueue();
  const events = [];
  let release;
  const waiting = new Promise(resolve => { release = resolve; });
  const first = enqueue(async () => { await waiting; events.push('first'); });
  const second = enqueue(async () => { events.push('second'); });
  await Promise.resolve();
  assert.deepEqual(events, []);
  release();
  await Promise.all([first, second]);
  assert.deepEqual(events, ['first', 'second']);
});

test('a failed write does not prevent the next write', async () => {
  const enqueue = createSaveQueue();
  await assert.rejects(enqueue(async () => { throw new Error('disk full'); }));
  assert.equal(await enqueue(async () => 'saved'), 'saved');
});

test('an old save response cannot overwrite newer text', () => {
  const submitted = { id: 1, content: 'old', modified_at: 1 };
  const current = { ...submitted, content: 'new typing' };
  assert.equal(acknowledgeSave(current, submitted, { ...submitted, modified_at: 2 }), current);
});

test('a matching response updates only the modification timestamp', () => {
  const submitted = { id: 1, content: 'text', modified_at: 1 };
  assert.deepEqual(acknowledgeSave(submitted, submitted, {
    ...submitted, content: 'unexpected server replacement', modified_at: 2,
  }), { ...submitted, modified_at: 2 });
});

test('close waits for delayed edits, including a newer save scheduled during the drain', async () => {
  const enqueue = createSaveQueue();
  const saved = [];
  let release;
  const waiting = new Promise(resolve => { release = resolve; });
  void enqueue(async () => { await waiting; saved.push('first'); });
  let closed = false;
  const close = closeAfterSaves(enqueue.whenIdle, () => 0, async () => { closed = true; });
  void enqueue(async () => { saved.push('latest'); });
  await Promise.resolve();
  assert.equal(closed, false);
  release();
  assert.equal(await close, true);
  assert.deepEqual(saved, ['first', 'latest']);
  assert.equal(closed, true);
});

test('close leaves failed edits available for a successful retry', async () => {
  const enqueue = createSaveQueue();
  const failed = new Map();
  for (const content of ['old snapshot', 'latest snapshot']) {
    void enqueue(async () => { failed.set(1, content); });
  }
  const saved = [];
  let closed = false;
  const approve = async () => { closed = true; };
  assert.equal(await closeAfterSaves(enqueue.whenIdle, () => failed.size, approve), false);
  assert.equal(closed, false);
  assert.equal(failed.get(1), 'latest snapshot');

  void enqueue(async () => {
    saved.push(failed.get(1));
    failed.delete(1);
  });
  assert.equal(await closeAfterSaves(enqueue.whenIdle, () => failed.size, approve), true);
  assert.deepEqual(saved, ['latest snapshot']);
  assert.equal(closed, true);
});

test('Keep Open picks up a new native quit received before the cancellation reply', async () => {
  let closing = true;
  let pending = true;
  const requests = [];
  function onRequest() {
    if (closing) return;
    closing = true;
    requests.push('quit');
  }
  await cancelCloseAndCheckPending(
    async () => {
      pending = false; // Native cleared the first request.
      pending = true;
      onRequest(); // JS still has its old latch while the cancellation reply is pending.
      assert.deepEqual(requests, []);
    },
    () => { closing = false; },
    async () => pending,
    onRequest,
  );
  assert.deepEqual(requests, ['quit']);
  assert.equal(closing, true);
});
