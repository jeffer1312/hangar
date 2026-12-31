import { useEffect, useMemo, useRef } from 'react';
import { Platform } from 'react-native';
import { useReducedMotion } from 'react-native-reanimated';
import { liveVoiceByGoogle, liveVoiceSpeaker } from '@hangar/core';
import { useLiveVoice } from './liveVoiceStore';
import type { LiveVoiceView } from './LiveVoiceSheet';
import { liveVoiceErrorText } from './voiceErrors';
import { useHeldSpeaker } from './VoiceOrb';
import { rowOf, useVoiceDeed } from './voiceDeed';
import { voiceOrbLook, voiceOrbPlace } from './voiceOrbModel';
import { landFlight, useVoiceOrb } from './voiceOrbStore';
import { lastVoiceOrb, measureVoiceButton, measureVoiceOrb } from './voiceAnchors';

/** A tela acabou de montar a orbe: espera ela ter lugar antes de voar até lá. */
const PLACE_TRY_MS = 60;
const PLACE_TRIES = 8;
/** Se a viagem não avisar que terminou, a orbe aparece assim mesmo. */
const FLIGHT_GUARD_MS = 1500;

let sequence = 0;

function fly(kind: 'birth' | 'end', from: { x: number; y: number }, to: { x: number; y: number }): void {
  const id = ++sequence;
  useVoiceOrb.setState({ flight: { id, kind, from, to } });
  setTimeout(() => landFlight(id), FLIGHT_GUARD_MS);
}

/** Transforma o retrato da chamada no que a orbe mostra e cuida das viagens dela. Um só, na raiz do app. */
export function useVoiceOrbDirector({ view, open, segments }: { view: Omit<LiveVoiceView, 'levels'>; open: boolean; segments: readonly string[] }): void {
  const reduced = useReducedMotion();
  const { phase, state } = view;
  const inCall = phase === 'connecting' || phase === 'live';
  const muted = view.muted || !!view.dictating;
  const paused = view.speechPaused === true;
  // Só quem fala, e não o volume: ele muda dez vezes por segundo.
  const speaker = useHeldSpeaker(useLiveVoice((s) => (paused || s.view.phase !== 'live' ? 'idle'
    : liveVoiceSpeaker(s.view.levels.input, s.view.levels.output, muted))));
  const place = voiceOrbPlace(segments, Platform.OS);
  const errorText = view.error
    ? view.error.code === 'server_removed' && view.error.detail ? view.error.detail : liveVoiceErrorText(view.error.code, liveVoiceByGoogle(view.settings.reply))
    : null;
  const context = useRef({ open, reduced, place });
  context.current = { open, reduced, place };
  const { step, text } = useVoiceDeed(inCall, state, context) ?? { step: null, text: '' };
  const look = useMemo(() => voiceOrbLook({ phase, error: errorText, state, muted, paused, speaker, feat: step && { step, text } }),
    [phase, errorText, state, muted, paused, speaker, step, text]);
  const unfulfilled = (inCall && state?.unfulfilled) || null;

  useEffect(() => {
    useVoiceOrb.setState((s) => ({
      // O retrato chega várias vezes por segundo: igual ao anterior, as telas não redesenham.
      look: s.look && look && s.look.form === look.form && s.look.tone === look.tone && s.look.title === look.title && s.look.detail === look.detail ? s.look : look,
      place, inCall, muted, muteHeld: !!view.dictating, sheetOpen: open,
      unfulfilled: s.unfulfilled?.id === unfulfilled?.id && s.unfulfilled?.text === unfulfilled?.text && s.unfulfilled?.action === unfulfilled?.action ? s.unfulfilled : unfulfilled,
    }));
  }, [look, place, inCall, muted, view.dictating, open, unfulfilled]);
  useEffect(() => () => useVoiceOrb.setState({ look: null, born: false, flight: null, beam: null, reachedRow: null, warnedRow: null, unfulfilled: null }), []);

  // Nasce do botão na primeira vez que a folha sai da frente. Coberta por uma folha nativa, espera.
  const showing = look !== null;
  const born = useVoiceOrb((s) => s.born);
  useEffect(() => {
    if (!showing || born || open) return;
    if (reduced) { useVoiceOrb.setState({ born: true }); return; }
    if (place === 'covered' || useVoiceOrb.getState().flight?.kind === 'birth') return;
    let alive = true;
    let timer: ReturnType<typeof setTimeout>;
    const attempt = async (left: number) => {
      const [from, to] = await Promise.all([measureVoiceButton(), measureVoiceOrb()]);
      if (!alive) return;
      if (!to && left > 0) { timer = setTimeout(() => { void attempt(left - 1); }, PLACE_TRY_MS); return; }
      if (from && to) fly('birth', from, to);
      else useVoiceOrb.setState({ born: true });
    };
    timer = setTimeout(() => { void attempt(PLACE_TRIES); }, PLACE_TRY_MS);
    return () => { alive = false; clearTimeout(timer); };
  }, [showing, born, open, reduced, place]);

  // Volta para o botão ao encerrar.
  const showed = useRef(false);
  useEffect(() => {
    if (showing) { showed.current = true; return; }
    if (!showed.current) return;
    showed.current = false;
    const from = useVoiceOrb.getState().born ? lastVoiceOrb() : null;
    useVoiceOrb.setState({ born: false, flight: null, beam: null, reachedRow: null });
    const now = context.current;
    if (!from || now.open || now.reduced || now.place === 'covered') return;
    void measureVoiceButton().then((to) => { if (to && useVoiceOrb.getState().look === null) fly('end', from, to); });
  }, [showing]);

  const warned = unfulfilled ? rowOf(unfulfilled.session) : null;
  useEffect(() => { useVoiceOrb.setState({ warnedRow: warned }); }, [warned]);
}
