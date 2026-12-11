import test from 'node:test';
import assert from 'node:assert/strict';
import { applyLocalChanges, localChangeIds, localChangeLabel, mergeLocalChangeRequest } from '../src/localChanges.ts';

test('local changes includes failed unsaved notes even if their saved snapshot matches', () => {
  const result = localChangeIds([{ id: 1, kind: 'local_only' }, { id: 2, kind: null }], [2, 3]);
  assert.deepEqual([...result], [1, 2, 3]);
});
test('empty local changes does not manufacture pending uploads', () => {
  assert.equal(localChangeIds([], []).size, 0);
});
test('review and recovery states are not labelled ready to upload', () => {
  assert.equal(localChangeLabel('conflict_saved'), 'Conflict — review first');
  assert.equal(localChangeLabel('recovery_needed'), 'Upload recovery needed');
  assert.equal(localChangeLabel(null), 'Sync status needs review');
});

test('incremental requests coalesce edited IDs and keep pending full reconciliation', () => {
  assert.deepEqual(mergeLocalChangeRequest({ ids: [1, 2] }, [2, 3]), { ids: [1, 2, 3] });
  assert.deepEqual(mergeLocalChangeRequest({ ids: [1, 2] }, null), { ids: null });
  assert.deepEqual(mergeLocalChangeRequest({ ids: null }, [3]), { ids: null });
});

test('incremental results remove matched or deleted notes and preserve unexamined status', () => {
  const existing = [
    { id: 1, kind: 'local_changes' },
    { id: 2, kind: 'conflict_saved' },
    { id: 3, kind: 'local_only' },
  ];
  const retry = [{ id: 1, kind: null }];
  assert.deepEqual(applyLocalChanges(existing, [1, 3], retry), [existing[1], retry[0]]);
  assert.deepEqual(applyLocalChanges(existing, null, retry), retry);
});
