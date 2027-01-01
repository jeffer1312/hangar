// @vitest-environment node
import { describe, expect, it } from 'vitest';
import type { LiveVoiceState } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { voiceOrbLook, voiceOrbPlace } from './voiceOrbModel';

const state = (patch: Partial<LiveVoiceState> = {}): LiveVoiceState => ({ phase: 'live', mode: 'direct', activity: 'idle', draft: null, error: null, plan: null,
  effective: null, context: null, limits: { five_hour: null, seven_day: null }, backstage: [], thought: '', action: null, followed: [], server: 'a', client: 'mobile', ...patch });
const look = (patch: Partial<Parameters<typeof voiceOrbLook>[0]> = {}) => voiceOrbLook({ phase: 'live', error: null, state: state(), muted: false, paused: false,
  speaker: 'idle', feat: null, ...patch });
const unfulfilled = { id: 1, text: 'a sessão continua aberta', action: 'Fechar agora', dismiss: 'Deixar aberta', session: null };

describe('forma da orbe pelo retrato da chamada', () => {
  it('sem chamada não há orbe, e a falha que a derrubou continua à vista', () => {
    expect(look({ phase: 'idle' })).toBeNull();
    expect(look({ phase: 'closed' })).toBeNull();
    expect(look({ phase: 'closed', error: 'caiu' })).toMatchObject({ form: 'warn', tone: 'error', title: 'caiu' });
  });

  it.each([
    ['conectando', { phase: 'connecting' as const }, 'spin'],
    ['parada', {}, 'idle'],
    ['ouvindo', { speaker: 'you' as const }, 'listen'],
    ['falando', { speaker: 'voice' as const }, 'speak'],
    ['pensando', { state: state({ activity: 'thinking' }) }, 'think'],
    ['pesquisando', { state: state({ activity: 'searching' }) }, 'think'],
    ['agindo', { state: state({ activity: 'working' }) }, 'act'],
    ['silenciada', { muted: true }, 'mute'],
    ['pausada', { paused: true, speaker: 'voice' as const }, 'mute'],
  ])('%s', (_name, patch, form) => { expect(look(patch)?.form).toBe(form); });

  it('mostra a fala que está chegando e quem fala; a já terminada não volta', () => {
    const live = state({ backstage: [{ kind: 'voice', text: 'antiga' }, { kind: 'you', text: ' fecha a sessão ', live: true }] });
    expect(look({ state: live, speaker: 'you' })).toMatchObject({ title: '“fecha a sessão”', detail: m.native_voice_backstage_you() });
    expect(look({ state: live, speaker: 'voice' })?.title).toBe(m.live_voice_status_voice());
  });

  it('nunca mostra o nome cru da ferramenta', () => {
    const working = state({ activity: 'working', action: { kind: 'tool', text: 'close_session' } });
    expect(look({ state: working })?.title).toBe(m.live_voice_status_working());
    expect(look({ state: { ...working, progress: 'Lendo a tela' } })?.title).toBe('Lendo a tela');
  });

  it('o que não foi feito vence a fala e o destaque; falha de ação fica por último', () => {
    const warned = state({ unfulfilled });
    const feat = { step: 'ok' as const, text: 'Fechou' };
    expect(look({ state: warned, speaker: 'voice', feat })).toMatchObject({ form: 'warn', tone: 'warn', detail: unfulfilled.text });
    const failed = { error: { code: 'x', text: 'sem cota' } };
    expect(look({ state: { ...warned, ...failed, stalled: true } })?.detail).toBe(unfulfilled.text);
    expect(look({ state: state(failed), speaker: 'voice' })?.form).toBe('speak');
    expect(look({ state: state({ ...failed, activity: 'thinking' }) })?.form).toBe('think');
    expect(look({ state: state(failed), muted: true })).toMatchObject({ form: 'warn', tone: 'error', title: 'sem cota' });
    expect(look({ state: state({ stalled: true }) })).toMatchObject({ form: 'think', detail: m.codex_voice_stalled() });
    expect(look({ speaker: 'voice', feat })).toMatchObject({ form: 'ok', tone: 'ok', title: 'Fechou' });
  });
});

describe('onde a orbe mora', () => {
  it.each([
    [[], 'screen'], [['s', '[server]', '[name]'], 'screen'], [['s', '[server]', '[name]', 'index'], 'screen'], [['assistant'], 'screen'],
    [['config', 'voice'], 'root'], [['costs'], 'root'], [['s', '[server]', '[name]', 'page'], 'root'],
    [['s', '[server]', '[name]', 'activity'], 'covered'], [['night'], 'covered'],
  ])('%j → %s', (segments, place) => { expect(voiceOrbPlace(segments as string[], 'ios')).toBe(place); });

  it('Git e Nova sessão são folha no iPhone e tela inteira no Android', () => {
    for (const segments of [['create'], ['s', '[server]', '[name]', 'git']]) {
      expect(voiceOrbPlace(segments, 'ios')).toBe('covered');
      expect(voiceOrbPlace(segments, 'android')).toBe('root');
    }
  });
});
