import { useRef, useState } from 'react';
import { askPreparationQuestion } from './coreBridge';

const STORAGE_KEY = 'gamemate_preparation_chat_v1';
const VOICE_KEY = 'gamemate_preparation_voice';
const TURN_LIMIT = 20;
export const PREPARATION_QUESTION_LIMIT = 1500;

type PreparationTurn = {
  question: string;
  answer: string | null;
  source?: 'local' | 'model' | 'error';
};

function loadPreparationChat(): PreparationTurn[] {
  try {
    const stored: unknown = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? '[]');
    if (!Array.isArray(stored)) return [];
    return stored.filter((turn): turn is PreparationTurn => turn !== null && typeof turn === 'object'
      && typeof turn.question === 'string' && (turn.answer === null || typeof turn.answer === 'string'))
      .slice(-TURN_LIMIT);
  } catch {
    return [];
  }
}

export function usePreparationChat() {
  const [turns, setTurns] = useState(loadPreparationChat);
  const [draft, setDraft] = useState('');
  const [thinking, setThinking] = useState(false);
  const [storageFailed, setStorageFailed] = useState(false);
  const [speak, setSpeak] = useState(() => {
    try { return localStorage.getItem(VOICE_KEY) !== 'off'; }
    catch { return true; }
  });
  const busy = useRef(false);

  function save(next: PreparationTurn[]) {
    setTurns(next);
    try {
      localStorage.setItem(STORAGE_KEY, JSON.stringify(next));
      setStorageFailed(false);
    } catch {
      setStorageFailed(true);
    }
  }

  function toggleVoice() {
    const next = !speak;
    setSpeak(next);
    try { localStorage.setItem(VOICE_KEY, next ? 'on' : 'off'); }
    catch { /* The current window can still change the preference. */ }
  }

  async function send(text: string, isDesktop: boolean, report: [string, string][], fallback: () => string | null) {
    const question = text.trim();
    if (!question || busy.current) return;
    if (question.length > PREPARATION_QUESTION_LIMIT) return;
    setDraft('');
    const previous = turns.slice(-(TURN_LIMIT - 1));
    const localAnswer = fallback();
    if (!isDesktop) {
      save([...previous, { question, answer: localAnswer ?? '模型问答在桌面版可用。', source: 'local' }]);
      return;
    }

    busy.current = true;
    setThinking(true);
    save([...previous, { question, answer: null }]);
    try {
      const history: [string, string][] = previous.flatMap((turn) =>
        turn.answer && turn.source !== 'error' ? [[turn.question, turn.answer] as [string, string]] : [],
      ).slice(-6);
      const answer = await askPreparationQuestion({ question, history, report, speak, local_fallback: localAnswer });
      save([...previous, { question, answer, source: 'model' }]);
    } catch (error) {
      const reason = error instanceof Error ? error.message : '准备助手暂时无法调用模型，可以重试。';
      const answer = localAnswer === null ? reason : `本地答复 · ${localAnswer}\n${reason}`;
      save([...previous, { question, answer, source: 'error' }]);
    } finally {
      busy.current = false;
      setThinking(false);
    }
  }

  return { turns, draft, setDraft, thinking, storageFailed, speak, toggleVoice, send };
}
