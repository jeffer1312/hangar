import { useCallback, useMemo, useRef, type SetStateAction } from 'react';
import { create } from 'zustand';
import type { Server } from '@hangar/core';

// Estado das páginas de configuração fora do ciclo de abrir e sair da tela, como o store de plugins: sair e
// voltar mostra a ação em curso, o resultado, o erro e o texto digitado. Senha, código, chave, token e cookie
// não entram aqui: ficam no useState e somem com a tela.

/** O servidor inteiro na chave: trocar token ou endereço é outro servidor, e a página começa do zero. */
export const serverScope = (s: Server) => `${s.id}|${s.baseUrl}|${s.token}`;
/** Página de várias máquinas: a lista é o escopo. */
export const serversScope = (list: Server[]) => list.map(serverScope).join('\n');

const SEP = '\u0000';
// Separa no escopo a vez da conexão (`epoch`): a troca de servidor invalida até a página que estava fechada.
const MARK = '\u0001';

interface KeptStore { values: Record<string, unknown>; epoch: number }
const useKeptStore = create<KeptStore>(() => ({ values: {}, epoch: 0 }));
// Escopo em vigor de cada página; resposta atrasada de outro servidor não escreve por cima.
const scopes = new Map<string, string>();
// Quantas vezes a página trocou de escopo: o pedido de antes de A→B→A não vale na volta a A.
const entries = new Map<string, number>();
const turns = new Map<string, number>();
const onSwitch = new Map<string, () => void>();

function parse(key: string): [page: string, scope: string] {
  const [page = '', scope = ''] = key.split(SEP);
  return [page, scope];
}

const withEpoch = (scope: string, epoch = useKeptStore.getState().epoch) => `${epoch}${MARK}${scope}`;
// Chave crua (sem o construtor daqui) não tem vez de conexão a conferir.
const stale = (scope: string) => scope.includes(MARK) && !scope.startsWith(withEpoch(''));

function enter(page: string, scope: string) {
  const was = scopes.get(page);
  if (was === scope) return;
  scopes.set(page, scope);
  entries.set(page, (entries.get(page) ?? 0) + 1);
  if (was === undefined) return;
  // Fora do render: só some o que era do servidor anterior, que ninguém mais lê.
  queueMicrotask(() => keptClear(`${page}${SEP}${was}${SEP}`));
}

/** Esquece as chaves que começam por `prefix`: folha fechada pela pessoa, rascunho descartado. */
export function keptClear(prefix: string): void {
  const values = useKeptStore.getState().values;
  if (!Object.keys(values).some((k) => k.startsWith(prefix))) return;
  useKeptStore.setState({ values: Object.fromEntries(Object.entries(values).filter(([k]) => !k.startsWith(prefix))) });
}

/** Abre a página no escopo do servidor e devolve o construtor das chaves dela. Trocar de escopo zera a página. */
export function useKeptPage(page: string, scope: string): (field: string) => string {
  const full = withEpoch(scope, useKeptStore((s) => s.epoch));
  enter(page, full);
  return useMemo(() => (field: string) => `${page}${SEP}${full}${SEP}${field}`, [page, full]);
}

/** Chave fora de componente (trabalho assíncrono, store). */
export function keptKey(page: string, scope: string, field: string): string {
  return `${page}${SEP}${withEpoch(scope)}${SEP}${field}`;
}

/** Trabalho que a troca de servidor encerra, mesmo com a tela já fechada (login em curso). `null` desfaz; o retorno
 *  desfaz só se ninguém tiver posto outro no lugar. */
export function keptOnServerSwitch(id: string, fn: (() => void) | null): () => void {
  if (!fn) { onSwitch.delete(id); return () => {}; }
  onSwitch.set(id, fn);
  return () => { if (onSwitch.get(id) === fn) onSwitch.delete(id); };
}

/** O servidor ativo mudou sem a pessoa escolher outro (máquina adicionada ou removida, convite): o que ficou de pé no
 *  anterior é encerrado. As páginas já guardam por servidor; a próxima troca pela pessoa as zera. */
export function keptServerLeft(): void {
  const pending = [...onSwitch.values()];
  onSwitch.clear();
  for (const fn of pending) fn();
}

/** O servidor ativo mudou: toda página começa do zero, aberta ou não, e o que ficou de pé no anterior é encerrado. */
export function keptServerSwitched(): void {
  // Antes de zerar: quem encerra ainda lê o que guardou.
  keptServerLeft();
  scopes.clear();
  useKeptStore.setState((s) => ({ values: {}, epoch: s.epoch + 1 }));
}

export function keptGet<T>(key: string, initial: T): T {
  const values = useKeptStore.getState().values;
  return key in values ? values[key] as T : initial;
}

export function keptSet<T>(key: string, next: SetStateAction<T>, initial?: T): void {
  const [page, scope] = parse(key);
  const current = scopes.get(page);
  // Resposta de um servidor que a página já trocou: descartada.
  if (stale(scope) || (current !== undefined && current !== scope)) return;
  if (current === undefined) scopes.set(page, scope);
  const values = useKeptStore.getState().values;
  const prev = (key in values ? values[key] : initial) as T;
  const value = typeof next === 'function' ? (next as (p: T) => T)(prev) : next;
  if (key in values && Object.is(values[key], value)) return;
  useKeptStore.setState({ values: { ...values, [key]: value } });
}

/** Como o useState, mas o valor sobrevive à tela. O setter escreve mesmo com a tela fechada: é de propósito. */
export function useKept<T>(key: string, initial: T): [T, (next: SetStateAction<T>) => void] {
  // O seletor não pode devolver o `initial` (objeto novo a cada render faz o useSyncExternalStore girar).
  const has = useKeptStore((s) => key in s.values);
  const stored = useKeptStore((s) => s.values[key]);
  const initialRef = useRef(initial);
  initialRef.current = initial;
  const set = useCallback((next: SetStateAction<T>) => keptSet(key, next, initialRef.current), [key]);
  return [has ? stored as T : initial, set];
}

/** Abre a vez de um pedido: o `current()` de um pedido mais antigo passa a dar falso. Sobrevive à tela, como o resultado. */
export function keptTurn(key: string): () => boolean {
  const n = (turns.get(key) ?? 0) + 1;
  turns.set(key, n);
  const [page, scope] = parse(key);
  const entry = entries.get(page);
  return () => turns.get(key) === n && !stale(scope) && (scopes.get(page) ?? scope) === scope && entries.get(page) === entry;
}

/** A vez em curso, sem abrir outra: o `current()` dá falso quando um pedido mais novo começa. */
export function keptSince(key: string): () => boolean {
  const n = turns.get(key) ?? 0;
  const [page, scope] = parse(key);
  const entry = entries.get(page);
  return () => (turns.get(key) ?? 0) === n && !stale(scope) && (scopes.get(page) ?? scope) === scope && entries.get(page) === entry;
}

/** Só para testes: esquece tudo. */
export function resetKept(): void {
  scopes.clear();
  entries.clear();
  turns.clear();
  onSwitch.clear();
  useKeptStore.setState({ values: {} });
}
