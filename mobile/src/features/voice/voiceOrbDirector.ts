import { useEffect, useMemo, useRef, useState } from 'react';
import { Dimensions, Platform } from 'react-native';
import { useReducedMotion } from 'react-native-reanimated';
import { liveVoiceByGoogle, liveVoiceSpeaker, type LiveVoiceDone, type LiveVoiceState } from '@hangar/core';
import { useLiveVoice } from './liveVoiceStore';
import type { LiveVoiceView } from './LiveVoiceSheet';
import { liveVoiceErrorText } from './voiceErrors';
import { useHeldSpeaker } from './VoiceOrb';
import { voiceOrbLook, voiceOrbPlace, type VoiceOrbFeat } from './voiceOrbModel';
import { BEAM_MS, landFlight, useVoiceOrb, voiceRowKey } from './voiceOrbStore';
import { lastVoiceOrb, measureVoiceButton, measureVoiceOrb, measureVoiceRow } from './voiceAnchors';

/** Quanto o visto fica na orbe. */
const OK_MS = 1200;
/** Quanto a linha alcançada fica marcada. */
const REACHED_MS = 700;
/** A tela acabou de montar a orbe: espera ela ter lugar antes de voar até lá. */
const PLACE_TRY_MS = 60;
const PLACE_TRIES = 8;
/** Se a viagem não avisar que terminou, a orbe aparece assim mesmo. */
const FLIGHT_GUARD_MS = 1500;
/** Do centro da orbe até o fim da lista: o texto e a borda dela ficam no meio. */
const DOCK_TOP = 90;

let sequence = 0;

function fly(kind: 'birth' | 'end', from: { x: number; y: number }, to: { x: number; y: number }): void {
  const id = ++sequence;
  useVoiceOrb.setState({ flight: { id, kind, from, to } });
  setTimeout(() => landFlight(id), FLIGHT_GUARD_MS);
}

const rowOf = (session: LiveVoiceDone['session'] | undefined): string | null => {
  const found = session ? useLiveVoice.getState().locateSession(session) : null;
  return found && voiceRowKey(found.serverId, found.name);
};

/** O item de "O que foi feito" que chegou agora. O que já estava lá quando a chamada abriu não conta. */
export function useFreshDone(inCall: boolean, done: LiveVoiceState['done'] | undefined): LiveVoiceDone | null {
  const seen = useRef<Set<number> | null>(null);
  const [fresh, setFresh] = useState<LiveVoiceDone | null>(null);
  useEffect(() => {
    if (!inCall) { seen.current = null; setFresh(null); return; }
    if (!done) return;
    const known = seen.current;
    seen.current = new Set(done.map((item) => item.id));
    const newest = done[0];
    if (known && newest && !known.has(newest.id)) setFresh(newest);
  }, [inCall, done]);
  return fresh;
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
  const [feat, setFeat] = useState<VoiceOrbFeat | null>(null);
  const look = useMemo(() => voiceOrbLook({ phase, error: errorText, state, muted, paused, speaker, feat }),
    [phase, errorText, state, muted, paused, speaker, feat]);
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
  const context = useRef({ open, reduced, place });
  context.current = { open, reduced, place };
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

  const fresh = useFreshDone(inCall, state?.done);
  useEffect(() => {
    if (!fresh) return;
    let alive = true;
    const timers: ReturnType<typeof setTimeout>[] = [];
    const after = (ms: number, run: () => void) => { timers.push(setTimeout(() => { if (alive) run(); }, ms)); };
    const check = () => { setFeat({ step: 'ok', text: fresh.text }); after(OK_MS, () => setFeat(null)); };
    const start = async () => {
      const key = context.current.open || context.current.reduced ? null : rowOf(fresh.session);
      const from = key ? await measureVoiceOrb() : null;
      const window = Dimensions.get('window');
      const row = key && from ? await measureVoiceRow(key, { width: window.width, top: 0, bottom: from.y - DOCK_TOP }) : null;
      if (!alive) return;
      if (!from || !row) { check(); return; }
      setFeat({ step: 'act', text: fresh.text });
      useVoiceOrb.setState({ beam: { id: ++sequence, from, to: { x: row.x + Math.max(row.w / 2, row.w - 52), y: row.y + row.h / 2 } } });
      after(BEAM_MS, () => {
        useVoiceOrb.setState({ reachedRow: key });
        check();
        after(REACHED_MS, () => useVoiceOrb.setState((s) => (s.reachedRow === key ? { reachedRow: null } : s)));
      });
    };
    void start();
    return () => { alive = false; timers.forEach(clearTimeout); setFeat(null); useVoiceOrb.setState({ reachedRow: null }); };
  }, [fresh]);

  const warned = unfulfilled ? rowOf(unfulfilled.session) : null;
  useEffect(() => { useVoiceOrb.setState({ warnedRow: warned }); }, [warned]);
}
