import { create } from 'zustand';
import type { VoiceOrbLook, VoiceOrbPlace } from './voiceOrbModel';

/** Quanto a luz leva da orbe até a linha da sessão. */
export const BEAM_MS = 550;

export interface Point { x: number; y: number }
export type VoiceOrbFlight = { id: number; kind: 'birth' | 'end'; from: Point; to: Point };
export type VoiceOrbBeam = { id: number; from: Point; to: Point };

/** O que só a orbe tem: onde ela está, o que mostra e as viagens. A lista e o campo leem daqui sem os módulos da chamada; o que é da
 *  chamada se lê do `useLiveVoice`. Quem escreve é o `useVoiceOrbDirector`. */
interface VoiceOrbStore {
  look: VoiceOrbLook | null;
  place: VoiceOrbPlace;
  /** A orbe já chegou ao lugar dela; antes disso ela está no botão ou a caminho. */
  born: boolean;
  flight: VoiceOrbFlight | null;
  beam: VoiceOrbBeam | null;
  /** Sessão em que a voz está mexendo, ou acabou de mexer, e a que ela disse ter mexido sem mexer. */
  reachedRow: string | null;
  /** A sessão alcançada está sendo fechada: a moldura fica vermelha. */
  reachedClosing: boolean;
  warnedRow: string | null;
  /** Sobe quando a orbe volta ao botão. */
  landed: number;
}

export const useVoiceOrb = create<VoiceOrbStore>(() => ({
  look: null, place: 'root', born: false, flight: null, beam: null, reachedRow: null, reachedClosing: false, warnedRow: null, landed: 0,
}));

/** A orbe chegou: no lugar dela ou de volta ao botão. */
export function landFlight(id: number): void {
  useVoiceOrb.setState((s) => (s.flight?.id !== id ? s
    : s.flight.kind === 'birth' ? { flight: null, born: true } : { flight: null, landed: s.landed + 1 }));
}

/** A orbe saiu do botão da voz: ele fica vazio até ela voltar. */
export const orbAway = (s: Pick<VoiceOrbStore, 'look' | 'born' | 'flight'>): boolean => (s.look !== null && s.born) || s.flight !== null;

export const voiceRowKey = (serverId: string, name: string): string => `${serverId}::${name}`;
