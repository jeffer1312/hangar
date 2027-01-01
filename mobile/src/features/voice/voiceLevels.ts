import { useShallow } from 'zustand/shallow';
import type { LiveVoiceLevels } from './LiveVoiceSheet';
import { useLiveVoice } from './liveVoiceStore';

export const voiceLevels: LiveVoiceLevels = {
  get: () => useLiveVoice.getState().view.levels,
  subscribe: listener => useLiveVoice.subscribe(listener),
};

/** A chamada sem os níveis: eles mudam 10 vezes por segundo e só a orbe os lê. */
export const useCallView = () => useLiveVoice(useShallow(state => { const { levels: _, ...rest } = state.view; return rest; }));
