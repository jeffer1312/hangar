import { liveVoiceStatus, type LiveVoicePhase, type LiveVoiceSpeaker, type LiveVoiceState, type LiveVoiceStatus } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import type { VoiceOrbForm } from './voiceOrbFrame';

export type VoiceOrbTone = 'plain' | 'you' | 'ok' | 'warn' | 'error' | 'quiet';
export interface VoiceOrbLook { form: VoiceOrbForm; tone: VoiceOrbTone; title: string; detail: string }

/** Enquanto dura o destaque de um item novo de "O que foi feito": a luz a caminho da sessão, depois o visto. */
export interface VoiceOrbFeat { step: 'act' | 'ok'; text: string }

const FORMS: Record<LiveVoiceStatus, VoiceOrbForm> = {
  connecting: 'spin', voice: 'speak', muted: 'mute', you: 'listen', thinking: 'think', searching: 'think', working: 'act', listening: 'idle',
};
export const orbForm = (status: LiveVoiceStatus): VoiceOrbForm => FORMS[status];

/** O que está sendo dito agora por um dos lados, se o servidor já transcreveu. */
function said(state: LiveVoiceState | null, kind: 'you' | 'voice'): string | null {
  const line = state?.backstage.findLast((item) => item.kind === kind && item.live);
  const text = line?.text.trim();
  return text ? `“${text}”` : null;
}

/** A forma e o texto da orbe; nulo quando não há chamada nem falha para mostrar. */
export function voiceOrbLook({ phase, error, state, muted, paused, speaker, feat }: {
  phase: LiveVoicePhase | 'idle'; error: string | null; state: LiveVoiceState | null; muted: boolean; paused: boolean;
  speaker: LiveVoiceSpeaker; feat: VoiceOrbFeat | null;
}): VoiceOrbLook | null {
  const look = (form: VoiceOrbForm, tone: VoiceOrbTone, title: string, detail = ''): VoiceOrbLook => ({ form, tone, title, detail });
  if (phase !== 'connecting' && phase !== 'live') return error ? look('warn', 'error', error) : null;
  if (phase === 'connecting') return look('spin', 'plain', m.live_voice_connecting());
  if (state?.stalled) return look('warn', 'error', m.codex_voice_stalled());
  if (state?.error) return look('warn', 'error', state.error.text);
  if (state?.unfulfilled) return look('warn', 'warn', m.live_voice_unfulfilled_title(), state.unfulfilled.text);
  if (feat) return look(feat.step, feat.step === 'ok' ? 'ok' : 'plain', feat.text);
  if (paused) return look('mute', 'quiet', m.codex_voice_paused());
  const status = liveVoiceStatus(true, speaker, muted, state?.activity);
  const form = orbForm(status);
  switch (status) {
    case 'voice': return look(form, 'plain', said(state, 'voice') ?? m.live_voice_status_voice());
    case 'muted': return look(form, 'quiet', m.native_voice_orb_muted(), m.native_voice_orb_muted_hint());
    case 'you': {
      const text = said(state, 'you');
      return text ? look(form, 'you', text, m.native_voice_backstage_you()) : look(form, 'you', m.live_voice_status_you());
    }
    case 'thinking': return look(form, 'plain', m.live_voice_status_thinking());
    case 'searching': return look(form, 'plain', m.live_voice_status_searching());
    // O nome cru da ferramenta não diz nada a quem lê; a etapa do computador, sim.
    case 'working': return look(form, 'plain', state?.progress || m.live_voice_status_working());
    default: return look(form, 'plain', m.native_voice_orb_ready());
  }
}

/** Onde a orbe mora: na tela que tem campo embaixo, no pé do app ou coberta por uma folha nativa. */
export type VoiceOrbPlace = 'screen' | 'root' | 'covered';
const SESSION_SHEETS = new Set(['ask', 'activity', 'orchestration', 'loop', 'pair', 'files', 'git', 'account', 'machine-move', 'terminal',
  'attachments', 'codex-limits', 'bastao', 'work-review']);
const SHEETS = new Set(['create', 'update-confirm', 'whats-new', 'row-layout', 'tours', 'night']);
/** Folhas no iPhone que no Android são telas inteiras. */
const ANDROID_SCREENS = new Set(['create', 'git']);

export function voiceOrbPlace(segments: readonly string[], os: string): VoiceOrbPlace {
  const [first, , , panel] = segments;
  if (first === undefined || first === 'assistant') return 'screen';
  if (first === 's' && (segments.length === 3 || panel === 'index')) return 'screen';
  const sheet = first === 's' ? panel : first;
  const known = first === 's' ? SESSION_SHEETS.has(sheet) : segments.length === 1 && SHEETS.has(sheet);
  return known && !(os === 'android' && ANDROID_SCREENS.has(sheet)) ? 'covered' : 'root';
}
