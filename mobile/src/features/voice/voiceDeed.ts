import { useEffect, useRef, useState } from 'react';
import { Dimensions } from 'react-native';
import type { LiveVoiceDoing, LiveVoiceDone, LiveVoiceState } from '@hangar/core';
import { useLiveVoice } from './liveVoiceStore';
import type { VoiceOrbFeat } from './voiceOrbModel';
import { BEAM_MS, useVoiceOrb, voiceRowKey } from './voiceOrbStore';
import { measureVoiceOrb, measureVoiceRow } from './voiceAnchors';

/** Quanto o visto fica na orbe. */
const OK_MS = 1200;
/** Quanto a linha alcançada continua marcada depois do visto. */
const REACHED_MS = 700;
/** Do centro da orbe até o fim da lista: o texto e a borda dela ficam no meio. */
const DOCK_TOP = 90;

/** A luz de uma ação. `deed`: o `doing` que a acendeu; nulo quando só o `done` chegou. */
interface Light { deed: number | null; key: string | null; closing: boolean; on: boolean; arrived: Promise<void> }
interface Screen { open: boolean; reduced: boolean }

let sequence = 0;
const showing = () => useVoiceOrb.getState().look !== null;

export const rowOf = (session: LiveVoiceDone['session'] | undefined): string | null => {
  const found = session ? useLiveVoice.getState().locateSession(session) : null;
  return found && voiceRowKey(found.serverId, found.name);
};

async function travel(light: Light, key: string, reduced: boolean, onLeave?: () => void): Promise<void> {
  if (!reduced) {
    const from = await measureVoiceOrb();
    const row = from && await measureVoiceRow(key, { width: Dimensions.get('window').width, top: 0, bottom: from.y - DOCK_TOP });
    if (!from || !row || !showing()) return;
    onLeave?.();
    useVoiceOrb.setState({ beam: { id: ++sequence, from, to: { x: row.x + Math.max(row.w / 2, row.w - 52), y: row.y + row.h / 2 } } });
    await new Promise<void>((resolve) => { setTimeout(resolve, BEAM_MS); });
  } else await null;
  if (light.on && showing()) useVoiceOrb.setState({ reachedRow: key, reachedClosing: light.closing });
}

/** Manda a luz até a linha da sessão. Com a folha aberta ou a linha fora da vista não há viagem, e ela já chegou. */
function shine(deed: number | null, key: string | null, closing: boolean, { open, reduced }: Screen, onLeave?: () => void): Light {
  const light: Light = { deed, key, closing, on: true, arrived: Promise.resolve() };
  if (key && !open) light.arrived = travel(light, key, reduced, onLeave);
  return light;
}

/** O item de "O que foi feito" que chegou agora. O que já estava lá quando a chamada abriu não conta. Sai na mesma passada em que o
 *  `doing` some, para a orbe não piscar entre os dois. */
function useFreshDone(inCall: boolean, done: LiveVoiceState['done'] | undefined): LiveVoiceDone | null {
  const [seen, setSeen] = useState<{ top: number | null; fresh: LiveVoiceDone | null }>({ top: null, fresh: null });
  const newest = done?.[0] ?? null;
  const top = !inCall ? null : done ? newest?.id ?? 0 : seen.top;
  if (top === seen.top) return seen.fresh;
  const next = { top, fresh: seen.top === null || top === null ? null : newest };
  setSeen(next);
  return next.fresh;
}

/** A ação da voz sobre uma sessão: a luz sai quando ela começa, a linha fica acesa enquanto dura e o visto espera a luz chegar.
 *  Servidor antigo não manda `doing`: a luz sai quando a ação termina. */
export function useVoiceDeed(inCall: boolean, state: LiveVoiceState | null, screen: { readonly current: Screen }): VoiceOrbFeat | null {
  const doing = (inCall && state?.doing) || null;
  const doingId = doing?.id ?? null;
  const fresh = useFreshDone(inCall, state?.done);
  // Fica até a luz chegar, mesmo que a ação já tenha acabado.
  const [held, setHeld] = useState<LiveVoiceDoing | null>(null);
  const [feat, setFeat] = useState<VoiceOrbFeat | null>(null);
  const light = useRef<Light | null>(null);
  if (doing && doing.id !== held?.id) setHeld(doing);

  const release = (led: Light) => setHeld((now) => (now?.id === led.deed ? null : now));
  const dim = (led: Light) => {
    led.on = false;
    // A ação seguinte pode ser na mesma sessão: a linha continua acesa por ela.
    if (light.current?.key !== led.key) useVoiceOrb.setState((s) => (s.reachedRow === led.key ? { reachedRow: null } : s));
  };

  // Antes do efeito do `doing`: a luz da ação que deu certo passa para o visto.
  useEffect(() => {
    if (!fresh) return;
    let alive = true;
    const timers: ReturnType<typeof setTimeout>[] = [];
    const led = light.current;
    const ended = led && led.deed !== doingId ? led : null;
    if (ended) light.current = null;
    const own = led && !ended ? null : ended?.key ? ended
      : shine(null, rowOf(fresh.session), false, screen.current, () => { if (alive && !ended) setFeat({ step: 'act', text: fresh.text }); });
    void (own?.arrived ?? Promise.resolve()).then(() => {
      if (!alive) return;
      if (ended) release(ended);
      setFeat({ step: 'ok', text: fresh.text });
      timers.push(setTimeout(() => setFeat(null), OK_MS));
      if (own) timers.push(setTimeout(() => dim(own), REACHED_MS));
    });
    return () => {
      alive = false;
      timers.forEach(clearTimeout);
      setFeat(null);
      if (ended) release(ended);
      if (own) dim(own);
    };
  }, [fresh]);

  useEffect(() => {
    const led = light.current;
    light.current = doing && shine(doing.id, rowOf(doing.session), doing.action === 'close', screen.current);
    if (!led) return;
    // Acabou sem entrar em "O que foi feito": a linha apaga sem visto.
    dim(led);
    void led.arrived.then(() => release(led));
  }, [doingId]);

  return feat ?? (held && { step: 'act', text: held.text });
}
