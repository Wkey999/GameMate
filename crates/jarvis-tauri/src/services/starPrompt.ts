export const STAR_PROMPT_KEY = 'gamemate_star_prompt_v1';

export interface StarPromptState {
  accumulatedSecs: number;
  status: 'pending' | 'snoozed' | 'done';
  nextPromptAtSecs: number;
}

const initial: StarPromptState = { accumulatedSecs: 0, status: 'pending', nextPromptAtSecs: 3600 };

export function loadStarPrompt(storage?: Pick<Storage, 'getItem'>): StarPromptState {
  try {
    const raw = (storage ?? window.localStorage).getItem(STAR_PROMPT_KEY);
    const value = raw && JSON.parse(raw);
    if (value && ['pending', 'snoozed', 'done'].includes(value.status)
      && Number.isSafeInteger(value.accumulatedSecs) && value.accumulatedSecs >= 0
      && Number.isSafeInteger(value.nextPromptAtSecs) && value.nextPromptAtSecs >= 3600) {
      return value;
    }
  } catch { /* Storage may be unavailable or contain invalid JSON. */ }
  return { ...initial };
}

export function saveStarPrompt(state: StarPromptState, storage?: Pick<Storage, 'setItem'>) {
  try {
    (storage ?? window.localStorage).setItem(STAR_PROMPT_KEY, JSON.stringify(state));
  } catch { /* Keep the current session's state in memory. */ }
}

export function advanceStarUsage(state: StarPromptState, deltaSecs: number): StarPromptState {
  if (state.status === 'done') return state;
  const elapsed = Number.isFinite(deltaSecs) ? Math.max(0, Math.min(60, Math.floor(deltaSecs))) : 0;
  return { ...state, accumulatedSecs: state.accumulatedSecs + elapsed };
}

export function shouldShowStarPrompt(state: StarPromptState, inCombat: boolean): boolean {
  return state.status !== 'done' && !inCombat && state.accumulatedSecs >= state.nextPromptAtSecs;
}

export function snoozeStarPrompt(state: StarPromptState): StarPromptState {
  if (state.status === 'done') return state;
  return { ...state, status: 'snoozed', nextPromptAtSecs: state.accumulatedSecs + 7200 };
}

export function completeStarPrompt(state: StarPromptState): StarPromptState {
  return { ...state, status: 'done' };
}
