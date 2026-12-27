import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { Keyboard } from 'react-native';
import {
  formataErro, insertSessionMention, mentionQueryAt, modelMentionGroups, modelRefFrom, modelRefSpans, removeSessionMention, searchFiles,
  type ModelMention, type RankedSessionMention,
} from '@hangar/core';
import { useIdentities } from '../features/pair/identities';
import { useAgentModels } from '../stores/agentModels';
import { addModelContextRef, addSessionContextRef, contextRefsSnapshot, type DraftContextRef } from '../stores/contextRefs';
import { useServers } from '../stores/servers';
import { useSessionMentionCandidates, type FileMentionState } from './SessionMentionSuggest';

type SessionDraftRef = Extract<DraftContextRef, { kind: 'session' }>;
const FOCUS_MOVE_MS = 200;

/**
 * Se a pessoa está escrevendo no campo: só então as sugestões cobrem a conversa. Quem fecha é o teclado da tela, ou outro
 * campo que ficou com ele: com mouse e teclado físico, escolher uma linha tira o foco daqui antes do clique. No Android o
 * voltar fecha o teclado e deixa o foco, e reabri-lo não avisa o campo.
 */
export function useWriting(): [writing: boolean, setAtField: (at: boolean) => void] {
  const [writing, setWriting] = useState(false);
  const atField = useRef(false);
  const leaving = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => {
    const subs = [
      Keyboard.addListener('keyboardDidHide', () => setWriting(false)),
      Keyboard.addListener('keyboardDidShow', () => setWriting(atField.current)),
    ];
    return () => { clearTimeout(leaving.current); subs.forEach((sub) => sub.remove()); };
  }, []);
  const setAtField = useCallback((at: boolean) => {
    atField.current = at;
    clearTimeout(leaving.current);
    if (at) setWriting(true);
    else leaving.current = setTimeout(() => { if (Keyboard.isVisible()) setWriting(false); }, FOCUS_MOVE_MS);
  }, []);
  return [writing, setAtField];
}

const NO_FILES: FileMentionState = { paths: [], loading: false, error: '' };

const heldSessions = (refsKey: string) => contextRefsSnapshot(refsKey)
  .filter((r): r is SessionDraftRef => r.kind === 'session')
  .map((r) => ({ token: r.token, target: r.target, name: r.name, machine: r.machine || null, machine_label: r.machineLabel || null }));

/**
 * O `@` de um campo de mensagem: sessões vivas, modelos e arquivos do projeto. Sem `session` a conversa ainda vai nascer,
 * talvez noutra máquina: não há onde buscar arquivo, e cada menção leva a máquina de onde veio (`refsSeenFrom` acerta o alvo no envio).
 */
export function useFieldMentions({ serverId, session, refsKey, text, caret, off, readText, replaceText }: {
  serverId: string;
  session?: string;
  refsKey: string;
  text: string;
  /** Posição do cursor; -1 com um trecho selecionado. */
  caret: number;
  off: boolean;
  /** O texto de agora: a escolha pode chegar antes do próximo desenho. */
  readText: () => string;
  replaceText: (next: string, cursor?: number) => void;
}) {
  const match = useMemo(() => (off ? null : mentionQueryAt(text, caret)), [off, text, caret]);
  const query = match?.query ?? null;
  const servers = useServers((s) => s.servers);
  const host = useMemo(() => servers.find((x) => x.id === serverId) ?? null, [servers, serverId]);
  const { identities, loading: unidentified } = useIdentities(query !== null ? servers : []);
  const { sessions, offlineMachines, loading } = useSessionMentionCandidates({
    hostServerId: session ? serverId : null,
    identities,
    excludeSessionName: session,
    allowRemote: !host?.invite,
    targetServerId: session ? undefined : serverId,
    query,
  });

  const [files, setFiles] = useState<FileMentionState>(NO_FILES);
  useEffect(() => {
    const q = query?.trim() ?? '';
    if (!session || !q || !host) {
      setFiles(NO_FILES);
      return;
    }
    let cancelled = false;
    setFiles((prev) => ({ ...prev, loading: true, error: '' }));
    const timer = setTimeout(() => {
      searchFiles(session, q, 'names', host)
        .then((res) => {
          if (cancelled) return;
          setFiles({ paths: (res.hits ?? []).slice(0, 8).map((h) => h.path), loading: false, error: '' });
        })
        .catch((err) => {
          if (cancelled) return;
          setFiles({ paths: [], loading: false, error: formataErro(err) ?? '' });
        });
    }, 150);
    return () => { cancelled = true; clearTimeout(timer); };
  }, [query, host, session]);

  const models = useAgentModels(host, query !== null);
  const modelGroups = useMemo(() => {
    const { agents = [], loading: reading = [], failed = [] } = models?.data ?? {};
    return modelMentionGroups(agents, query ?? '', [...reading, ...failed]);
  }, [models?.data, query]);

  const insertToken = useCallback((token: string) => {
    if (!match) return;
    const current = readText();
    const after = current.slice(match.end);
    replaceText(`${current.slice(0, match.start)}${token}${after.startsWith(' ') ? '' : ' '}${after}`, match.start + token.length + 1);
  }, [match, readText, replaceText]);

  // Escolher um modelo chama um subagente nele.
  const onPickModel = useCallback((choice: ModelMention) => {
    const ref = modelRefFrom(choice, contextRefsSnapshot(refsKey));
    insertToken(ref.token);
    addModelContextRef(refsKey, session ? ref : { ...ref, serverId });
  }, [insertToken, refsKey, session, serverId]);

  const onPickSession = useCallback((candidate: RankedSessionMention) => {
    if (!match) return;
    const inserted = insertSessionMention(readText(), match, candidate, heldSessions(refsKey));
    if (inserted.limited || !inserted.mention) return;
    replaceText(inserted.text, inserted.cursor);
    addSessionContextRef(refsKey, {
      kind: 'session',
      target: candidate.target,
      name: candidate.name,
      machine: candidate.machine ?? '',
      machineLabel: inserted.mention.machine_label ?? '',
      token: inserted.mention.token,
      comment: '',
      ...(session ? {} : { serverId: candidate.serverId }),
    });
  }, [match, refsKey, readText, replaceText, session]);

  const onPickFile = useCallback((path: string) => insertToken(path.includes(' ') ? `@"${path}"` : `@${path}`), [insertToken]);

  const removeModel = useCallback((ref: DraftContextRef) => {
    const before = readText();
    let next = before;
    // De trás para a frente: tirar um trecho não desloca os de antes.
    for (const span of modelRefSpans(next, contextRefsSnapshot(refsKey)).reverse()) {
      if (span.ref.draftId !== ref.draftId) continue;
      next = next.slice(0, span.start) + next.slice(next[span.end] === ' ' ? span.end + 1 : span.end);
    }
    if (next !== before) replaceText(next);
  }, [refsKey, readText, replaceText]);

  const removeSessionToken = useCallback((token: string) => {
    if (!token) return;
    const all = heldSessions(refsKey).filter((r) => r.token);
    const target = all.find((r) => r.token === token)?.target ?? token;
    const list = all.some((r) => r.target === target) ? all : [...all, { token, target, name: target, machine: null, machine_label: null }];
    const before = readText();
    const next = removeSessionMention(before, list, target).text;
    if (next !== before) replaceText(next);
  }, [refsKey, readText, replaceText]);

  return {
    /** As props do `SessionMentionSuggest`. */
    list: { query, sessions, loading: loading || (!session && unidentified.size > 0), offlineMachines, files: session ? files : undefined, models, modelGroups, onPickSession, onPickFile, onPickModel },
    removeModel,
    removeSessionToken,
  };
}
