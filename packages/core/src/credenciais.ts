import type { CotaContaResumo } from './cotaResumo';
import { mensagemDeErro } from './errosApi';
import * as m from './paraglide/messages';

export type AuthMethod = 'oauth' | 'api_key' | 'none' | 'unknown';

export function defaultCodexAccount(accounts: CodexAccount[], remembered?: string): CodexAccount | undefined {
  return accounts.find((account) => account.id === remembered && account.auth.status === 'connected')
    ?? accounts.find((account) => account.suggested && account.auth.status === 'connected')
    ?? accounts.find((account) => account.is_default && account.auth.status === 'connected')
    ?? accounts.find((account) => account.auth.status === 'connected')
    ?? accounts.find((account) => account.is_default) ?? accounts[0];
}

export interface CodexAccount {
  id: string;
  credential_id: string;
  name: string;
  home: string;
  is_default: boolean;
  /** A primeira da ordem do dono com folga: a que abre sem escolha. */
  suggested?: boolean;
  auth: { method: AuthMethod; status: 'connected' | 'disconnected' | 'unavailable'; email: string | null; plan: string | null;
    /** `cli_missing` = o Codex não está instalado no servidor: não há login possível. */
    reason?: 'cli_missing' | null };
  sync: { status: CodexSyncStatus; trust_pending: boolean; issues: { code: string; params: Record<string, string> }[];
    /** Em que ponto a herança está: `principal`, `configuracoes`, `recursos` ou `plugins`. */
    etapa?: string | null;
    /** O que a conta recebeu, por tipo, quando a herança terminou. */
    herdado?: Record<string, number> | null };
  /** Só na padrão: tem config/plugins/hooks que valham herdar numa conta adicional. */
  has_settings?: boolean;
}
export type CodexSyncStatus = 'idle' | 'running' | 'ready' | 'partial' | 'error';
export interface CodexLoginAttempt {
  account_id: string;
  attempt_id: string;
  status: 'waiting' | 'completed' | 'failed' | 'cancelled';
  user_code?: string;
  verification_url?: string;
  error?: { code: string; params: Record<string, string> };
}
export type TipoCredencial = 'claude' | 'chave' | 'codex' | 'cliproxy' | 'antigravity';
/** Conta Google do Antigravity (`GET /api/antigravity-contas`). O Hangar não lê o token: `logado` é a
 *  resposta do `agy models` da conta, e `null` é que ele não respondeu, nunca "não logado". */
export interface AntigravityAccount {
  /** `default` (a do ~/.gemini) ou o nome da pasta adicional ~/.antigravity-<nome>. */
  id: string;
  padrao: boolean;
  pasta: string;
  /** O mesmo id da linha em `/api/credenciais` (`antigravity:<pasta>`). */
  credencial: string;
  logado: boolean | null;
  /** E-mail com que o agy da conta entrou, lido do log dele; só com login. Servidor antigo não manda. */
  email?: string | null;
  termos_aceitos: boolean;
  /** Há um agy aberto nesta conta: a pasta não pode ser apagada. */
  em_uso: boolean;
  /** A primeira da ordem do dono com folga: a que abre sem escolha, sem terminal. */
  suggested?: boolean;
}
export interface AntigravityAccounts {
  instalado: boolean;
  contas: AntigravityAccount[];
}
export interface AntigravityLoginAttempt {
  attempt_id: string;
  estado: 'iniciando' | 'aguardando_codigo' | 'concluido' | 'falhou';
  /** Só em `aguardando_codigo`: o endereço do Google que o agy imprimiu, já conferido pelo servidor. */
  link?: string;
  /** Só no fim: as últimas linhas do agy, para dizer por que falhou. */
  saida?: string[];
}

/** Tentativa de aceitar os Termos do Google pelo agy num terminal escondido que o servidor conduz
 * (`/api/antigravity-contas/{id}/termos`). Os rótulos das opções são do cliente; `texto` é a pergunta do agy, com os links. */
export type AntigravityTermsAttempt = { attempt_id?: string } & (
  | { estado: 'iniciando' | 'respondendo' | 'login' | 'concluido' }
  | { estado: 'termos'; texto: string }
  | { estado: 'falhou'; codigo: string });
export interface CotaResumo extends Omit<CotaContaResumo, 'id'> {
  ts?: number | null;
  idade_s?: number | null;
  reset_credits?: CodexResetCredits | null;
}
export interface CodexResetCredit {
  id: string;
  expires_at: number | null;
  title: string | null;
  description: string | null;
  status: 'available' | 'redeeming' | 'redeemed' | 'unknown';
}
export interface CodexResetCredits {
  available_count: number;
  credits: CodexResetCredit[] | null;
}
export type CodexResetOutcome = 'reset' | 'nothingToReset' | 'noCredit' | 'alreadyRedeemed';
export interface Credencial {
  id: string;
  tipo: TipoCredencial;
  auth_method?: AuthMethod;
  codex_account?: string | null;
  /** Conta Codex adicional: herança da padrão. `idle` = nunca herdou, o card oferece o botão. */
  codex_sync?: CodexSyncStatus | null;
  nome: string;
  nome_natural: string;
  apelido?: string | null;
  ativa: boolean;
  path?: string | null;
  login?: { estado: 'ok' | 'indisponivel'; loggedIn?: boolean | null; email?: string | null; plano?: string | null; motivo?: string | null; refreshExpiresAt?: number | null } | null;
  base_url?: string | null;
  chave_mascarada?: string | null;
  usos: string[];
  cota?: CotaResumo | null;
  cliproxy_quota?: CotaResumo | null;
  cliproxy?: boolean;
  aceita_cookie?: boolean;
  cookie_definido?: boolean;
  /** false = chave do próprio agente (o `apikey` do Kimi): o app lista, mas não apaga. */
  gerenciada?: boolean;
  /** Lugar na ordem das contas escolhida pelo dono (1 = primeira). */
  pin?: number | null;
}

/** Agentes cujas contas o dono ordena. */
export type AccountOrderProvider = 'claude' | 'codex' | 'antigravity';

/** As contas do agente com lugar na ordem do dono, da primeira à última. */
export function orderedAccounts(credentials: Credencial[], provider: AccountOrderProvider): string[] {
  return credentials.filter((c) => c.tipo === provider && c.pin != null).sort((a, b) => a.pin! - b.pin!).map((c) => c.id);
}

export type AccountOrderMove = 'first' | 'up' | 'down' | 'remove';

/** A ordem depois de cada opção do menu da conta; `null` na opção que nada mudaria. Subir e descer só valem para
 *  quem já tem lugar. */
export function accountOrderMoves(order: string[], id: string): Record<AccountOrderMove, string[] | null> {
  const at = order.indexOf(id);
  const rest = order.filter((other) => other !== id);
  const to = (n: number) => [...rest.slice(0, n), id, ...rest.slice(n)];
  return {
    first: at === 0 ? null : to(0),
    up: at > 0 ? to(at - 1) : null,
    down: at >= 0 && at < order.length - 1 ? to(at + 1) : null,
    remove: at >= 0 ? rest : null,
  };
}

/** As credenciais com o lugar de cada conta do agente na ordem gravada. */
export function withAccountOrder(credentials: Credencial[], provider: AccountOrderProvider, order: string[]): Credencial[] {
  return credentials.map((c) => {
    if (c.tipo !== provider) return c;
    const at = order.indexOf(c.id);
    return { ...c, pin: at < 0 ? null : at + 1 };
  });
}

export function credentialAuth(c: Credencial): AuthMethod {
  return c.auth_method ?? (c.tipo === 'claude' ? 'oauth' : 'unknown');
}
/** Codex ausente no servidor. A tela não oferece Entrar nem manda "entrar": o login roda pelo CLI. */
export function codexCliAusente(c: Credencial | CodexAccount): boolean {
  return 'auth' in c && c.auth ? c.auth.reason === 'cli_missing'
    : (c as Credencial).login?.motivo === 'cli-ausente';
}
/** Login que o servidor não conseguiu conferir, com a causa que veio na linha. O Codex ausente tem
 *  frase própria (`codexCliAusente`); sem causa (preparo, conta ocupada) não há o que dizer. */
export function motivoLoginIndisponivel(c: Credencial): string | null {
  const motivo = c.login?.estado === 'indisponivel' ? c.login.motivo : null;
  if (!motivo || motivo === 'cli-ausente') return null;
  switch (motivo) {
    case 'prazo': return m.contas_login_prazo();
    case 'leitura-falhou': return m.contas_login_leitura_falhou();
    case 'formato-desconhecido': return m.contas_login_formato();
    // No Claude, `cli-indisponivel` também sai com a conta ocupada por um login: causa incerta.
    default: return m.contas_login_nao_conferido();
  }
}
export function credentialGroup(c: Credencial): 'subscription' | 'claude_engine' | 'api_key' | 'unknown' {
  const auth = credentialAuth(c);
  if (auth === 'oauth') return 'subscription';
  if (auth === 'api_key') return c.usos?.includes('claude_code') ? 'claude_engine' : 'api_key';
  return 'unknown';
}

/**
 * Conta que o "adicionar conta Codex" deve logar. A padrao (~/.codex) sem login e a primeira
 * conta da maquina: criar uma adicional ali deixaria a padrao vazia e copiaria dela o nada.
 */
export function contaCodexParaEntrar(accounts: CodexAccount[] | undefined): 'default' | undefined {
  const padrao = accounts?.find((a) => a.is_default);
  return padrao?.auth.status === 'disconnected' ? 'default' : undefined;
}

/** Nome digitado → id da conta Codex (regra do backend: `[a-z0-9][a-z0-9_-]{0,31}`). */
export function idContaCodex(texto: string): string {
  return texto.toLowerCase().normalize('NFD').replace(/[̀-ͯ]/g, '')
    .replace(/[^a-z0-9_-]+/g, '-').replace(/^[-_]+|-+$/g, '').slice(0, 32);
}

/** Estado da importação Claude → Codex (`GET /api/harness/codex/integracao`), só o que o login usa. */
export interface CodexIntegracaoEstado {
  estado: 'ocioso' | 'executando' | 'ok' | 'parcial' | 'erro' | 'indisponivel';
  ultima_execucao: string | null;
  /** O que está acontecendo agora; código traduzido por `harness_codex_m_<codigo>`, ou texto cru. */
  etapa?: { codigo: string | null; params: Record<string, string>; texto: string } | string | null;
}

/** A etapa da integração chega como código + parâmetros, ou como texto de um backend antigo. */
export function textoEtapaCodex(etapa: CodexIntegracaoEstado['etapa'],
                                traduz: (codigo: string, params: Record<string, string>) => string | undefined): string {
  if (!etapa) return '';
  if (typeof etapa === 'string') return etapa;
  return (etapa.codigo ? traduz(etapa.codigo, etapa.params ?? {}) : undefined) ?? etapa.texto ?? '';
}

/**
 * O que oferecer depois do login: a padrão (primeira conta) importa do Claude; a adicional herda
 * da padrão — só se a padrão tiver algo e esta nunca tiver herdado. `null` = nada a perguntar.
 */
export function importacaoAposLoginCodex(accounts: CodexAccount[] | undefined, id: string): 'claude' | 'heranca' | null {
  const conta = accounts?.find((a) => a.id === id);
  if (!conta) return null;
  if (conta.is_default) return 'claude';
  const padrao = accounts?.find((a) => a.is_default);
  return conta.sync.status === 'idle' && padrao?.has_settings ? 'heranca' : null;
}

export function codexAccountMessage(issue: { code: string; params?: Record<string, string> }): string {
  return mensagemDeErro(issue.code, issue.params) ?? m.codex_account_error_unknown();
}

/** A pendência com o plugin ou o catálogo a que ela se refere. */
export function codexAccountIssueText(issue: { code: string; params?: Record<string, string> }): string {
  const text = codexAccountMessage(issue);
  const target = issue.params?.plugin ?? issue.params?.marketplace;
  return target ? `${text.replace(/\.$/, '')}: ${target}` : text;
}

export function codexPreparationMessage(stage?: string | null): string {
  if (stage === 'principal') return m.codex_etapa_principal();
  if (stage === 'configuracoes') return m.codex_etapa_configuracoes();
  if (stage === 'recursos') return m.codex_etapa_recursos();
  if (stage === 'plugins') return m.codex_etapa_plugins();
  return m.codex_ui_preparing();
}
