import type { LiveVoiceLevels } from './LiveVoiceSheet';
import { useLiveVoice } from './liveVoiceStore';

export const voiceLevels: LiveVoiceLevels = {
  get: () => useLiveVoice.getState().view.levels,
  subscribe: listener => useLiveVoice.subscribe(listener),
};
