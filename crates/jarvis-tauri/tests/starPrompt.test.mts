import test from 'node:test';
import assert from 'node:assert/strict';
import {
  advanceStarUsage, completeStarPrompt, loadStarPrompt, saveStarPrompt,
  shouldShowStarPrompt, snoozeStarPrompt, STAR_PROMPT_KEY,
} from '../src/services/starPrompt.ts';

let raw: string | null = null;
const storage = {
  getItem(key: string) { assert.equal(key, STAR_PROMPT_KEY); return raw; },
  setItem(key: string, value: string) { assert.equal(key, STAR_PROMPT_KEY); raw = value; },
};
const initial = loadStarPrompt(storage);
const due = { ...initial, accumulatedSecs: 3600 };

test('one hour across sessions, deferred until out of combat', () => {
  const before = { ...initial, accumulatedSecs: 3570 };
  assert.equal(shouldShowStarPrompt(before, false), false);
  saveStarPrompt(before, storage);
  const resumed = advanceStarUsage(loadStarPrompt(storage), 30);
  assert.deepEqual(resumed, due);
  assert.equal(shouldShowStarPrompt(resumed, true), false);
  assert.equal(shouldShowStarPrompt(resumed, false), true);
});

test('sleep and clock jumps are bounded', () => {
  assert.equal(advanceStarUsage(initial, 7200).accumulatedSecs, 60);
  assert.deepEqual(advanceStarUsage(initial, -10), initial);
  assert.deepEqual(advanceStarUsage(initial, NaN), initial);
});

test('snooze waits another two hours from the actual dismissal', () => {
  const later = snoozeStarPrompt(advanceStarUsage(due, 30));
  assert.equal(later.status, 'snoozed');
  assert.equal(later.nextPromptAtSecs, 10830);
  const before = { ...later, accumulatedSecs: 10829 };
  assert.equal(shouldShowStarPrompt(before, false), false);
  assert.equal(shouldShowStarPrompt(advanceStarUsage(before, 1), false), true);
});

test('Star and never remind both permanently silence the prompt', () => {
  const done = completeStarPrompt(due);
  saveStarPrompt(done, storage);
  assert.equal(loadStarPrompt(storage).status, 'done');
  assert.equal(advanceStarUsage(done, 30), done);
  assert.equal(shouldShowStarPrompt(snoozeStarPrompt(done), false), false);
});

test('invalid or inaccessible storage falls back safely', () => {
  for (const value of ['{', 'null', JSON.stringify({ ...due, status: 'bad' }),
    JSON.stringify({ ...due, nextPromptAtSecs: -1 }), JSON.stringify({ ...due, accumulatedSecs: '3600' })]) {
    assert.deepEqual(loadStarPrompt({ getItem: () => value }), initial);
  }
  const fail = () => { throw new Error('blocked'); };
  assert.deepEqual(loadStarPrompt({ getItem: fail }), initial);
  assert.doesNotThrow(() => saveStarPrompt(due, { setItem: fail }));
});
