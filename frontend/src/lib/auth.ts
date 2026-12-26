// Multi-servidor: o app guarda N backends (casa, trabalho, ...) e troca entre eles. Cada server
// guarda baseUrl ABSOLUTO (origin) + token. O ativo decide pra quem os requests vão. API usa
// header Bearer (cross-origin OK via CORS); SSE same-origin usa cookie, cross-origin usa ?token.

import { normalizeBaseUrl } from './url';
import * as m from '../paraglide/messages';
import { type Server, type InviteRedeemResult, type LanInfo, serverColor, registrarDiag, baseOf, esquecerRota } from '@hangar/core';
export { serverColor };
export type { Server };

const SERVERS_KEY = 'cp_servers';
const ACTIVE_KEY = 'cp_active';
// Lista que não abriu, guardada inteira quando uma nova toma o lugar: os tokens só existem ali.
const UNREAD_KEY = 'cp_servers_unread';
// Chaves legadas do modelo single-server: migradas pra lista uma vez.
const LEGACY_BASE = 'cp_base_url';
const LEGACY_TOKEN = 'cp_token';

const norm = (u: string) => u.replace(/\/+$/, '');

// `null` = o que está gravado não é uma lista legível.
function readList(key: string): unknown[] | null {
  const raw = localStorage.getItem(key);
  if (!raw) return [];
  try {
    const arr: unknown = JSON.parse(raw);
    return Array.isArray(arr) ? arr : null;
  } catch {
    return null;
  }
}

// O campo que impede de ler a máquina guardada; `null` quando ela serve.
function badField(raw: unknown): string | null {
  const s = raw as Partial<Server> | null;
  if (!s?.id) return 'id';
  if (typeof s.token !== 'string') return 'token';
  return typeof s.baseUrl === 'string' ? null : 'baseUrl';
}

const isServer = (raw: unknown): raw is Server => badField(raw) === null;

// Máquinas guardadas que não se leem: qual é e o campo, nunca o valor.
export function unreadServers(): { label: string; field: string }[] {
  return (readList(SERVERS_KEY) ?? []).flatMap((raw) => {
    const field = badField(raw);
    if (!field) return [];
    const { label, baseUrl } = (raw ?? {}) as Partial<Server>;
    const name = [label, baseUrl].find((v) => typeof v === 'string' && v) ?? m.native_saved_machine_unnamed();
    return [{ label: name, field }];
  });
}

// O que já foi ao diário: a lista é relida o tempo todo, e o registro sai uma vez por problema.
let loggedUnread = '';
function logUnread(stored: unknown[] | null): void {
  const fields = stored ? stored.map(badField).filter(Boolean).join(', ') : '?';
  if (fields === loggedUnread) return;
  // Antes de registrar: o diário também lê a lista de máquinas.
  loggedUnread = fields;
  if (fields) {
    registrarDiag({ evento: 'servidores.cofre_falhou', nivel: 'erro', tela: 'servidores',
      codigo: 'servers_vault_corrupt', operacao: stored ? 'schema' : 'parse', detalhe: fields });
  }
}

function readServers(): Server[] {
  const stored = readList(SERVERS_KEY);
  logUnread(stored);
  return (stored ?? []).filter(isServer);
}

// O que não se lê volta ao armazenamento em toda gravação; só sai o do endereço `readded`, adicionado de novo e
// já respondendo.
function writeServers(list: Server[], readded?: string): void {
  const stored = readList(SERVERS_KEY);
  const unread = (stored ?? []).filter((raw) => {
    if (isServer(raw)) return false;
    const base = (raw as Partial<Server> | null)?.baseUrl;
    return readded === undefined || typeof base !== 'string' || norm(base) !== norm(readded);
  });
  if (!stored) {
    localStorage.setItem(UNREAD_KEY, JSON.stringify([...(readList(UNREAD_KEY) ?? []), localStorage.getItem(SERVERS_KEY)]));
  }
  localStorage.setItem(SERVERS_KEY, JSON.stringify([...list, ...unread]));
}

// Listeners de mutacao local: o sync empurra pro hub, as views reconciliam seus streams SSE. E
// multi-listener de proposito — com um slot unico o 2o consumidor clobberava o 1o calado. Devolve o
// unsubscribe: quem registra por montagem (ou re-registra no relogin) TEM que chamar.
const _changed = new Set<() => void>();
export function onServersChanged(cb: () => void): () => void {
  _changed.add(cb);
  return () => {
    _changed.delete(cb);
  };
}
function notifyChanged(): void {
  // Itera uma copia: um listener que se desregistra durante o notify nao mexe na iteracao.
  for (const cb of [..._changed]) {
    // Isola por listener: sem o try, um que lanca (ex: o do Board faz `new EventSource(url)`, que
    // lanca SyntaxError com baseUrl malformado vindo do vault) abortava o loop e matava CALADO o
    // push do vault do App — a ordem e de insercao, entao quem morria dependia de timing.
    try { cb(); } catch (e) { console.error('listener de onServersChanged lancou:', e); }
  }
}

// Une a lista do hub (remote) com a local: remote tem precedencia em duplicata (mesma baseUrl
// normalizada); servers locais que o hub ainda nao tem sao acrescentados. Usado no login do sync
// pra SEMEAR no hub os servers que ja existiam so no navegador (senao nunca subiam).
export function mergeServers(remote: Server[], local: Server[]): Server[] {
  const seen = new Set(remote.map((s) => norm(s.baseUrl)));
  return [...remote, ...local.filter((s) => !seen.has(norm(s.baseUrl)))];
}

// Sobrescreve a lista inteira (hidratacao a partir do vault decifrado). Mantem o ativo se ainda
// existir, senao cai pro primeiro. NAO dispara notifyChanged (veio do hub, nao re-empurrar).
// Convite nunca vem do cofre (o token vale só no aparelho que resgatou): os daqui ficam.
export function setServers(list: Server[]): void {
  const merged = [...list.filter((s) => !s.invite), ...readServers().filter((s) => s.invite)];
  writeServers(merged);
  const active = localStorage.getItem(ACTIVE_KEY);
  if (!active || !merged.some((s) => s.id === active)) {
    if (merged[0]) localStorage.setItem(ACTIVE_KEY, merged[0].id);
    else localStorage.removeItem(ACTIVE_KEY);
  }
}

function makeId(): string {
  return 'srv-' + Math.random().toString(36).slice(2, 10);
}

function labelFor(baseUrl: string): string {
  try {
    const h = new URL(baseUrl).hostname;
    return h.split('.')[0] || h; // 1o rótulo do host (ex: jefferson-felizardo)
  } catch {
    return baseUrl || 'servidor';
  }
}

// Mesmo criterio do openSessionsStream (api.ts): so o servidor servido pela PROPRIA origem usa
// cookie; o resto vai por ?token= na URL. typeof window: auth.ts e importado em teste (env node,
// sem DOM) — sem origem conhecida nao da pra afirmar "mesma origem", entao false, que e o caminho
// conservador (cross-origin nao depende de cookie).
function isSameOrigin(baseUrl: string): boolean {
  if (typeof window === 'undefined') return false;
  return !baseUrl || baseUrl === window.location.origin;
}

function syncCookie(token: string | null): void {
  // Cookie same-origin pro SSE (EventSource não manda Authorization). Cross-origin usa ?token.
  // Max-Age de 1 ano DE PROPÓSITO: sem ele o cookie é de sessão e morre quando o navegador fecha.
  // O token continua no localStorage, então as chamadas REST (que mandam Authorization) seguem
  // funcionando e o app PARECE são — só o SSE volta 401, e a lista de sessões fica vazia.
  // Em https o nome leva `__Host-`: o navegador não deixa outra máquina do mesmo site gravar um igual.
  // Secure só em https: em http de LAN o navegador recusaria o cookie inteiro.
  const https = window.location.protocol === 'https:';
  const name = https ? '__Host-cp_token' : 'cp_token';
  const secure = https ? '; Secure' : '';
  if (token) document.cookie = `${name}=${token}; path=/; SameSite=Lax; Max-Age=31536000${secure}`;
  else document.cookie = `${name}=; path=/; expires=Thu, 01 Jan 1970 00:00:00 GMT${secure}`;
  // O `cp_token` de antes do prefixo ficaria um ano no navegador sem servir para nada.
  if (https) document.cookie = 'cp_token=; path=/; expires=Thu, 01 Jan 1970 00:00:00 GMT';
}

// Cookie é por HOST (localhost e 127.0.0.1 são hosts diferentes) e morria ao fechar o navegador.
// Como só addServer/selectServer o escreviam, bastava abrir o app pela outra URL — ou reabrir o
// navegador — pra ficar com token no localStorage e sem cookie: REST 200, SSE 401, tela sem
// sessões. Reescrever no boot resolve os dois casos e é idempotente.
export function ensureCookie(): void {
  if (typeof document === 'undefined') return;
  cookieDaOrigem();
}

// O cookie é do servidor da PRÓPRIA ORIGEM — não do ativo. São coisas diferentes: o app fala com
// vários backends ao mesmo tempo, o remoto autentica o SSE por `?token=` na URL e só o da origem
// depende do cookie. Amarrar o cookie ao ATIVO fazia duas bobagens: com um remoto ativo, gravava a
// chave de OUTRA máquina no cookie desta origem (e agora, com Max-Age de um ano, ela ficaria lá);
// e trocar pro remoto apagava o cookie de que o stream do servidor local ainda precisava.
// Nenhum servidor na origem → limpa, em vez de deixar sobra de um ativo anterior.
function cookieDaOrigem(): void {
  const s = servidorDaOrigem();
  syncCookie(s ? s.token : null);
}

// O servidor da PRÓPRIA ORIGEM (a máquina que serviu esta página), independente de qual está ATIVO.
// Nem tudo no app fala com o ativo: o cookie do SSE é desta origem, e as coisas do desktop
// (paleta do papel de parede, o próprio papel de parede) são da máquina onde a janela está aberta —
// pedir isso pro servidor ativo dá 403 (a rota é só loopback) e a opção some da Aparência assim que
// o usuário troca pra outra máquina. Sem servidor na origem (página vinda de uma VPS) → null, e
// quem pergunta trata como "não tem".
export function servidorDaOrigem(): Server | null {
  return readServers().find((x) => isSameOrigin(x.baseUrl)) ?? null;
}

// Migração single-server -> multi (uma vez). baseUrl vazio vira o origin atual (absoluto) pra
// não ficar ambíguo quando o app for carregado de outra origem.
function migrate(): void {
  if (localStorage.getItem(SERVERS_KEY)) return;
  const token = localStorage.getItem(LEGACY_TOKEN);
  if (!token) return;
  const base = localStorage.getItem(LEGACY_BASE) || window.location.origin;
  const s: Server = { id: makeId(), label: labelFor(base), baseUrl: base, token };
  writeServers([s]);
  localStorage.setItem(ACTIVE_KEY, s.id);
}
migrate();

// Entradas de par externo montadas a partir de `/api/external-pairs`: vivem só na memória (o token
// é do par, refeito a cada leitura) e nunca passam por writeServers.
let ephemeral: Server[] = [];

export function setEphemeralServers(list: Server[]): void {
  if (JSON.stringify(list) === JSON.stringify(ephemeral)) return;
  ephemeral = list;
  notifyChanged();
}

// Gravadas + temporárias: quem resolve um id para chamar o servidor (chat, ações da linha).
export function findServer(id: string): Server | undefined {
  return readServers().find((s) => s.id === id) ?? ephemeral.find((s) => s.id === id);
}

function activeServer(): Server | null {
  const id = localStorage.getItem(ACTIVE_KEY);
  const list = readServers();
  return list.find((s) => s.id === id) ?? ephemeral.find((s) => s.id === id) ?? list[0] ?? null;
}

// Só as LIGADAS: máquina desligada na tela de Servidores some de todo o app (sessões, custos,
// uso, seletores). Quem precisa dela também usa listAllServers.
export function listServers(): Server[] {
  return [...readServers().filter((s) => !s.disabled), ...ephemeral];
}

// Todas, desligadas inclusive: a tela de Servidores (para religar), o sync (o cofre não pode
// perder a entrada) e quem regrava a lista inteira.
export function listAllServers(): Server[] {
  return readServers();
}

// As máquinas desta pessoa: sem os convites. Toda tela que fala com o servidor inteiro (custos,
// uso, arquivo, configuração, criar sessão, push) usa esta.
export function listOwnServers(): Server[] {
  return listServers().filter((s) => !s.invite);
}

export function isActiveInvite(): boolean {
  return activeServer()?.invite === true;
}

// Sempre uma entrada nova: dois convites do mesmo dono têm o mesmo endereço e tokens diferentes.
export function addInviteServer(r: InviteRedeemResult): string {
  const id = makeId();
  writeServers([...readServers(), {
    id, label: m.convite_rotulo({ dono: r.owner }), baseUrl: normalizeBaseUrl(r.address), token: r.token, invite: true,
  }]);
  if (!localStorage.getItem(ACTIVE_KEY)) localStorage.setItem(ACTIVE_KEY, id);
  notifyChanged();
  return id;
}

export function markInviteEnded(id: string | null): void {
  if (!id) return;
  const list = readServers();
  const i = list.findIndex((s) => s.id === id && s.invite);
  if (i < 0 || list[i].inviteEnded) return;
  list[i] = { ...list[i], inviteEnded: true };
  writeServers(list);
  notifyChanged();
}

export function setServerDisabled(id: string, disabled: boolean): boolean {
  const list = readServers();
  const i = list.findIndex((s) => s.id === id);
  if (i < 0) return false;
  const { disabled: _antes, ...resto } = list[i];
  list[i] = disabled ? { ...resto, disabled: true } : resto;
  writeServers(list);
  notifyChanged();
  return true;
}

export function rememberLan(id: string, lan: LanInfo): void {
  const list = readServers();
  const i = list.findIndex((s) => s.id === id);
  if (i < 0) return;
  list[i] = { ...list[i], lan };
  writeServers(list);
  notifyChanged();
}

export function getActiveId(): string | null {
  return activeServer()?.id ?? null;
}

export function getBaseUrl(): string {
  return activeServer()?.baseUrl ?? '';
}

/** Endereço por onde as chamadas ao ativo saem: a rede local quando ela responde. */
export function getRouteBaseUrl(): string {
  const s = activeServer();
  return s ? baseOf(s) : '';
}

export function getToken(): string | null {
  return activeServer()?.token ?? null;
}

export function isAuthenticated(): boolean {
  return activeServer() !== null;
}

// Adiciona (ou atualiza por baseUrl normalizado) um servidor e o torna ATIVO. Não sobrescreve os
// outros. Devolve {id, existed} pra quem chama poder fazer rollback.
export function addServer(
  baseUrl: string,
  token: string,
  label?: string,
  // `ativar: false` = cadastro pela tela de Servidores: entra na lista sem virar o servidor
  // ativo — o app não pode pular pra máquina nova no meio da configuração de outra.
  // `confirmada: false` = a máquina ainda não respondeu: a ilegível do mesmo endereço fica guardada.
  { ativar = true, confirmada = true }: { ativar?: boolean; confirmada?: boolean } = {},
): { id: string; existed: boolean } {
  baseUrl = normalizeBaseUrl(baseUrl);
  const list = readServers();
  const i = list.findIndex((s) => !s.invite && norm(s.baseUrl) === norm(baseUrl));
  let id: string;
  let existed: boolean;
  if (i >= 0) {
    id = list[i].id;
    existed = true;
    // Adicionar de novo (login, QR, token informado) é pedir para ver: religa a entrada desligada.
    const { disabled: _desligada, ...entrada } = list[i];
    list[i] = { ...entrada, token, label: label ?? list[i].label };
  } else {
    id = makeId();
    existed = false;
    list.push({ id, label: label ?? labelFor(baseUrl), baseUrl, token });
  }
  writeServers(list, confirmada ? baseUrl : undefined);
  if (ativar || !localStorage.getItem(ACTIVE_KEY)) localStorage.setItem(ACTIVE_KEY, id);
  cookieDaOrigem();
  notifyChanged();
  return { id, existed };
}

// ── Add TRANSACIONAL (round 4 → 7 → 2) ──────────────────────────────────────
// O rollback do add é SCOPED à entrada que o add tocou (rollbackAddEntry) — nunca um snapshot
// global de lista+ativo: regravar a lista inteira revertia calado mutações concorrentes. O
// snapshot completo (round 4) foi removido no round 2 por ficar sem caller de produção.

// Fila FIFO module-level (round 5): duas transações de add concorrentes (dois cliques simultâneos,
// QR + colar) viram SEQUENCIAIS — a próxima só começa depois de a anterior concluir sucesso OU
// rollback. Sem isto, o rollback da primeira desfazia o sucesso da segunda (probe de `bad`
// rejeitou depois de `good` persistir, e o rollback de `bad` apagou `good`).
let addTail: Promise<void> = Promise.resolve();

// Valida E adiciona com rollback escopado, serializado pela fila. `probe` roda DEPOIS do addServer
// (ex: getSessions) pra confirmar que o servidor responde de verdade; rejeição reverte SÓ a
// entrada que esta transação tocou (rollbackAddEntry) — servidor existente com token/label novos
// volta como estava (se nada mais mudou), servidor novo não permanece. É o ÚNICO portão de
// addServer nos callers: entrada inválida nem chega ao storage.
// Devolve { id, succeeded }; o chamador só navega/recarrega com succeeded.
export function addServerWithRollback(
  baseUrl: string,
  token: string,
  probe: () => Promise<unknown>,
  label?: string,
): Promise<{ id: string; succeeded: boolean }> {
  const run = addTail.then(() => runAddServerWithRollback(baseUrl, token, probe, label));
  // A fila sobrevive a reject: o handler de rejeição consome o erro e a próxima transação roda.
  addTail = run.then(() => undefined, () => undefined);
  return run;
}

async function runAddServerWithRollback(
  baseUrl: string,
  token: string,
  probe: () => Promise<unknown>,
  label?: string,
): Promise<{ id: string; succeeded: boolean }> {
  // Re-valida o texto de pareamento montado (base + token) ANTES de addServer — defesa em profundidade
  // por trás da validação do caller: um base/token que passaram pra cá mas não montam URL válida não
  // mutam storage nem navegam.
  const cru = baseUrl + (baseUrl.includes('?') ? '&' : '?') + 'token=' + encodeURIComponent(token);
  const pareamento = validarPareamento(cru);
  if (!pareamento) {
    registrarDiag({ evento: 'login.validacao', nivel: 'aviso', codigo: 'pareamento_invalido' });
    return { id: '', succeeded: false };
  }
  const inicio = Date.now();
  registrarDiag({ evento: 'login.iniciado', tela: 'login' }, pareamento.base);
  // Pré-estado da entrada que o add vai tocar (mesma baseUrl normalizada do addServer): null = era
  // NOVA. Só ela é revertida na falha do probe — o snapshot antigo regravava a LISTA INTEIRA e
  // revertia calado mutações concorrentes em outras entradas (remoção/troca de token durante o
  // probe pendente: outra view, sync do hub).
  const prev = readServers().find((s) => norm(s.baseUrl) === norm(pareamento.base)) ?? null;
  const prevActive = getActiveId();
  let id: string;
  try {
    id = addServer(pareamento.base, pareamento.token, label, { confirmada: false }).id;
  } catch (e) {
    registrarDiag({ evento: 'login.falhou', nivel: 'erro', tela: 'login',
      codigo: 'persistencia', ms: Date.now() - inicio }, pareamento.base);
    throw e;
  }
  // Estado EXATAMENTE como esta transação o deixou: o rollback só desfaz se a entrada ainda for
  // este escrito — uma rotação/edição CONCORRENTE na própria entrada vence (round 2).
  const escrito = readServers().find((s) => s.id === id) ?? null;
  try {
    await probe();
    const list = readServers();
    if (list.some((s) => s.id === id)) writeServers(list, pareamento.base);
    registrarDiag({ evento: 'login.concluido', tela: 'login', ms: Date.now() - inicio }, pareamento.base);
    return { id, succeeded: true };
  } catch (e) {
    const status = (e as { status?: number })?.status;
    registrarDiag({ evento: 'login.falhou', nivel: 'erro', tela: 'login', ms: Date.now() - inicio,
      codigo: status ? String(status) : 'probe_falhou' }, pareamento.base);
    rollbackAddEntry(id, prev, escrito, prevActive);
    registrarDiag({ evento: 'login.restaurado', tela: 'login' }, pareamento.base);
    throw e;
  }
}

// Rollback SCOPED (round 7/2): reverte só a entrada que o add tocou — removida se era nova, valor
// anterior se era atualização. Mutações CONCORRENTES vencem em todos os casos: entrada removida
// não ressuscita; entrada alterada (outra ou a PRÓPRIA) não é sobrescrita — o restore do valor
// anterior só roda se a entrada ainda corresponder EXATAMENTE ao que esta transação escreveu
// (fingerprint). O ativo só volta se ainda apontar pro id do add E o anterior ainda existir;
// senão o fallback de leitura escolhe — nunca aponta pra servidor removido enquanto o probe rodava.
function rollbackAddEntry(
  id: string,
  prev: Server | null,
  escrito: Server | null,
  prevActive: string | null,
): void {
  const list = readServers();
  const i = list.findIndex((s) => s.id === id);
  if (prev) {
    // Entrada EXISTENTE atualizada por esta transação: reverte só se ainda estiver como a
    // transação deixou — rotação de token na mesma entrada durante o probe não é desfeita.
    // Compara só o que a transação escreveu de CREDENCIAL (id+baseUrl+token). O label é
    // preservado: um rename concorrente durante o probe não pode impedir a reversão do token
    // que falhou (serverFingerprint inclui label e dava mismatch calado).
    const mesmaCredencial = (a: Server, b: Server) =>
      a.id === b.id && a.baseUrl === b.baseUrl && a.token === b.token;
    if (i >= 0 && escrito && mesmaCredencial(list[i], escrito)) {
      list[i] = { ...list[i], token: prev.token, baseUrl: prev.baseUrl };
    }
  } else if (i >= 0) {
    list.splice(i, 1);
  }
  writeServers(list);
  // Comparar a CHAVE CRUA, não getActiveId(): com a entrada nova fora da lista, getActiveId()
  // mascara a chave stale caindo pro list[0] — o guard nunca dispararia e o ativo ficaria
  // apontando pra um servidor que não existe mais.
  if (localStorage.getItem(ACTIVE_KEY) === id) {
    if (prevActive && list.some((s) => s.id === prevActive)) {
      localStorage.setItem(ACTIVE_KEY, prevActive);
    } else {
      localStorage.removeItem(ACTIVE_KEY);
    }
  }
  cookieDaOrigem();
  notifyChanged();
}

// Renomeia um servidor (label custom persistido). Vazio volta pro rotulo derivado da URL — nao da
// pra deixar sem nome. Nao mexe em token/baseUrl/ativo.
export function renameServer(id: string, label: string): void {
  const list = readServers();
  const i = list.findIndex((s) => s.id === id);
  if (i < 0) return;
  list[i] = { ...list[i], label: label.trim() || labelFor(list[i].baseUrl) };
  writeServers(list);
  notifyChanged();
}

// Atualiza token e/ou baseUrl de um servidor JA cadastrado, PRESERVANDO id e label. Sem isto, o
// unico jeito de trocar um token era remover + re-parear: perdia o label custom e a posicao na
// lista, e com 4 servidores rotacionar o CP_AUTH_TOKEN virava uma tarde de recadastro.
// Devolve false quando o id nao existe (mesma convencao do selectServer) pra UI poder avisar.
export function updateServer(id: string, patch: { token?: string; baseUrl?: string }): boolean {
  const list = readServers();
  const i = list.findIndex((s) => s.id === id);
  if (i < 0) return false;
  // Campo vazio = "nao mexe neste", nao "apaga": um token em branco desautenticaria o servidor
  // silenciosamente, e o formulario tem os dois campos.
  const token = patch.token?.trim() || list[i].token;
  const baseUrl = patch.baseUrl?.trim() ? normalizeBaseUrl(patch.baseUrl) : list[i].baseUrl;
  if (baseUrl !== list[i].baseUrl || token !== list[i].token) {
    // Outro endereço ou token pode ser outra máquina: a rede local aprendida não vale mais.
    const { lan: _lan, ...resto } = list[i];
    list[i] = { ...resto, token, baseUrl };
    esquecerRota(id);
  }
  writeServers(list);
  // Cookie: ATIVO **ou** SAME-ORIGIN. O renameServer nao precisa disto (label nao autentica), mas
  // token sim — sem o resync, trocar o token gravava no storage e seguia mandando o ANTIGO.
  // O "ou same-origin" nao e zelo: openSessionsStream autentica o servidor same-origin PELO COOKIE
  // (withCredentials) e o cross-origin por ?token= na URL. So com "ativo", trocar o token do
  // servidor que HOSPEDA o PWA enquanto outro esta ativo atualizava o storage, e o reconnect
  // reabria o SSE dele com o cookie VELHO — justo o servidor que esta feature existe pra consertar.
  cookieDaOrigem();
  notifyChanged();
  return true;
}

export interface PareamentoValido {
  base: string;    // origin do backend (ou ?api=); '' quando token cru (só com aceitarTokenCru)
  token: string;
}

// Validação ESTRITA de texto de pareamento (manual e QR — uma função só, round 4 da 4b): a base
// precisa ser absoluta com hostname e protocolo http/https (htp://, ftp:// e api vazia caem fora),
// o token não pode ser vazio nem conter whitespace, nenhum parâmetro pode vir duplicado (token/api)
// e uma URL sem ?token= é recusada. Com `aceitarTokenCru` — USO EXCLUSIVO do ServerManager.saveToken
// — aceita um token cru (não vazio e sem whitespace) quando o texto NÃO é URL. Devolve null sem
// tocar storage.
export function validarPareamento(
  texto: string,
  opts?: { aceitarTokenCru?: boolean },
): PareamentoValido | null {
  const cru = texto.trim();
  if (!cru) return null;

  // Token cru (não é URL): só com a opção explícita, e sem whitespace interno.
  if (!cru.includes('://')) {
    if (!opts?.aceitarTokenCru) return null;
    if (/\s/.test(cru)) return null;
    return { base: '', token: cru };
  }

  let url: URL;
  try { url = new URL(cru); } catch { return null; }
  if ((url.protocol !== 'http:' && url.protocol !== 'https:') || !url.hostname) return null;

  // EXATAMENTE um token, não vazio, sem whitespace (getAll pega duplicatas; `+` decodifica pra espaço).
  const tokens = url.searchParams.getAll('token');
  if (tokens.length !== 1) return null;
  const token = tokens[0];
  if (!token || /\s/.test(token)) return null;

  // api ausente OU exatamente uma URL http/https com hostname e sem whitespace.
  const apis = url.searchParams.getAll('api');
  if (apis.length > 1) return null;
  let base = url.origin;
  if (apis.length === 1) {
    const api = apis[0];
    if (!api || /\s/.test(api)) return null;
    let apiUrl: URL;
    try { apiUrl = new URL(api); } catch { return null; }
    if ((apiUrl.protocol !== 'http:' && apiUrl.protocol !== 'https:') || !apiUrl.hostname) return null;
    base = apiUrl.origin;
  }
  return { base, token };
}

// Identidade COMPOSTA do alvo de configuração: id+label+baseUrl+token num JSON estável. O modal
// observa ISTO, não o id — trocar token/base/label com o MESMO id (rotação de token, re-parear) é
// OUTRA entidade pra config, e o store precisa recarregar em vez de achar que é o mesmo alvo.
// `null` (modo global, edita o servidor ATIVO) ganha um rótulo próprio.
export function serverIdentidade(s: Server | null): string {
  if (!s) return 'global';
  return JSON.stringify([s.id, s.label, s.baseUrl, s.token]);
}

// Fingerprint de REMOÇÃO: JSON de id+label+baseUrl+token. O diálogo de confirmação captura o
// fingerprint do servidor EXISTENTE ao abrir; o clique final só remove se a entidade AINDA for a
// mesma — mudar token/label/base com o MESMO id entre abrir e confirmar (sync de outro aparelho,
// rotação de token) não pode remover calado a entidade atualizada.
export function serverFingerprint(s: Server): string {
  return JSON.stringify([s.id, s.label, s.baseUrl, s.token]);
}

export interface RemovalSnapshot {
  id: string;
  fingerprint: string;
  revision: number;
}

// Captura o que a confirmação pretende remover. null = a entidade já não existe (não monta diálogo).
export function snapshotRemocao(s: Server | undefined, revision: number): RemovalSnapshot | null {
  return s ? { id: s.id, fingerprint: serverFingerprint(s), revision } : null;
}

// Confere se a confirmação capturada AINDA corresponde à entidade atual. `current` é a lista
// RELIDA no clique final; `revision` é a versão corrente da lista (contador local de cada tela,
// incrementado por onServersChanged). Devolve um motivo acessível quando a remoção NÃO pode
// prosseguir, ou null quando pode.
export function removalStillMatches(
  snapshot: RemovalSnapshot,
  current: Server[],
  revision: number,
): string | null {
  const s = current.find((x) => x.id === snapshot.id);
  if (!s) return m.config_servidores_aviso_ja_removido();
  if (revision !== snapshot.revision) return m.config_servidores_aviso_lista_mudou();
  if (serverFingerprint(s) !== snapshot.fingerprint) return m.config_servidores_aviso_mudou();
  return null;
}

export function selectServer(id: string): boolean {
  // Devolve false quando o id não existe localmente (push antigo, link de outra máquina) — quem
  // navega usa isso pra NÃO montar um chat contra o servidor ativo errado (cross-wire calado).
  const s = findServer(id);
  if (!s) return false;
  localStorage.setItem(ACTIVE_KEY, id);
  cookieDaOrigem();
  return true;
}

export function removeServer(id: string, notify = true): void {
  const list = readServers().filter((s) => s.id !== id);
  writeServers(list);
  if (localStorage.getItem(ACTIVE_KEY) === id) {
    const next = list[0];
    if (next) {
      localStorage.setItem(ACTIVE_KEY, next.id);
      cookieDaOrigem();
    } else {
      localStorage.removeItem(ACTIVE_KEY);
      syncCookie(null);
    }
  }
  if (notify) notifyChanged();
}

// Token do servidor ATIVO furou (401): remove só ele e cai pro próximo (se houver). Assim um token
// expirado num PC não desloga dos outros.
// A 401 token-drop is local-only — it must not push the removal to the sync hub, so a
// rotated/expired token doesn't delete the server from the vault across all devices;
// on reload it re-hydrates and the user re-pairs.
export function dropActiveServer(): void {
  const id = getActiveId();
  if (id) removeServer(id, false);
}

// 401 no servidor ativo. Em convite ele significa o mesmo que 410 (o dono apagou o registro):
// marca como encerrado e NÃO apaga o servidor nem manda para o login. Devolve true quando o
// servidor foi descartado e a página precisa recarregar.
export function handleUnauthorized(): boolean {
  if (isActiveInvite()) {
    markInviteEnded(getActiveId());
    return false;
  }
  dropActiveServer();
  return true;
}

// api.ts mira SEMPRE o servidor ativo -> aponta pro dono da operação e restaura no fim (mesmo em
// throw). Compartilhado por Sidebar e SessionContextMenu.
export async function withServer<T>(serverId: string, fn: () => Promise<T>): Promise<T> {
  const prev = getActiveId();
  selectServer(serverId);
  try { return await fn(); }
  finally { if (prev && prev !== serverId) selectServer(prev); }
}

// Logout total: limpa todos os servidores.
export function clearCredentials(): void {
  localStorage.removeItem(SERVERS_KEY);
  localStorage.removeItem(UNREAD_KEY);
  localStorage.removeItem(ACTIVE_KEY);
  localStorage.removeItem(LEGACY_BASE);
  localStorage.removeItem(LEGACY_TOKEN);
  syncCookie(null);
}
