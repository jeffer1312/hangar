// @vitest-environment happy-dom
import React, { act } from 'react';
import { createRoot, type Root } from 'react-dom/client';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { configureApi, NEWS_APP_LEVEL, type UpdateNotes } from '@hangar/core';

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
const mocks = vi.hoisted(() => ({ fetch: vi.fn(), store: new Map<string, string>() }));
vi.mock('react-native', async (original) => ({
  ...await original<typeof import('react-native')>(),
  Switch: ({ value, onValueChange, accessibilityLabel }: { value: boolean; onValueChange: (v: boolean) => void; accessibilityLabel: string }) =>
    React.createElement('button', { 'aria-label': accessibilityLabel, 'data-switch': String(value), onClick: () => onValueChange(!value) }),
}));
vi.mock('react-native-mmkv', () => ({ createMMKV: () => ({
  getString: (k: string) => mocks.store.get(k), set: (k: string, v: string) => { mocks.store.set(k, v); }, remove: (k: string) => { mocks.store.delete(k); },
}) }));
vi.mock('../../chat/AssistantBubble', () => ({ mkMarkdownStyle: () => ({}) }));
vi.mock('react-native-enriched-markdown', () => ({ EnrichedMarkdownText: ({ markdown }: { markdown: string }) => React.createElement('article', null, markdown) }));
// As animações das novidades usam linhas, bolhas e cartões reais, que puxam módulos nativos; aqui não importam.
vi.mock('./TagsPlateAnimation', () => ({ TagsPlateAnimation: () => null }));
vi.mock('./ToolSummaryAnimation', () => ({ ToolSummaryAnimation: () => null }));
vi.mock('./LetteredAnswersAnimation', () => ({ LetteredAnswersAnimation: () => null }));
vi.mock('./AccountOrderAnimation', () => ({ AccountOrderAnimation: () => null }));
vi.mock('./SessionOrderAnimation', () => ({ SessionOrderAnimation: () => null }));
vi.mock('./WeekLimitAnimation', () => ({ WeekLimitAnimation: () => null }));
vi.mock('./CostsRenewalAnimation', () => ({ CostsRenewalAnimation: () => null }));
vi.mock('./CostsLimitAnimation', () => ({ CostsLimitAnimation: () => null }));
vi.mock('./SlackAppAnimation', () => ({ SlackAppAnimation: () => null }));
vi.mock('./GoogleAppAnimation', () => ({ GoogleAppAnimation: () => null }));
vi.mock('./VisualScreensAnimation', () => ({ VisualScreensAnimation: () => null }));
vi.mock('./VisualPageAnimation', () => ({ VisualPageAnimation: () => null }));
vi.mock('./VisualCardDismissAnimation', () => ({ VisualCardDismissAnimation: () => null }));
vi.mock('./LoginExpiringAnimation', () => ({ LoginExpiringAnimation: () => null }));
vi.mock('./MachineMoveAnimation', () => ({ MachineMoveAnimation: () => null }));
vi.mock('./MachineRailAnimation', () => ({ MachineRailAnimation: () => null }));
vi.mock('./AgentMcpsAnimation', () => ({ AgentMcpsAnimation: () => null }));
vi.mock('./ScheduledSessionAnimation', () => ({ ScheduledSessionAnimation: () => null }));
vi.mock('./ScheduledHiddenAnimation', () => ({ ScheduledHiddenAnimation: () => null }));
vi.mock('./ScheduledMachinesAnimation', () => ({ ScheduledMachinesAnimation: () => null }));
vi.mock('./RowLayoutAnimation', () => ({ RowLayoutAnimation: () => null }));
vi.mock('./GroupTagsAnimation', () => ({ GroupTagsAnimation: () => null }));
vi.mock('./ConnectEmailAnimation', () => ({ ConnectEmailAnimation: () => null }));
vi.mock('./SessionDescriptionAnimation', () => ({ SessionDescriptionAnimation: () => null }));
vi.mock('./PendingQuestionPillAnimation', () => ({ PendingQuestionPillAnimation: () => null }));
vi.mock('./LimitSwitchAnimation', () => ({ LimitSwitchAnimation: () => null }));
vi.mock('./AntigravityExtraAccountAnimation', () => ({ AntigravityExtraAccountAnimation: () => null }));
vi.mock('./BenchDuelAnimation', () => ({ BenchDuelAnimation: () => null }));
vi.mock('./BenchRequestAnimation', () => ({ BenchRequestAnimation: () => null }));
vi.mock('./AssistantAnimation', () => ({ AssistantAnimation: () => null }));
vi.mock('./AgentNumberAnimation', () => ({ AgentNumberAnimation: () => null, AgentCallAnimation: () => null }));
vi.mock('./RenameSuggestionAnimation', () => ({ RenameSuggestionAnimation: () => null }));
vi.mock('./CodexActivityAnimation', () => ({ CodexActivityAnimation: () => null }));
vi.mock('./ComputerStepsAnimation', () => ({ ComputerStepsAnimation: () => null }));
vi.mock('./CompactIdleAnimation', () => ({ CompactIdleAnimation: () => null }));
vi.mock('./CompactLimitAnimation', () => ({ CompactLimitAnimation: () => null }));
vi.mock('./WorkingOrbAnimation', () => ({ WorkingOrbAnimation: () => null }));
vi.mock('./AutoReportAnimation', () => ({ AutoReportAnimation: () => null }));
vi.mock('./HideFromListAnimation', () => ({ HideFromListAnimation: () => null }));
vi.mock('./SleepHiddenAnimation', () => ({ SleepHiddenAnimation: () => null }));
vi.mock('./FolderBranchAnimation', () => ({ FolderBranchAnimation: () => null }));
vi.mock('./NoProjectAnimation', () => ({ NoProjectAnimation: () => null }));
vi.mock('./SessionVaultAnimation', () => ({ SessionVaultAnimation: () => null }));
vi.mock('./ConnectAnimation', () => ({ ConnectAnimation: () => null }));
vi.mock('./ConnectDevicesAnimation', () => ({ ConnectDevicesAnimation: () => null }));
vi.mock('./CliproxyWizardAnimation', () => ({ CliproxyWizardAnimation: () => null }));
vi.mock('./SpeedChoiceAnimation', () => ({ SpeedChoiceAnimation: () => null }));
vi.mock('./WorktreeFreshAnimation', () => ({ WorktreeFreshAnimation: () => null }));
vi.mock('./NewChatMenusAnimation', () => ({ NewChatMenusAnimation: () => null }));
vi.mock('./HeavyCommandsAnimation', () => ({ HeavyCommandsAnimation: () => null }));
vi.mock('./ScheduledTasksAnimation', () => ({ ScheduledTasksAnimation: () => null }));
vi.mock('./PluginsAnimation', () => ({ PluginsAnimation: () => null }));
vi.mock('./UpdatesManualAnimation', () => ({ UpdatesManualAnimation: () => null }));
vi.mock('./DreamAnimation', () => ({ DreamAnimation: () => null }));
vi.mock('expo-router/react-navigation', () => ({ useIsFocused: () => true }));
vi.mock('@react-native-menu/menu', () => ({ MenuView: React.Fragment }));
vi.mock('./WorkReviewAnimation', () => ({ WorkReviewAnimation: () => null }));
vi.mock('./AntigravityAnimation', () => ({ AntigravityAnimation: () => null, OpenCodeAnimation: () => null }));
vi.mock('./WhatsAppDraftAnimation', () => ({ WhatsAppDraftAnimation: () => null }));
vi.mock('expo-router', () => ({ useIsFocused: () => true, useRouter: () => ({ push: vi.fn() }) }));
vi.mock('./DesktopToolLookAnimation', () => ({ DesktopToolLookAnimation: () => null }));
vi.mock('./ClaudeNoticesAnimation', () => ({ ClaudeNoticesAnimation: () => null }));
vi.mock('./NoticeActionsAnimation', () => ({ NoticeActionsAnimation: () => null }));
vi.mock('./StatusAnimation', () => ({ StatusAnimation: () => null }));
vi.mock('./HealthIconAnimation', () => ({ HealthIconAnimation: () => null }));
vi.mock('./WhatsAppReadonlyAnimation', () => ({ WhatsAppReadonlyAnimation: () => null }));
vi.mock('./AntigravityTermsAnimation', () => ({ AntigravityTermsAnimation: () => null }));
vi.mock('./AutoContinueAnimation', () => ({ AutoContinueAnimation: () => null }));
vi.mock('./LinkedChildrenAnimation', () => ({ LinkedChildrenAnimation: () => null }));
vi.mock('./resource-catalog-animation', () => ({ ResourceCatalogAnimation: () => null }));
vi.mock('./TourAnimation', () => ({ TourAnimation: () => null }));
vi.mock('./CompanyConnectAnimation', () => ({ CompanyConnectAnimation: () => null }));
vi.mock('./NewFolderRootAnimation', () => ({ NewFolderRootAnimation: () => null }));
vi.mock('./NightModeAnimation', () => ({ NightModeAnimation: () => null }));
vi.mock('./ModelMentionAnimation', () => ({ ModelMentionAnimation: () => null }));
vi.mock('./ShareIntoAnimation', () => ({ ShareIntoAnimation: () => null }));
vi.mock('./TranscriptionModelsAnimation', () => ({ TranscriptionModelsAnimation: () => null }));
vi.mock('./SessionTreeAnimation', () => ({ SessionTreeAnimation: () => null }));
// O `Notice` vem de machines/parts, que importa a folha e o teclado nativos.
vi.mock('react-native-keyboard-controller', () => ({ KeyboardAvoidingView: ({ children }: { children: React.ReactNode }) => children }));
vi.mock('../../ui/Sheet', () => ({ Sheet: ({ children }: { children: React.ReactNode }) => children }));
// A prévia toca no expo-video, módulo nativo; aqui só importa onde ela aparece.
vi.mock('./NewsVideo', () => ({
  NewsVideo: ({ title }: { title: string }) => React.createElement('figure', { 'data-news-video': title }),
}));
import { UpdateConfirmSheet } from './UpdateConfirmSheet';
import { createMachineChecks, type ConfirmRequest } from './pending';
import * as m from '@hangar/core/src/paraglide/messages';

const server = { id: 'srv', label: 'fixture-machine', baseUrl: 'https://notes.test', token: 'fixture-token' };
const json = (value: unknown, status = 200) => new Response(JSON.stringify(value), { status, headers: { 'Content-Type': 'application/json' } });
const notes: UpdateNotes = {
  target: 'origin/main',
  warnings: [{ id: 'w1', title: 'fixture-warning-title', text: 'fixture-warning-text' }],
  news: [
    { id: 'n1', title: 'fixture-card', kind: 'new', text: 'fixture-card-text', platforms: 'all', try_it: 'fixture-try', animation: 'unknown' },
    { id: 'n2', title: 'fixture-desktop-only', kind: 'new', text: '', platforms: 'desktop', try_it: null, animation: null },
    { id: 'f1', title: 'fixture-fix', kind: 'fix', text: '', platforms: 'mobile', try_it: null, animation: null },
  ],
};
let root: Root;
let el: HTMLDivElement;
const button = (label: string) => [...el.querySelectorAll('button')].find((b) => b.getAttribute('aria-label') === label || b.textContent === label) as HTMLButtonElement;
async function open(notesResponse: () => Response) {
  mocks.fetch.mockImplementation(async (url: string) => url.includes('/api/update/notes') ? notesResponse()
    : json({ versao_legivel: { repo: null, backend: 'v1.0', remoto: 'v1.1' } }));
  const request: ConfirmRequest = { server, resolve: vi.fn() };
  const onClose = vi.fn();
  await act(async () => root.render(<UpdateConfirmSheet request={request} onClose={onClose} />));
  await act(async () => { await Promise.resolve(); });
  return { request, onClose };
}
const apiOptions = () => ({ getBaseUrl: () => 'https://wrong.test', getToken: () => 'wrong', origin: null, onUnauthorized: vi.fn(), createEventSource: vi.fn() });

// A instalação nova precisa esvaziar também o id em memória e as novidades já oferecidas.
async function freshNews() {
  vi.resetModules();
  const core = await import('@hangar/core');
  core.configureApi(apiOptions());
  const { loadArrivedNews } = await import('./pending');
  const { WhatsNewSheet } = await import('./WhatsNewSheet');
  return { loadArrivedNews, WhatsNewSheet };
}

beforeEach(() => {
  mocks.fetch.mockReset(); mocks.store.clear();
  configureApi(apiOptions());
  vi.stubGlobal('fetch', mocks.fetch);
  el = document.createElement('div'); document.body.appendChild(el); root = createRoot(el);
});
afterEach(async () => { await act(async () => root.unmount()); el.remove(); vi.unstubAllGlobals(); });

describe('folha "Atualizar?"', () => {
  it('mostra o grupo aberto e o destino da novidade de configurações com movimento reduzido', async () => {
    await open(() => json({ ...notes, news: [{ ...notes.news[0], animation: 'settings-groups' }] }));
    expect(button(m.native_settings_group_projects())).toBeDefined();
    expect(button(m.native_settings_page_attachments())).toBeDefined();
  });

  it('a novidade da memória mostra as confirmações do destino com movimento reduzido', async () => {
    await open(() => json({ ...notes, news: [{ ...notes.news[0], animation: 'memory-sync' }] }));
    expect(el.textContent).toContain(m.memory_sync_progress({confirmed: 10, pending: 0}));
    expect(el.textContent).toContain(m.memory_sync_retry());
  });

  it('a novidade das decisões da equipe mostra a confirmação antes de publicar', async () => {
    await open(() => json({ ...notes, news: [{ ...notes.news[0], animation: 'memory-team' }] }));
    expect(el.textContent).toContain(m.memory_team_review());
    expect(el.textContent).toContain(m.memory_team_publish());
  });

  it('aviso trava o Atualizar até "Entendi"; confirma e guarda cartões e correções do celular', async () => {
    const { request, onClose } = await open(() => json(notes));
    expect(el.textContent).toContain('v1.0 → v1.1');
    expect(el.textContent).toContain('fixture-warning-text');
    expect(el.textContent).toContain('fixture-card');
    expect(el.textContent).toContain(m.update_notes_try_it({ text: 'fixture-try' }));
    expect(el.textContent).not.toContain('fixture-desktop-only');
    expect(el.textContent).toContain(m.update_notes_fixes({ n: '1' }));
    expect(el.textContent).not.toContain('fixture-fix');
    const update = button(m.update_confirm_action());
    expect(update.disabled).toBe(true);
    await act(async () => button(m.update_notes_understood()).click());
    expect(update.disabled).toBe(false);
    await act(async () => update.click());
    expect(request.resolve).toHaveBeenCalledWith(true, { srv: { ids: ['w1'] } });
    expect(onClose).toHaveBeenCalled();
  });

  it('cartão com vídeo mostra a prévia no lugar da animação e, sem "Experimente", diz onde tocar', async () => {
    const video = { url: 'https://hangar.dev.br/v.mp4', preview: 'https://hangar.dev.br/p.mp4', poster: 'https://hangar.dev.br/c.jpg', duration: '1:23' };
    await open(() => json({ ...notes, warnings: [], news: [{ ...notes.news[0], try_it: null, animation: 'memory-team', video }] }));
    expect(el.querySelector('[data-news-video]')?.getAttribute('data-news-video')).toBe('fixture-card');
    expect(el.textContent).not.toContain(m.memory_team_review());
    expect(el.textContent).toContain(m.update_notes_try_it({ text: m.update_news_video_try_tap() }));
  });

  it('falha ao ler os avisos mostra uma linha e deixa atualizar', async () => {
    const { request } = await open(() => json({ code: 'update_notes_unavailable' }, 503));
    expect(el.textContent).toContain(m.update_notes_failed());
    await act(async () => button(m.update_confirm_action()).click());
    expect(request.resolve).toHaveBeenCalledWith(true, {});
  });

  it('aviso da migração pede o modo, com o pacote marcado; a escolha volta com os ids', async () => {
    const migration = { id: 'mig', title: 'fixture-migration', text: 'fixture-migration-text', choice: 'mode' as const, mode: null };
    const { request } = await open(() => json({ ...notes, warnings: [migration] }));
    expect(el.textContent).toContain(m.update_choice_title());
    await act(async () => button(m.update_choice_developer()).click());
    await act(async () => button(m.update_notes_understood()).click());
    await act(async () => button(m.update_confirm_action()).click());
    expect(request.resolve).toHaveBeenCalledWith(true, { srv: { ids: ['mig'], mode: 'developer' } });
  });

  it('"Atualizar todas" agrupa os avisos por máquina e diz quem não respondeu', async () => {
    mocks.fetch.mockImplementation(async (url: string) => url.includes('/api/update/notes') ? json({ ...notes, warnings: [] })
      : json({ versao_legivel: { repo: null, backend: 'v1.0', remoto: 'v1.1' } }));
    const other = { ...server, id: 'other', label: 'fixture-other' };
    const down = { ...server, id: 'down', label: 'fixture-down' };
    const migration = { id: 'mig', title: 'fixture-migration', text: '', choice: 'mode' as const, mode: 'package' as const };
    const request: ConfirmRequest = { server, count: 3, resolve: vi.fn(), machines: Promise.resolve({
      run: [{ server, notes: null }, { server: other, notes: { ...notes, warnings: [migration] } }], failed: [down], offline: [] }) };
    await act(async () => root.render(<UpdateConfirmSheet request={request} onClose={vi.fn()} />));
    await act(async () => { await Promise.resolve(); });
    expect(el.textContent).toContain(m.update_all_warnings_from({ server: 'fixture-other' }));
    expect(el.textContent).not.toContain(m.update_all_warnings_from({ server: server.label }));
    expect(el.textContent).toContain(m.update_all_warnings_failed({ server: 'fixture-down' }));
    await act(async () => button(m.update_notes_understood()).click());
    await act(async () => button(m.update_confirm_action()).click());
    expect(request.resolve).toHaveBeenCalledWith(true, { other: { ids: ['mig'], mode: 'package' } });
    // As novidades vêm do que já foi lido por máquina, sem ler de novo as da ativa.
    expect(mocks.fetch.mock.calls.filter(([url]) => String(url).includes('/api/update/notes'))).toHaveLength(0);
  });

  const allSheet = async (machines: ConfirmRequest['machines']) => {
    mocks.fetch.mockImplementation(async () => json({ versao_legivel: { repo: null, backend: 'v1.0', remoto: 'v1.1' } }));
    const request: ConfirmRequest = { server, count: 2, resolve: vi.fn(), machines };
    await act(async () => root.render(<UpdateConfirmSheet request={request} onClose={vi.fn()} />));
    await act(async () => { await Promise.resolve(); });
    return request;
  };
  const migration = (mode: 'package' | 'developer' | null) => ({ ...notes, warnings: [{ id: 'mig', title: 'fixture-migration', text: '', choice: 'mode' as const, mode }] });

  it('duas máquinas, cada uma com o seu modo; o grupo de rádio diz de qual máquina é', async () => {
    const other = { ...server, id: 'other', label: 'fixture-other' };
    const request = await allSheet(Promise.resolve({ run: [{ server, notes: migration(null) }, { server: other, notes: migration('package') }], failed: [], offline: [] }));
    const groups = [...el.querySelectorAll('[aria-label]')].map((node) => node.getAttribute('aria-label'));
    expect(groups).toContain(`${m.update_all_warnings_from({ server: server.label })}: ${m.update_choice_title()}`);
    expect(groups).toContain(`${m.update_all_warnings_from({ server: 'fixture-other' })}: ${m.update_choice_title()}`);
    const developer = [...el.querySelectorAll('button')].filter((b) => b.getAttribute('aria-label') === m.update_choice_developer());
    expect(developer).toHaveLength(2);
    await act(async () => developer[1].click());
    await act(async () => button(m.update_notes_understood()).click());
    await act(async () => button(m.update_confirm_action()).click());
    expect(request.resolve).toHaveBeenCalledWith(true, { srv: { ids: ['mig'], mode: 'package' }, other: { ids: ['mig'], mode: 'developer' } });
  });

  it('abre com uma linha por máquina, preenchida enquanto cada uma responde', async () => {
    const other = { ...server, id: 'other', label: 'fixture-other' };
    const off = { ...server, id: 'off', label: 'fixture-off' };
    const checks = createMachineChecks([server, other, off]);
    checks.set('off', { status: 'fora_do_ar' });
    let answer!: (value: Awaited<NonNullable<ConfirmRequest['machines']>>) => void;
    mocks.fetch.mockImplementation(async () => json({ versao_legivel: { repo: null, backend: 'v1.0', remoto: 'v1.1' } }));
    const request: ConfirmRequest = { server, count: 3, resolve: vi.fn(), checks,
      machines: new Promise((resolve) => { answer = resolve; }) };
    await act(async () => root.render(<UpdateConfirmSheet request={request} onClose={vi.fn()} />));
    expect(el.textContent).toContain(m.update_all_summary_checking({ n: '2' }));
    expect(el.textContent).toContain(m.update_all_offline_skip());
    expect(el.textContent).not.toContain(m.update_notes_loading());
    await act(async () => { checks.set('srv', { status: 'disponivel' }); checks.set('other', { status: 'em_dia' }); });
    expect(el.textContent).toContain(m.update_all_available());
    expect(el.textContent).toContain(m.update_all_up_to_date());
    await act(async () => { answer({ run: [{ server, notes: null }, { server: other, notes: null }], failed: [off], offline: [off] }); });
    await act(async () => { await Promise.resolve(); });
    expect(el.textContent).toContain(m.update_all_summary_ready());
    expect(el.textContent).not.toContain(m.update_all_warnings_failed({ server: off.label }));
  });

  it('consulta com todas em dia diz em dia, não "pronto"; uma máquina usa o singular', async () => {
    const other = { ...server, id: 'other', label: 'fixture-other' };
    const checks = createMachineChecks([server, other]);
    let answer!: (value: Awaited<NonNullable<ConfirmRequest['machines']>>) => void;
    const request: ConfirmRequest = { server, count: 2, resolve: vi.fn(), checks, machines: new Promise((resolve) => { answer = resolve; }) };
    await act(async () => root.render(<UpdateConfirmSheet request={request} onClose={vi.fn()} />));
    expect(el.textContent).toContain(m.update_all_summary_checking({ n: '2' }));
    await act(async () => { checks.set('srv', { status: 'em_dia' }); checks.set('other', { status: 'em_dia' }); });
    await act(async () => { answer({ run: [{ server, notes: null }, { server: other, notes: null }], failed: [], offline: [] }); });
    await act(async () => { await Promise.resolve(); });
    expect(el.textContent).toContain(m.update_all_up_to_date());
    expect(el.textContent).not.toContain(m.update_all_summary_ready());
    await act(async () => root.unmount());
    root = createRoot(el);
    const single = createMachineChecks([server]);
    await act(async () => root.render(<UpdateConfirmSheet request={{ server, count: 1, resolve: vi.fn(), checks: single,
      machines: new Promise(() => {}) }} onClose={vi.fn()} />));
    expect(el.textContent).toContain(m.update_all_summary_checking_one());
  });

  it('no "Atualizar todas" a versão vem do preparo, sem outra busca na ativa', async () => {
    const checks = createMachineChecks([server]);
    const request: ConfirmRequest = { server, count: 2, resolve: vi.fn(), checks,
      machines: Promise.resolve({ run: [{ server, notes: null, version: 'v2.0 → v2.1' }], failed: [], offline: [] }) };
    await act(async () => root.render(<UpdateConfirmSheet request={request} onClose={vi.fn()} />));
    await act(async () => { await Promise.resolve(); });
    expect(el.textContent).toContain('v2.0 → v2.1');
    expect(mocks.fetch).not.toHaveBeenCalled();
    expect(button(m.update_confirm_action()).disabled).toBe(false);
  });

  it('leitura das máquinas que cai encerra as linhas que procuravam, sem dizer "pronto"', async () => {
    const other = { ...server, id: 'other', label: 'fixture-other' };
    const checks = createMachineChecks([server, other]);
    checks.set('other', { status: 'em_dia' });
    const request: ConfirmRequest = { server, count: 2, resolve: vi.fn(), checks, machines: Promise.reject(new Error('fixture-crash')) };
    await act(async () => root.render(<UpdateConfirmSheet request={request} onClose={vi.fn()} />));
    await act(async () => { await Promise.resolve(); });
    expect(el.textContent).not.toContain(m.update_all_checking());
    expect(el.textContent).toContain(m.update_all_failed({ erro: m.update_notes_failed() }));
    expect(el.textContent).toContain(m.update_all_summary_none());
    expect(el.textContent).not.toContain(m.update_all_summary_ready());
  });

  it('consulta terminada sem máquina para rodar não diz "pronto"', async () => {
    const checks = createMachineChecks([server]);
    checks.set('srv', { status: 'falhou', error: 'fixture-search' });
    const request: ConfirmRequest = { server, count: 2, resolve: vi.fn(), checks,
      machines: Promise.resolve({ run: [], failed: [server], offline: [], reasons: { srv: 'fixture-search' } }) };
    await act(async () => root.render(<UpdateConfirmSheet request={request} onClose={vi.fn()} />));
    await act(async () => { await Promise.resolve(); });
    expect(el.textContent).toContain(m.update_all_summary_none());
    expect(el.textContent).not.toContain(m.update_all_summary_ready());
  });

  it('sem máquina para rodar (todas falharam, ou a leitura caiu) o Atualizar fica travado', async () => {
    await allSheet(Promise.resolve({ run: [], failed: [server], offline: [] }));
    expect(el.textContent).toContain(m.update_all_warnings_failed({ server: server.label }));
    expect(button(m.update_confirm_action()).disabled).toBe(true);
    await act(async () => root.unmount());
    root = createRoot(el);
    await allSheet(Promise.reject(new Error('fixture-rejected')));
    expect(el.textContent).toContain(m.update_notes_failed());
    expect(el.textContent).not.toContain(m.update_notes_loading());
    expect(button(m.update_confirm_action()).disabled).toBe(true);
  });

  const seenCalls = () => mocks.fetch.mock.calls.filter(([url]) => String(url).endsWith('/api/update/arrived/seen'))
    .map(([, init]) => JSON.parse(String((init as RequestInit).body)) as { device: string; through: number; app: number });

  it('"O que chegou para você" mostra a lista do servidor filtrada e marca visto ao abrir', async () => {
    const { loadArrivedNews, WhatsNewSheet } = await freshNews();
    mocks.fetch.mockImplementation(async (url: string) => String(url).endsWith('/seen') ? json({ through: 9 }) : json({ news: notes.news, through: 9 }));
    expect(await loadArrivedNews(server)).toBe(true);
    const [[url]] = mocks.fetch.mock.calls;
    expect(String(url)).toMatch(new RegExp(`^https://notes\\.test/api/update/arrived\\?device=[A-Za-z0-9_-]{1,64}&app=${NEWS_APP_LEVEL}$`));
    expect(seenCalls()).toEqual([]);
    await act(async () => root.render(<WhatsNewSheet serverId={server.id} onClose={vi.fn()} />));
    await act(async () => { await vi.waitFor(() => expect(seenCalls()).toHaveLength(1)); });
    expect(el.textContent).toContain('fixture-card');
    expect(el.textContent).not.toContain('fixture-desktop-only');
    expect(el.textContent).toContain(m.update_notes_fixes({ n: '1' }));
    expect(seenCalls()).toEqual([{ device: expect.stringMatching(/^[A-Za-z0-9_-]{1,64}$/), through: 9, app: NEWS_APP_LEVEL }]);
    // O id fica gravado: a próxima leitura usa o mesmo aparelho.
    expect(mocks.store.get('update.deviceId.v1')).toBe(seenCalls()[0].device);
    // A mesma chegada não volta nesta abertura do app.
    expect(await loadArrivedNews(server)).toBe(false);
  });

  it('lista vazia para o celular não abre e marca visto; servidor sem a rota não abre nada', async () => {
    const { loadArrivedNews } = await freshNews();
    mocks.fetch.mockImplementation(async (url: string) => String(url).endsWith('/seen') ? json({ through: 10 })
      : json({ news: [notes.news[1]], through: 10 }));
    expect(await loadArrivedNews(server)).toBe(false);
    await vi.waitFor(() => expect(seenCalls().map((c) => c.through)).toEqual([10]));
    mocks.fetch.mockReset();
    mocks.fetch.mockImplementation(async () => json({}, 404));
    expect(await loadArrivedNews(server)).toBe(false);
    mocks.fetch.mockImplementation(async () => json({}, 405));
    expect(await loadArrivedNews(server)).toBe(false);
    expect(seenCalls()).toEqual([]);
  });

  it('servidor antigo (404) mostra só a confirmação; fechar é cancelar', async () => {
    const { request } = await open(() => json({}, 404));
    expect(el.textContent).not.toContain(m.update_notes_failed());
    expect(el.textContent).not.toContain(m.update_notes_important());
    expect(button(m.update_confirm_action()).disabled).toBe(false);
    await act(async () => root.unmount());
    root = createRoot(el);
    expect(request.resolve).toHaveBeenCalledWith(false);
  });
});
