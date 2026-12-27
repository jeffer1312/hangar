import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { Server } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { useUnistyles } from 'react-native-unistyles';
import { dictationMarks, makeDictationVersion, switchableDictation } from '../../chat/FieldDictations';
import {
  dictatedSchema, dictationNumber, editedDictated, intactDictation, segmentsOf, withDictation, withDictationVersion, withoutDictation,
  type DictatedText,
} from '../../stores/drafts';
import { recordingsInCreation, useNewConversation } from '../../stores/newConversation';
import { deliveredDictations, usePendingDictations } from '../../stores/pendingDictations';
import { prefs } from '../../stores/prefs';
import { useServers } from '../../stores/servers';
import { ensureAiConsent, hasAiConsent } from '../aiConsent/aiConsent';
import { dropDictation } from '../ditado/dictationAudio';
import { useDictationOrganization } from '../ditado/dictationOrganization';
import { organizationIssue } from '../ditado/dictationPieces';
import type { SpokenText } from './useHomeDictation';

const SCREEN = 'create';
// O form remonta ao trocar de máquina e o app pode ser encerrado: o texto do campo vai junto, e fica em disco.
const TEXT_KEY = 'create.text.v1';
const DICTATED_KEY = 'create.dictated.v1';
/** O texto e os ditados dele. Os áudios moram no registro de ditados: aqui ficam só o trecho e as versões. */
export type CreateField = Omit<DictatedText, 'recordings'>;
const EMPTY: CreateField = { text: '' };

function stored(): CreateField {
  let text = '';
  try {
    text = prefs.getString(TEXT_KEY) ?? '';
    const { spans, dictations } = dictatedSchema.parse(JSON.parse(prefs.getString(DICTATED_KEY) ?? '{}'));
    return { text, spans, dictations };
  } catch { return { text }; }
}
const carried = { field: stored() };

/** Falso = o campo só existe na memória. */
function carry(field: CreateField): boolean {
  carried.field = field;
  const { text, spans, dictations } = field;
  try {
    prefs.set(TEXT_KEY, text);
    if (spans || dictations?.length) prefs.set(DICTATED_KEY, JSON.stringify({ spans, dictations }));
    else if (prefs.getString(DICTATED_KEY) !== undefined) prefs.remove(DICTATED_KEY);
  } catch { return false; }
  return true;
}
export function _resetCarriedForTests(): void { carry(EMPTY); }

const itemsHere = () => deliveredDictations(usePendingDictations.getState(), SCREEN);

/** O campo da nova conversa com os ditados que estão nele. `onCursor`: a troca de versão põe o cursor no fim do trecho. */
export function useDictatedField(server: Server, onCursor: (at: number) => void) {
  const { theme } = useUnistyles();
  const [field, setField] = useState(carried.field);
  const ref = useRef(field);
  const [playing, setPlaying] = useState<string | null>(null);
  const [heard, setHeard] = useState<string | null>(null);
  const [removing, setRemoving] = useState<string | null>(null);
  const [removed, setRemovedState] = useState<{ id: string; before: CreateField; number: number | null; withText: boolean } | null>(null);
  const removedRef = useRef(removed);
  const [revising, setRevising] = useState(false);
  const [error, setError] = useState('');
  // A versão que volta depois do envio, ou de a tela fechar, não serve mais.
  const request = useRef(0);

  /** Sem volta a partir daqui: só agora o áudio tirado sai do disco. */
  const setRemoved = useCallback((next: typeof removed, restored = false) => {
    const last = removedRef.current;
    removedRef.current = next;
    setRemovedState(next);
    if (last && !restored) dropDictation(last.id);
  }, []);
  useEffect(() => () => {
    request.current++;
    if (removedRef.current) { dropDictation(removedRef.current.id); removedRef.current = null; }
  }, []);

  const put = useCallback((next: CreateField) => {
    if (next.text !== ref.current.text) {
      setRemoving(null);
      setRemoved(null);
      setError('');
    }
    ref.current = next;
    setField(next);
    return carry(next);
  }, [setRemoved]);
  /** Edição da pessoa. Falso = o texto só existe na memória. */
  const setText = useCallback((next: string | ((current: string) => string)): boolean =>
    put(editedDictated(ref.current, typeof next === 'function' ? next(ref.current.text) : next)), [put]);

  const all = usePendingDictations((s) => s.items);
  const attempts = useNewConversation((s) => s.attempts);
  const audios = useMemo(() => {
    const inCreation = recordingsInCreation(attempts);
    const here = deliveredDictations({ items: all }, SCREEN)
      .filter((x) => x.id !== removed?.id && (!inCreation.has(x.id) || field.dictations?.some((d) => d.id === x.id)));
    const known = { recordings: here, dictations: field.dictations };
    return here.map(({ id, uri, durationMs }) => ({ id, uri, durationMs, number: dictationNumber(known, id) })).sort((a, b) => a.number - b.number);
  }, [all, attempts, removed, field.dictations]);

  const segments = segmentsOf(field);
  const organizationOff = useDictationOrganization(server) === 'off';
  const switchable = organizationOff ? null : switchableDictation(segments, field.dictations, heard);
  const marks = useMemo(() => dictationMarks(field.text, segments, removing, playing, theme.tokens), [field.text, segments, removing, playing, theme]);

  /** O ditado que acabou entra no fim do campo. Falso = não foi ao disco, e o campo ficou como estava. */
  const add = useCallback((text: string, spoken: SpokenText): boolean => {
    const before = ref.current;
    if (put(withDictation({ ...before, recordings: itemsHere() }, { ...spoken, text }))) return true;
    put(before);
    return false;
  }, [put]);

  const remove = useCallback((id: string, withText: boolean, number: number | null) => {
    const before = ref.current;
    if (!put(withoutDictation(before, id, withText))) { put(before); setError(m.draft_write_error()); return; }
    setPlaying(null);
    setRemoving(null);
    setRemoved({ id, before, number, withText });
  }, [put, setRemoved]);
  const undoRemove = useCallback(() => {
    const last = removedRef.current;
    if (!last) return;
    setRemoved(null, true);
    if (!put(last.before)) setError(m.draft_write_error());
  }, [put, setRemoved]);

  const changeVersion = useCallback(async (id: string, version: string) => {
    if (revising) return;
    const asked = intactDictation(ref.current, id);
    if (!asked) { setError(m.native_dictation_draft_changed()); return; }
    let next = { text: asked.info.versions[version] ?? '', applied: version, aviso: '' };
    if (asked.info.versions[version] === undefined) {
      if (!hasAiConsent() && !(await ensureAiConsent())) return;
      const asking = ++request.current;
      // A máquina que transcreveu: é a chave dela que organiza.
      const from = itemsHere().find((x) => x.id === id)?.serverId;
      setRevising(true);
      setError('');
      try {
        next = await makeDictationVersion(asked.info.raw, version, useServers.getState().servers.find((s) => s.id === from) ?? server);
        if (asking !== request.current) return;
        if (!next.text) { setError(m.composer_transcricao_vazia()); return; }
      } catch (e) {
        if (asking === request.current) setError(organizationIssue(e));
        return;
      } finally { setRevising(false); }
    }
    // De novo: a limpeza leva segundos, e o campo continua aberto nela.
    const current = intactDictation(ref.current, id);
    if (!current) { setError(m.native_dictation_draft_changed()); return; }
    if (!put(withDictationVersion(ref.current, id, next.applied, next.text))) setError(m.draft_write_error());
    else if (next.aviso) setError(next.aviso);
    onCursor(current.segment.start + next.text.length);
  }, [revising, server, put, onCursor]);

  /** O que vai com a mensagem que cria a conversa; a versão pedida antes dela não entra mais. */
  const take = () => {
    request.current++;
    setRemoving(null);
    setPlaying(null);
    setRemoved(null);
    const { text, spans, dictations } = ref.current;
    return { text, dictated: audios.length || spans ? { spans, dictations, recordings: audios.map(({ id }) => ({ id })) } : undefined };
  };

  return {
    text: field.text, ref, setText, put, add, take, error, audios, segments, switchable, marks, playing, removing, setRemoving,
    removed, remove, undoRemove, revising, changeVersion,
    play: (id: string) => { setPlaying(id); setHeard(id); },
    stop: (id: string) => setPlaying((current) => (current === id ? null : current)),
    /** Sai do disco e continua à vista: outro lugar já guarda este texto. `after`: o que o próximo campo mostra. */
    forget: (after: CreateField = EMPTY) => { carry(EMPTY); carried.field = after; },
    clear: () => { put(EMPTY); },
    save: () => { carry(ref.current); },
  };
}
