import { useCallback, useContext, useEffect, useRef } from 'react';
import type { View } from 'react-native';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { useVoiceOrb, voiceRowKey, type Point } from './voiceOrbStore';

export interface Box { x: number; y: number; w: number; h: number }
type Holder = { current: View | null };

const rows = new Map<string, Set<Holder>>();
let button: Holder | null = null;
let orb: Holder | null = null;
let lastOrb: Point | null = null;

const centre = (box: Box): Point => ({ x: box.x + box.w / 2, y: box.y + box.h / 2 });

function measure(holder: Holder | null): Promise<Box | null> {
  return new Promise((resolve) => {
    const view = holder?.current;
    if (!view?.measureInWindow) { resolve(null); return; }
    view.measureInWindow((x, y, w, h) => resolve(w > 0 && h > 0 ? { x, y, w, h } : null));
  });
}

/** Só a peça à vista se registra: a tela coberta continua montada e responderia com o lugar antigo. */
export function registerVoiceButton(holder: Holder): () => void {
  button = holder;
  return () => { if (button === holder) button = null; };
}
export function registerVoiceOrb(holder: Holder): () => void {
  orb = holder;
  return () => { if (orb === holder) orb = null; };
}

export async function measureVoiceButton(): Promise<Point | null> {
  const box = await measure(button);
  return box && centre(box);
}
/** Guarda também o lugar: ao encerrar, a orbe da tela já saiu quando a volta começa. */
export async function measureVoiceOrb(): Promise<Point | null> {
  const box = await measure(orb);
  if (box) lastOrb = centre(box);
  return box && lastOrb;
}
export const lastVoiceOrb = (): Point | null => lastOrb;

/** A linha da sessão na lista, se ela aparece inteira na altura entre `top` e `bottom`. */
export async function measureVoiceRow(key: string, view: { width: number; top: number; bottom: number }): Promise<Box | null> {
  for (const holder of rows.get(key) ?? []) {
    const box = await measure(holder);
    if (box && box.x >= 0 && box.x < view.width && box.y >= view.top && box.y + box.h <= view.bottom) return box;
  }
  return null;
}

/** A linha da sessão diz onde está e recebe o destaque da voz: `reached` quando ela mexeu ali, `warned` quando só disse. */
export function useVoiceRow(serverId: string, name: string) {
  const key = voiceRowKey(serverId, name);
  const paused = useContext(WorkingMarkPaused);
  const holder = useRef<View | null>(null);
  useEffect(() => {
    if (paused) return;
    const set = rows.get(key) ?? new Set<Holder>();
    rows.set(key, set.add(holder));
    return () => { set.delete(holder); if (!set.size && rows.get(key) === set) rows.delete(key); };
  }, [key, paused]);
  const ref = useCallback((view: View | null) => { holder.current = view; }, []);
  const mark = useVoiceOrb((s) => (s.reachedRow === key ? (s.reachedClosing ? 'closing' as const : 'reached' as const) : s.warnedRow === key ? 'warned' as const : null));
  return { ref, mark };
}
