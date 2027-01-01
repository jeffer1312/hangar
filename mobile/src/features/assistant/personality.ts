import { create } from 'zustand';
import {
  ASSISTANT_PERSONALITY_MAX, errorText, getAssistantPersonality, personalityLength, putAssistantPersonality, type AssistantPersonalityText, type Server,
} from '@hangar/core';
import { toast } from '../../ui/Toast';
import { haptic } from '../../ui/haptics';
import { inLine } from './look';
import { DEBOUNCE_MS, errorCode } from './model';
import * as m from '@hangar/core/src/paraglide/messages';

/** `saved`: o que está na máquina. `draft`: o digitado que ainda não gravou, com o `rev` de que partiu. `theirs`: o que outro lugar gravou no
 * meio; até a pessoa escolher, nenhum cobre o outro. `unconfirmed`: textos enviados sem resposta, que podem estar na máquina. */
export interface PersonalityEntry {
  saved: AssistantPersonalityText | null; draft: AssistantPersonalityText | null; theirs: AssistantPersonalityText | null;
  saving: boolean; error: string; unconfirmed: readonly string[];
}
export const NO_PERSONALITY: PersonalityEntry = { saved: null, draft: null, theirs: null, saving: false, error: '', unconfirmed: [] };

/** Fora do componente: fechar a folha não perde o que foi digitado nem a gravação que ia sair. */
export const usePersonality = create<Record<string, PersonalityEntry>>(() => ({}));
const entryOf = (serverId: string) => usePersonality.getState()[serverId] ?? NO_PERSONALITY;
const put = (serverId: string, next: Partial<PersonalityEntry>) => usePersonality.setState({ [serverId]: { ...entryOf(serverId), ...next } });

const timers = new Map<string, ReturnType<typeof setTimeout>>();
const stopTimer = (serverId: string) => { clearTimeout(timers.get(serverId)); timers.delete(serverId); };
const onScreen = new Set<string>();
/** Com o campo à vista a falha aparece nele; fora dela, vira aviso do app. */
export function showPersonality(serverId: string): () => void {
  onScreen.add(serverId);
  return () => { onScreen.delete(serverId); };
}

/** `asked`: a pessoa pediu. A releitura automática que falha com o texto na tela fica só no diário do `apiFetch`. */
export function readPersonality(server: Server, asked = false): void {
  inLine(server.id, async (live) => {
    try {
      const saved = await getAssistantPersonality(server);
      if (!live()) return;
      const { draft, theirs } = entryOf(server.id);
      put(server.id, { saved, ...(draft ? {} : { error: '' }), ...(theirs ? { theirs: saved } : {}) });
    } catch (e) { if (live() && (asked || !entryOf(server.id).saved)) put(server.id, { error: errorText(e) }); }
  });
}

/** O texto digitado: grava sozinho na pausa. */
export function writePersonality(server: Server, text: string): void {
  const { saved, draft, theirs } = entryOf(server.id);
  const from = draft ?? saved;
  if (!from) return;
  stopTimer(server.id);
  put(server.id, { draft: { text, rev: from.rev } });
  if (theirs || personalityLength(text) > ASSISTANT_PERSONALITY_MAX) return;
  timers.set(server.id, setTimeout(() => { timers.delete(server.id); save(server); }, DEBOUNCE_MS));
}

function settle(serverId: string, sent: string, saved: AssistantPersonalityText): void {
  const { draft } = entryOf(serverId);
  // O que se digitou durante o envio segue por gravar, agora a partir do que acabou de entrar.
  put(serverId, { saved, saving: false, error: '', unconfirmed: [], draft: draft && draft.text !== sent ? { text: draft.text, rev: saved.rev } : null });
}

function fail(serverId: string, text: string, next: Partial<PersonalityEntry>): void {
  put(serverId, { saving: false, ...next });
  if (onScreen.has(serverId)) haptic.error(); else toast.erro(text);
}

function save(server: Server): void {
  inLine(server.id, async (live) => {
    const { draft, theirs, unconfirmed } = entryOf(server.id);
    if (!draft || theirs || personalityLength(draft.text) > ASSISTANT_PERSONALITY_MAX) return;
    const { text, rev } = draft;
    put(server.id, { saving: true, error: '' });
    try {
      let saved: AssistantPersonalityText;
      try { saved = await putAssistantPersonality(server, rev, text); }
      catch (e) {
        if (errorCode(e) !== 'look_changed') throw e;
        const there = await getAssistantPersonality(server);
        if (!live()) return;
        if (there.text !== text && !unconfirmed.includes(there.text)) {
          fail(server.id, m.assistant_personality_moved(), { theirs: there });
          return;
        }
        // O que está lá saiu daqui, num envio que ficou sem resposta.
        saved = there.text === text ? there : await putAssistantPersonality(server, there.rev, text);
      }
      if (live()) settle(server.id, text, saved);
    } catch (e) {
      if (!live()) return;
      const error = errorText(e);
      fail(server.id, m.assistant_personality_failed({ error }), { error, unconfirmed: [...entryOf(server.id).unconfirmed, text] });
    }
  });
}

/** "Tentar de novo": grava o que ficou; sem nada digitado, relê. */
export function retryPersonality(server: Server): void {
  put(server.id, { error: '' });
  if (entryOf(server.id).draft) { stopTimer(server.id); save(server); } else readPersonality(server, true);
}
/** O texto daqui por cima do que outro lugar gravou. */
export function keepMyPersonality(server: Server): void {
  const { draft, theirs } = entryOf(server.id);
  if (!draft || !theirs) return;
  put(server.id, { draft: { text: draft.text, rev: theirs.rev }, theirs: null });
  save(server);
}
export function takeTheirPersonality(server: Server): void {
  const { theirs } = entryOf(server.id);
  if (theirs) put(server.id, { saved: theirs, draft: null, theirs: null, error: '', unconfirmed: [] });
}

/** Esquece o texto das máquinas removidas. */
export function forgetPersonalities(ids: readonly string[]): void {
  ids.forEach(stopTimer);
  usePersonality.setState((s) => Object.fromEntries(Object.entries(s).filter(([id]) => !ids.includes(id))), true);
}
