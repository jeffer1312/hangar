// @vitest-environment happy-dom
import { act, createElement, Fragment, type ReactNode } from 'react';
import { createRoot } from 'react-dom/client';
import { Platform } from 'react-native';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { defaultRowLayout, findPiece, moveItem, relativeTime, rotuloEstado, type AggSession, type RowViewLayout } from '@hangar/core';

(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

// A linha lê a escolha guardada no aparelho; aqui, a de fábrica, sem disco.
vi.mock('../../stores/rowLayout', async () => {
  const { defaultRowLayout: fresh } = await import('@hangar/core');
  const list = fresh(true).list;
  return { useRowView: () => list };
});

// O mock comum passa `style` direto ao DOM, e o da linha é função de `pressed`.
vi.mock('react-native', async (original) => {
  const native = await original<typeof import('react-native')>();
  function restingStyle(style: import('react-native').PressableProps['style']) {
    const raw = typeof style === 'function' ? style({ pressed: false }) : style;
    return Array.isArray(raw) ? Object.assign({}, ...raw.flat().filter(Boolean)) : raw;
  }
  return {
    ...native,
    View: ({ testID, accessibilityElementsHidden, importantForAccessibility, ...props }: import('react-native').ViewProps) =>
      createElement(native.View, { ...props, ...{ 'data-testid': testID, 'aria-hidden': accessibilityElementsHidden, 'data-important-for-accessibility': importantForAccessibility } }),
    // O DOM não compõe linhas nativas; preserva o contrato de truncamento recebido pelo Text.
    Text: (props: import('react-native').TextProps) =>
      createElement(native.Text, { ...props, ...{ 'data-number-of-lines': props.numberOfLines } }),
    // As ações do menu saem ao lado da linha, como o leitor de tela as recebe; o toque longo vira o menu de contexto do DOM.
    Pressable: (props: import('react-native').PressableProps & { children?: ReactNode }) => createElement(Fragment, null,
      createElement('button', { style: restingStyle(props.style), 'aria-label': props.accessibilityLabel, onClick: props.onPress as never, onContextMenu: props.onLongPress as never, disabled: props.disabled ?? undefined }, props.children),
      props.accessibilityActions ? createElement('div', { 'data-menu': props.accessibilityActions.map((a) => a.name).join(' ') },
        ...props.accessibilityActions.map((a) => createElement('button', { key: a.name, 'data-action': a.name,
          onClick: () => props.onAccessibilityAction?.({ nativeEvent: { actionName: a.name } } as never) }, a.label))) : null),
  };
});
vi.mock('../../stores/prefs', () => ({ prefs: { getBoolean: () => undefined, getString: () => undefined, set: () => {} } }));
vi.mock('../../stores/aparencia', () => ({ useAparencia: (select: (s: { destaquePergunta: string }) => unknown) => select({ destaquePergunta: 'amber' }) }));
vi.mock('expo-haptics', () => ({ impactAsync: () => Promise.resolve(), ImpactFeedbackStyle: { Medium: 'medium' } }));
// A fase da mudança de máquina lê o nome da máquina de destino nas máquinas do app.
const stores = vi.hoisted(() => ({ servers: [] as { id: string; label: string; baseUrl: string; token: string; lan?: { url: string; id: string } }[] }));
vi.mock('../../stores/servers', () => ({ useServers: Object.assign((pick: (s: { servers: typeof stores.servers }) => unknown) => pick({ servers: stores.servers }),
  { getState: () => ({ servers: stores.servers }) }) }));
vi.mock('../../stores/sessions', () => ({ useSessions: Object.assign((pick: (s: { tags: Record<string, never> }) => unknown) => pick({ tags: {} }),
  { getState: () => ({ tags: {} }) }) }));

vi.mock('react-native-svg', async (original) => ({
  ...await original<typeof import('react-native-svg')>(),
  Svg: ({ children, ...props }: { children?: ReactNode }) => createElement('svg', props, children),
  default: ({ children, ...props }: { children?: ReactNode }) => createElement('svg', props, children),
  Path: (props: { d: string }) => createElement('path', props),
}));
vi.mock('@hangar/core/src/paraglide/messages', async (importOriginal) => ({
  ...await importOriginal<object>(),
  criar_modo_exec_headless: () => 'Sem terminal',
  ask_perguntas: () => 'ask_perguntas',
  conta_padrao: () => 'conta_padrao',
  sessao_conta: (p: { n: string }) => `conta ${p.n}`,
  orq_row_badge: () => 'orq_row_badge',
  sessao_excluir_curto: () => 'sessao_excluir_curto',
  sessao_git: () => 'sessao_git',
  convite_parar: () => 'convite_parar',
  sessao_renomear: () => 'sessao_renomear',
  sessao_retomar: () => 'sessao_retomar',
  sessao_sem_id: () => 'sessao_sem_id',
  sessao_worktree: () => 'sessao_worktree',
  sessao_worktree_abrir: () => 'sessao_worktree_abrir',
  sessao_limite: () => 'sessao_limite',
  git_sync_titulo: (p: { ahead: number; behind: number }) => `sync ${p.ahead}/${p.behind}`,
  sessao_limite_volta: (p: { n: string }) => `sessao_limite_volta ${p.n}`,
  worktree_apagada: () => 'worktree_apagada',
  native_par_convidar: () => 'native_par_convidar',
  native_par_menu: () => 'native_par_menu',
  pair_from_owner: (p: { dono: string }) => `de ${p.dono}`,
  pair_leave_outside: (p: { dono: string }) => `sair ${p.dono}`,
  pair_undo_own: (p: { dono: string }) => `desfazer ${p.dono}`,
  pair_full_pending: () => 'pair_full_pending',
  pair_release: (p: { dono: string }) => `liberar ${p.dono}`,
  pair_level_view: () => 'pair_level_view',
  tags_context_ring: (p: { pct: number }) => `contexto ${p.pct}`,
  ctx_uso_contexto: () => 'uso de contexto',
}));

import { useUnistyles } from 'react-native-unistyles';
import { SessionRow } from './SessionRow';
import { clearKeptRowSummaries, trackSessionSummaries } from './keptSummary';
import { useRowOptions } from '../../stores/rowOptions';
import { ROW_OPTIONS, scheduledBadgeTime, type RowOption } from '@hangar/core';
import * as msg from '@hangar/core/src/paraglide/messages';
import { HANGAR_MARK_ARCS } from '../../ui/HangarMark';
import { clearWorkReviewSummaries, setWorkReviewSummaries } from '../workReview/summaries';
import { useVisualStore, visualKey } from '../visual/entries';
import { publishOpenSubagents } from '../../stores/openSubagents';
import { useVoiceOrb, voiceRowKey } from '../voice/voiceOrbStore';
import { subagentsCountLabel } from '@hangar/core';

// O tema de teste não traz as pílulas de estado, que pintam a marca da linha.
useUnistyles().theme.tokens.pill = {
  working: { bg: '#eef', fg: '#00f' },
  idle: { bg: '#efe', fg: '#0a0' },
  input: { bg: '#fec', fg: '#f90' },
  dead: { bg: '#fee', fg: '#f00' },
};

const base = { serverId: 's1', serverLabel: 'casa', serverColor: '#8b5cf6', tracked: true, state: 'idle' as const, last_activity: 1_700_000_000 };

async function render(session: AggSession, extra: Record<string, unknown> = {}) {
  const container = document.createElement('div');
  const root = createRoot(container);
  const noop = () => {};
  await act(async () =>
    root.render(createElement(SessionRow, { session, mostrarServidor: false, onPress: noop, onGit: noop, onExcluir: noop, onRenomear: noop, onResume: noop, onWorktree: noop, ...extra })),
  );
  return { container, root };
}

describe('SessionRow', () => {
  afterEach(() => { Platform.OS = 'android'; clearKeptRowSummaries(); });

  it('a voz marca só a linha que alcançou e a que disse ter mexido sem mexer', async () => {
    const { container, root } = await render({ ...base, name: 'api' });
    const mark = () => container.querySelector('[data-testid^="voice-row-"]')?.getAttribute('data-testid') ?? null;
    try {
      await act(async () => useVoiceOrb.setState({ reachedRow: voiceRowKey('s1', 'outra') }));
      expect(mark()).toBeNull();
      await act(async () => useVoiceOrb.setState({ warnedRow: voiceRowKey('s1', 'api') }));
      expect(mark()).toBe('voice-row-warned');
      await act(async () => useVoiceOrb.setState({ reachedRow: voiceRowKey('s1', 'api') }));
      expect(mark()).toBe('voice-row-reached');
    } finally {
      act(() => { useVoiceOrb.setState({ reachedRow: null, warnedRow: null }); root.unmount(); });
    }
  });

  it.each([false, true])('ícone de computador antecede o servidor sem mudar sua cor ou anúncio (compact=%s)', async (compact) => {
    const session: AggSession = { ...base, name: 'api', worktree: true, worktree_path: '/repo/api', branch: 'fix/api' };
    for (const os of ['ios', 'android'] as const) {
      Platform.OS = os;
      const { container, root } = await render(session, { compact, mostrarServidor: true });
      try {
        const server = Array.from(container.querySelectorAll('span')).find(el => el.textContent === base.serverLabel)!;
        const mark = server.previousElementSibling!;
        expect(mark).not.toBeNull();
        expect(mark.querySelector(os === 'ios' ? '[data-symbol="desktopcomputer"]' : 'svg')).not.toBeNull();
        expect(mark.getAttribute('aria-hidden')).toBe('true');
        expect(mark.getAttribute('data-important-for-accessibility')).toBe('no');
        const probe = document.createElement('span');
        probe.style.color = base.serverColor;
        expect(server.style.color).toBe(probe.style.color);
        expect(container.querySelector('button[aria-label^="api,"]')?.getAttribute('aria-label')?.split(base.serverLabel)).toHaveLength(2);
        if (os === 'android') {
          const monitor = mark.querySelector('svg')!;
          const branch = Array.from(server.parentElement!.querySelectorAll('svg')).at(-1)!;
          expect(monitor.getAttribute('width')).toBe('12');
          expect(monitor.getAttribute('stroke')).toBe(useUnistyles().theme.tokens.text.muted);
          expect(monitor.getAttribute('width')).toBe(branch.getAttribute('width'));
          expect(monitor.getAttribute('stroke')).toBe(branch.getAttribute('stroke'));
        }
      } finally { act(() => root.unmount()); }
      const hidden = await render(session, { compact });
      try {
        expect(hidden.container.textContent).not.toContain(base.serverLabel);
        expect(hidden.container.querySelector('[data-symbol="desktopcomputer"]')).toBeNull();
      } finally { act(() => hidden.root.unmount()); }
    }
  });

  it.each([false, true])('sinal de sessão sem terminal acompanha o nome e o rótulo acessível (compact=%s)', async (compact) => {
    for (const headless of [true, false, undefined]) {
      const { container, root } = await render({ ...base, name: 'api', headless }, { compact });
      try {
        const name = Array.from(container.querySelectorAll('span')).find(el => el.textContent === 'api');
        const signal = container.querySelector('[role="image"][aria-label="Sem terminal"]');
        const label = container.querySelector('button[aria-label^="api,"]')?.getAttribute('aria-label');
        if (headless) {
          expect(signal).not.toBeNull();
          expect(name?.nextElementSibling).toBe(signal);
          expect(label).toContain('Sem terminal');
        } else {
          expect(signal).toBeNull();
          expect(label).not.toContain('Sem terminal');
        }
      } finally { act(() => root.unmount()); }
    }
  });

  it.each([false, true])('última resposta aparece abaixo do nome em uma linha discreta (compact=%s)', async (compact) => {
    const reply = 'Voz do Hangar: como funciona hoje e o que dá para fazer';
    const { container, root } = await render(
      { ...base, name: 'voz-pesquisa', last_reply: reply, cwd: '/hangar', branch: 'main', conta: 'claude:/home/user/.claude' },
      { compact },
    );
    try {
      const name = Array.from(container.querySelectorAll('span')).find(el => el.textContent === 'voz-pesquisa');
      const subtitle = name?.parentElement?.nextElementSibling as HTMLElement | null;
      expect(subtitle?.textContent).toBe(`◆ ${reply}`);
      expect(subtitle?.getAttribute('data-number-of-lines')).toBe('1');
      expect(subtitle?.style.color).toBe(useUnistyles().theme.tokens.text.muted);
      expect(subtitle?.style.fontStyle).not.toBe('italic');
      expect(container.querySelector('button[aria-label^="voz-pesquisa,"]')?.getAttribute('aria-label')).toContain(reply);
      expect(container.querySelector('[data-testid="session-avatar"]')).not.toBeNull();
      expect(container.textContent).toContain('hangar · main');
      expect(container.querySelector('[aria-label="conta conta_padrao"]')).not.toBeNull();
    } finally { act(() => root.unmount()); }
  });

  it.each([
    { state: 'working', question: undefined, label: '2 agentes · local_bash: conferindo o servidor', expected: '2 agentes · local_bash: conferindo o servidor', italic: true },
    { state: 'idle', question: 'Qual conta usar?', label: undefined, expected: 'Qual conta usar?', italic: false },
    { state: 'awaiting_input', question: 'Pode continuar?', label: undefined, expected: `${msg.home_sessions_awaiting()} · Pode continuar?`, italic: false },
  ] as const)('subtítulo preserva pergunta e atividade antes da resposta ($state, $expected)', async ({ state, question, label, expected, italic }) => {
    const { container, root } = await render({ ...base, name: 'api', state, question, label, last_reply: 'Resposta anterior' });
    try {
      const subtitle = Array.from(container.querySelectorAll('span')).find(el => el.textContent === expected);
      expect(subtitle).toBeDefined();
      expect(subtitle?.getAttribute('data-number-of-lines')).toBe('1');
      const { status, text } = useUnistyles().theme.tokens;
      expect(subtitle?.style.color).toBe(state === 'awaiting_input' ? text.primary : question ? status.waiting : text.secondary);
      expect(subtitle?.style.fontStyle === 'italic').toBe(italic);
      expect(container.textContent).not.toContain('Resposta anterior');
      expect(container.textContent).not.toContain('◆');
    } finally { act(() => root.unmount()); }
  });

  it.each(['working', 'awaiting_input', 'dead'] as const)('não mostra resposta antiga no estado %s sem atividade ou pergunta', async (state) => {
    const { container, root } = await render({ ...base, name: 'api', state, last_reply: 'Resposta anterior' });
    try {
      expect(container.textContent).not.toContain('Resposta anterior');
      expect(container.textContent).not.toContain('◆');
    } finally { act(() => root.unmount()); }
  });

  it.each([undefined, null, ''])('sessão parada sem última resposta (%s) não ganha subtítulo vazio', async (last_reply) => {
    const { container, root } = await render({ ...base, name: 'api', last_reply });
    try {
      const name = Array.from(container.querySelectorAll('span')).find(el => el.textContent === 'api');
      expect(name?.parentElement?.nextElementSibling).toBeNull();
      expect(container.textContent).not.toContain('◆');
    } finally { act(() => root.unmount()); }
  });

  it.each([
    { provider: 'claude', label: 'Claude', path: 'm4.7144' },
    { provider: 'codex', label: 'Codex', path: 'M22.2819' },
    { provider: 'kimi', label: 'Kimi', path: 'M21.765' },
    { provider: 'pi', label: 'Pi', path: 'M1.167' },
    { provider: 'omp', label: 'OMP', path: 'M1.286' },
    { provider: undefined, label: 'Claude', path: 'M 4.00' },
  ] as const)('marca de $label só no avatar, inclusive na linha compacta', async ({ provider, label, ...mark }) => {
    for (const compact of [false, true]) {
      const { container, root } = await render({ ...base, name: 'api', provider, cwd: '/repo', branch: 'main' }, { compact });
      try {
        const name = Array.from(container.querySelectorAll('span')).find(el => el.textContent === 'api');
        const glyph = container.querySelector('[data-testid="session-avatar"]');
        expect(glyph).not.toBeNull();
        expect(name?.previousElementSibling).toBeNull();
        expect(glyph?.querySelector('path')?.getAttribute('d')).toMatch(new RegExp(`^${mark.path}`));
        expect(container.textContent).not.toContain(label);
        expect(container.textContent).toContain('repo · main');
        expect(container.querySelector('button[aria-label^="api,"]')?.getAttribute('aria-label')).toContain(label);
      } finally { act(() => root.unmount()); }
    }
  });

  it.each(['gpt', 'local-gpt', 'gpt-6-1-sol', 'GPT-6', 'openai', 'codex'])('motor %s usa OpenAI na cor do texto no avatar e preserva a engrenagem', async (engine) => {
    Platform.OS = 'ios';
    const { container, root } = await render({ ...base, name: 'api', provider: 'claude', engine });
    try {
      const name = Array.from(container.querySelectorAll('span')).find(el => el.textContent === 'api');
      expect(name?.previousElementSibling).toBeNull();
      const logo = container.querySelector('[data-testid="session-avatar"] svg');
      expect(logo?.querySelector('path')?.getAttribute('d')).toMatch(/^M22.2819/);
      expect(logo?.getAttribute('fill')).toBe('#000');
      expect(container.querySelector('[data-symbol="gearshape"]')?.parentElement?.textContent).toBe(engine);
      const label = container.querySelector('button[aria-label^="api,"]')?.getAttribute('aria-label');
      expect(label).toContain('Claude');
      expect(label).toContain(engine);
    } finally { act(() => root.unmount()); }
  });

  it.each(['unknown', 'orq'])('provider %s sem marca usa os arcos do Hangar no avatar', async (provider) => {
    Platform.OS = 'ios';
    const { container, root } = await render({ ...base, name: 'api', provider: provider as AggSession['provider'] });
    try {
      const name = Array.from(container.querySelectorAll('span')).find(el => el.textContent === 'api');
      expect(name?.previousElementSibling).toBeNull();
      expect(container.querySelector('[data-testid="session-avatar"] path')?.getAttribute('d')).toBe(HANGAR_MARK_ARCS[0].d);
      expect(container.textContent).not.toContain('unknown');
      expect(container.textContent).not.toContain('?');
    } finally { act(() => root.unmount()); }
  });

  it('motor Claude mantém a engrenagem nos metadados e o provedor na acessibilidade', async () => {
    Platform.OS = 'ios';
    const { container, root } = await render({ ...base, name: 'api', provider: 'claude', engine: 'gpt-6-1-sol', cwd: '/repo', branch: 'main' });
    try {
      expect(container.textContent).not.toContain('Claude');
      const row = container.querySelector('button[aria-label^="api,"]');
      expect(row?.getAttribute('aria-label')).toContain('gpt-6-1-sol');
      expect(row?.getAttribute('aria-label')).toContain('Claude');
      const mark = container.querySelector('[data-symbol="gearshape"]');
      expect(mark).not.toBeNull();
      const engine = Array.from(mark!.parentElement!.querySelectorAll('span')).find(el => el.textContent === 'gpt-6-1-sol');
      expect(engine?.style.color).toBe('#00f');
      expect(engine?.style.fontWeight).toBe('600');
      expect(container.textContent).toContain('repo · main');
    } finally {
      act(() => root.unmount());
    }
  });

  it.each([false, true])('motor não encolhe e metadados longos cedem largura (compact=%s)', async (compact) => {
    Platform.OS = 'ios';
    const { container, root } = await render(
      { ...base, name: 'api', provider: 'claude', engine: 'gpt-6-1-sol',
        cwd: '/repos/projeto-com-pasta-muito-longa', branch: 'fix/branch-com-nome-muito-longo' },
      { compact },
    );
    try {
      const mark = container.querySelector('[data-symbol="gearshape"]');
      const engine = mark?.parentElement;
      const text = Array.from(engine?.querySelectorAll('span') ?? []).find(el => el.textContent === 'gpt-6-1-sol');
      expect(engine?.style.flexShrink).toBe('0');
      expect(text?.style.flexShrink).toBe('0');
      const metadata = engine?.nextElementSibling as HTMLElement | null;
      expect(metadata?.textContent).toBe(' · projeto-com-pasta-muito-longa · fix/branch-com-nome-muito-longo');
      expect(metadata?.style.flexShrink).toBe('1');
      expect(metadata?.getAttribute('data-number-of-lines')).toBe('1');
    } finally {
      act(() => root.unmount());
    }
  });

  it.each([
    { engine: undefined, label: 'Claude' },
    { engine: 'gpt-6-1-sol', label: 'gpt-6-1-sol' },
  ])('servidor vai na placa que fecha a linha e encolhe sem separador (provedor=$label)', async ({ engine, label }) => {
    Platform.OS = 'ios';
    const serverLabel = 'servidor-com-nome-longo-para-disputar-a-largura';
    const { container, root } = await render(
      { ...base, name: 'api', provider: 'claude', engine, serverLabel, cwd: '/repo' },
      { mostrarServidor: true },
    );
    try {
      const server = Array.from(container.querySelectorAll('span')).find(el => el.textContent?.startsWith(serverLabel));
      expect(server?.textContent).toBe(serverLabel);
      expect(server?.getAttribute('data-number-of-lines')).toBe('1');
      expect(server?.style.flexShrink).toBe('1');
      const plate = server?.parentElement?.parentElement as HTMLElement | null;
      const row = plate?.parentElement as HTMLElement | null;
      expect(row?.lastElementChild).toBe(plate);
      expect([...(row?.querySelectorAll('span') ?? [])].some(el => el.textContent === ' · ')).toBe(false);
      expect(row?.textContent?.slice(0, row.textContent.indexOf(serverLabel))).toContain(engine || 'repo');
      if (engine) {
        const mark = row?.querySelector('[data-symbol="gearshape"]');
        expect(mark).not.toBeNull();
        expect(mark?.parentElement?.textContent).toBe('gpt-6-1-sol');
      }
      expect(container.querySelector('button[aria-label^="api,"]')?.getAttribute('aria-label')).toContain(label);
    } finally {
      act(() => root.unmount());
    }
  });

  it.each([
    { provider: 'claude', engine: undefined, label: 'Claude' },
    { provider: 'codex', engine: 'gpt-6-1-sol', label: 'Codex' },
    { provider: 'orq', engine: undefined, label: null },
  ] as const)('marca de motor preserva provedor $provider sem motor Claude', async ({ provider, engine, label }) => {
    Platform.OS = 'ios';
    const { container, root } = await render({ ...base, name: 'api', provider, engine });
    try {
      expect(container.querySelector('[data-symbol="gearshape"]')).toBeNull();
      expect(container.textContent).not.toContain('gpt-6-1-sol');
      const accessible = container.querySelector('button[aria-label^="api,"]')?.getAttribute('aria-label');
      if (label) {
        expect(container.textContent).not.toContain(label);
        expect(accessible).toContain(label);
      } else {
        expect(accessible).not.toContain('Orq');
      }
    } finally {
      act(() => root.unmount());
    }
  });

  it.each([
    { conta: 'claude:/home/user/.claude-claude-200-3', label: '200-3', name: 'claude-200-3', color: '#97c69d' },
    { conta: 'claude:C:\\Users\\user\\.claude-claude-200-3\\', label: '200-3', name: 'claude-200-3', color: '#97c69d' },
    { conta: 'claude:/home/user/.claude/', label: 'conta_padrao', name: 'conta_padrao', color: '#9ba9d9' },
    { conta: 'codex:C:\\Users\\user\\.codex\\', label: 'conta_padrao', name: 'conta_padrao', color: '#d3a781' },
    { conta: 'codex:C:\\Users\\user\\.codex-claude-x\\', label: 'claude-x', name: 'claude-x', color: '#ccbf87' },
    { conta: 'codex:/home/user/.codex-codex-x', label: 'x', name: 'codex-x', color: '#80bbc3' },
  ])('conta $conta fecha a linha de metadados com nome curto e ponto da cor PWA', async ({ conta, label, name, color }) => {
    const { container, root } = await render({ ...base, name: 'api', provider: 'claude', conta, cwd: '/repo', branch: 'main' });
    try {
      const chip = container.querySelector<HTMLElement>(`[aria-label="conta ${name}"]`);
      expect(chip).not.toBeNull();
      expect(chip!.textContent).toBe(label);
      expect(chip!.querySelector<HTMLElement>('span')?.style.color).toBe('#666');
      expect(chip!.querySelector<HTMLElement>('div')?.style.backgroundColor).toBe(color);
      expect(chip!.style.maxWidth).toBe('96px');
      expect(chip!.style.flexShrink, 'os metadados cedem antes da conta').toBe('0');
      expect(chip!.nextElementSibling, 'a conta fecha a linha').toBeNull();
      // A conta mora na placa, último pedaço da linha de metadados.
      const line = chip!.parentElement!.parentElement!;
      expect(line.lastElementChild).toBe(chip!.parentElement);
      expect(line.textContent).toContain('repo · main');
      expect(line.textContent).not.toContain('api');
      expect(container.querySelector('button[aria-label^="api,"]')?.getAttribute('aria-label')).toContain(`conta ${name}`);
    } finally {
      act(() => root.unmount());
    }
  });

  it('etiqueta da conta e da máquina vindas do servidor vencem o cálculo local', async () => {
    Platform.OS = 'android';
    const { container, root } = await render({
      ...base, name: 'api', provider: 'claude', conta: 'claude:/home/user/.claude-claude-200-3', cwd: '/repo', branch: 'main',
      accountTag: { name: 'ana', icon: 'key-round', color: 'blue' },
      machineTag: { name: 'Casa', icon: 'house', color: null },
    }, { mostrarServidor: true });
    try {
      const chip = container.querySelector<HTMLElement>('[aria-label="conta ana"]');
      expect(chip!.textContent).toBe('ana');
      expect(chip!.querySelector('svg')?.getAttribute('stroke')).toBe('#3b82f6');
      const plate = chip!.parentElement!;
      expect(plate.textContent).toBe(`${base.serverLabel}ana`);
      expect(container.querySelector('button[aria-label^="api,"]')?.getAttribute('aria-label')).toContain('conta ana');
    } finally {
      act(() => root.unmount());
    }
  });

  it('anel de contexto entra no rótulo da linha só com leitura', async () => {
    const lida = await render({ ...base, name: 'api', provider: 'claude', context: { used: 150_000, window: 200_000 } });
    const sem = await render({ ...base, name: 'web', provider: 'claude' });
    try {
      expect(lida.container.querySelector('button[aria-label^="api,"]')?.getAttribute('aria-label')).toContain('contexto 75');
      expect(sem.container.querySelector('button[aria-label^="web,"]')?.getAttribute('aria-label')).not.toContain('contexto');
    } finally {
      act(() => { lida.root.unmount(); sem.root.unmount(); });
    }
  });

  it.each([undefined, null, 'chave:gpt-6-1-sol', 'kimi:api'])('chip de conta ignora identidade %s', async (conta) => {
    const { container, root } = await render({ ...base, name: 'api', provider: 'claude', engine: 'gpt-6-1-sol', conta });
    try {
      expect(container.querySelector('[aria-label^="conta "]')).toBeNull();
      expect(container.textContent).not.toContain('conta_padrao');
    } finally {
      act(() => root.unmount());
    }
  });

  it('selo do grupo entra no rótulo da linha: escondido do leitor, ele só existia na tela', async () => {
    const { container, root } = await render({ ...base, name: 'api', provider: 'claude', pair_peers: ['web'], pair_task: 'migracao-login' });
    try {
      expect(container.querySelector('button')?.getAttribute('aria-label')).toContain('migracao-login');
    } finally {
      act(() => root.unmount());
    }
  });

  it('orquestrador sem pasta: selo próprio e sem ações de menu no toque longo', async () => {
    const { container, root } = await render({ ...base, name: 'g1-orq', provider: 'orq', pair_gid: 'g1', orq_arbiter: 'arb' });
    expect(container.textContent).toContain('orq_row_badge');
    expect(container.querySelector('[data-menu]')?.getAttribute('data-menu')).toBe('');
    expect(container.querySelectorAll('[data-action]')).toHaveLength(0);
    act(() => root.unmount());
  });

  it('mantém o wrapper raiz estável quando o menu passa de 0 para >0 ações sem recriar a subárvore', async () => {
    const container = document.createElement('div');
    const root = createRoot(container);
    const orqNoCwd: AggSession = { ...base, name: 'g1-orq', provider: 'orq', pair_gid: 'g1', orq_arbiter: 'arb' };
    const orqWithCwd: AggSession = { ...orqNoCwd, cwd: '/repo' };
    try {
      await act(async () => root.render(createElement(SessionRow, {
        session: orqNoCwd, mostrarServidor: true, onPress: vi.fn(), onGit: vi.fn(), onRenomear: vi.fn(), onExcluir: vi.fn(),
      })));
      const buttonBefore = container.querySelector('button');
      expect(buttonBefore).not.toBeNull();
      expect(container.querySelector('[data-menu]')?.getAttribute('data-menu')).toBe('');

      await act(async () => root.render(createElement(SessionRow, {
        session: orqWithCwd, mostrarServidor: true, onPress: vi.fn(), onGit: vi.fn(), onRenomear: vi.fn(), onExcluir: vi.fn(),
      })));
      const buttonAfter = container.querySelector('button');
      expect(container.querySelector('[data-menu]')?.getAttribute('data-menu')).toBe('git');
      expect(buttonAfter).toBe(buttonBefore);
    } finally {
      act(() => root.unmount());
    }
  });

  it('toque longo entrega a sessão a quem monta o menu; linha sem nenhuma ação não abre nada', async () => {
    const onMenu = vi.fn();
    const hold = (container: HTMLElement) => act(async () => {
      container.querySelector('button')!.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true }));
    });
    const own = await render({ ...base, name: 'api', provider: 'claude' }, { onMenu });
    await hold(own.container);
    expect(onMenu).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ name: 'api' }));
    act(() => own.root.unmount());
    onMenu.mockClear();
    const orq = await render({ ...base, name: 'g1-orq', provider: 'orq', pair_gid: 'g1', orq_arbiter: 'arb' }, { onMenu });
    await hold(orq.container);
    expect(onMenu).not.toHaveBeenCalled();
    act(() => orq.root.unmount());
  });

  it('sessão sem vínculo não abre a conversa, mas o toque longo ainda abre o menu', async () => {
    const onMenu = vi.fn();
    const onPress = vi.fn();
    const { container, root } = await render({ ...base, name: 'nova', provider: 'claude', tracked: false }, { onMenu, onPress });
    const row = container.querySelector<HTMLButtonElement>('button[aria-label^="nova,"]')!;
    await act(async () => { row.click(); });
    expect(onPress).not.toHaveBeenCalled();
    await act(async () => { row.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true })); });
    expect(onMenu).toHaveBeenCalledOnce();
    act(() => root.unmount());
  });

  it('ação que deixou de valer não age', async () => {
    const onWorkReview = vi.fn();
    const session: AggSession = { ...base, name: 'api' };
    useVisualStore.setState({
      entries: { [visualKey(session.serverId, session.name)]: { listing: { pairs: [{ id: 'p1', label: 'home', before: null, after: null, updated_at: 1 }] } } as never },
    });
    const { container, root } = await render(session, { onWorkReview });
    try {
      const stale = container.querySelector<HTMLButtonElement>('[data-action="visual"]');
      expect(stale).not.toBeNull();
      await act(async () => {
        setWorkReviewSummaries(session.serverId, { [session.name]: { state: 'done', badge: { text: 'OK', tone: 'ok' } } as never });
      });
      expect(container.querySelector('[data-action="visual"]')).toBeNull();
    } finally {
      clearWorkReviewSummaries();
      useVisualStore.setState({ entries: {} });
      act(() => root.unmount());
    }
  });

  it('telas guardadas, sem revisão do conector: o menu abre a folha', async () => {
    const onWorkReview = vi.fn();
    useVisualStore.setState({ entries: { [visualKey('s1', 'api')]: { listing: { pairs: [{ id: 'p1' }] } } as never } });
    try {
      const { container, root } = await render({ ...base, name: 'api', provider: 'claude' }, { onWorkReview });
      await act(async () => { container.querySelector<HTMLButtonElement>('[data-action="visual"]')!.click(); });
      expect(onWorkReview).toHaveBeenCalledWith(expect.objectContaining({ name: 'api' }));
      act(() => root.unmount());
    } finally { useVisualStore.setState({ entries: {} }); }
  });

  it('orquestrador com cwd: menu só com Git', async () => {
    const { container, root } = await render({ ...base, name: 'g1-orq', provider: 'orq', pair_gid: 'g1', orq_arbiter: 'arb', cwd: '/repo' });
    expect(container.querySelector('[data-menu]')?.getAttribute('data-menu')).toBe('git');
    act(() => root.unmount());
  });

  it('sessão comum: renomear e excluir no toque longo, sem botões de arrasto', async () => {
    const { container, root } = await render({ ...base, name: 'api', provider: 'claude' });
    expect(container.textContent).not.toContain('orq_row_badge');
    expect(container.querySelector('[data-menu]')?.getAttribute('data-menu')).toBe('rename delete');
    expect(container.querySelector('[aria-label="sessao_excluir_curto"]')).toBeNull();
    act(() => root.unmount());
  });

  it('tarefa agendada: selo com a hora, rótulo para o leitor de tela e item que abre as tarefas', async () => {
    vi.useFakeTimers({ toFake: ['Date'] });
    vi.setSystemTime(new Date('2027-03-10T12:00:00Z'));
    try {
      const onScheduled = vi.fn();
      const at = '2027-03-11T15:00:00Z';
      const time = scheduledBadgeTime(at)!;
      const { container, root } = await render({ ...base, name: 'api', provider: 'claude', scheduled: { task: 't1', name: 'Resumo', next_run_at: at } }, { onScheduled });
      expect(time).toMatch(/^\d{2}\/\d{2} \d{2}:\d{2}$/);
      expect(container.textContent).toContain(time);
      expect(container.querySelector('button[aria-label^="api,"]')?.getAttribute('aria-label')).toContain(msg.scheduled_row_badge_next({ name: 'Resumo', time }));
      expect(container.querySelector('[data-menu]')?.getAttribute('data-menu')).toBe('rename scheduled delete');
      await act(async () => { container.querySelector<HTMLButtonElement>('[data-action="scheduled"]')!.click(); });
      expect(onScheduled).toHaveBeenCalledWith(expect.objectContaining({ name: 'api' }));
      act(() => root.unmount());
      // Sem próxima execução fica só o ícone; sem dono da sessão, o menu não oferece a tela.
      const paused = await render({ ...base, name: 'api', provider: 'claude', scheduled: { task: 't1', name: 'Resumo', next_run_at: null } });
      expect(paused.container.querySelector('button[aria-label^="api,"]')?.getAttribute('aria-label')).toContain(msg.scheduled_row_badge({ name: 'Resumo' }));
      expect(paused.container.querySelector('[data-menu]')?.getAttribute('data-menu')).toBe('rename delete');
      act(() => paused.root.unmount());
    } finally { vi.useRealTimers(); }
  });

  it.each([
    ['codex', false],
    ['kimi', false],
    ['antigravity', false],
    ['pi', true],
    ['claude', true],
  ])('sem vínculo: %s abre a conversa? bloqueada=%s', async (provider, bloqueada) => {
    const { container, root } = await render({ ...base, name: 'nova', provider: provider as AggSession['provider'], tracked: false });
    const linha = container.querySelector<HTMLButtonElement>('button[aria-label^="nova,"]');
    expect(linha).not.toBeNull();
    expect(linha!.disabled).toBe(bloqueada);
    act(() => root.unmount());
  });

  it.each([
    ['claude', true],
    ['antigravity', false],
  ])('sem vínculo: %s oferece Retomar? %s', async (provider, oferece) => {
    const { container, root } = await render({ ...base, name: 'nova', provider: provider as AggSession['provider'], tracked: false });
    expect(!!container.querySelector('[aria-label="sessao_retomar"]')).toBe(oferece);
    act(() => root.unmount());
  });

  it('worktree vira ação do menu, e a branch ganha o ícone de ramo', async () => {
    Platform.OS = 'ios';
    const onWorktree = vi.fn();
    const { container, root } = await render(
      { ...base, name: 'api', provider: 'claude', worktree: true, worktree_path: '/r/hangar-x', cwd: '/r/hangar', branch: 'feat/x' }, { onWorktree });
    try {
      expect(container.textContent).not.toContain('hangar-x');
      const icon = container.querySelector('[data-symbol="arrow.triangle.branch"]');
      expect(icon?.nextElementSibling?.textContent).toBe('feat/x');
    } finally { act(() => root.unmount()); }
    Platform.OS = 'android';
    const again = await render(
      { ...base, name: 'api', provider: 'claude', worktree: true, worktree_path: '/r/hangar-x', cwd: '/r/hangar', branch: 'feat/x' }, { onWorktree });
    expect(again.container.querySelector('[data-menu]')?.getAttribute('data-menu')).toBe('rename git worktree delete');
    await act(async () => { again.container.querySelector<HTMLButtonElement>('[data-action="worktree"]')!.click(); });
    expect(onWorktree).toHaveBeenCalledWith(expect.objectContaining({ name: 'api' }), '/r/hangar-x');
    act(() => again.root.unmount());
  });

  it('worktree sem branch (HEAD destacado) mostra o nome da worktree no lugar da branch', async () => {
    Platform.OS = 'ios';
    const { container, root } = await render(
      { ...base, name: 'api', provider: 'claude', worktree: true, worktree_path: '/r/hangar-x', cwd: '/r/hangar', branch: null }, { onWorktree: undefined });
    try {
      const icon = container.querySelector('[data-symbol="arrow.triangle.branch"]');
      expect(icon?.nextElementSibling?.textContent).toBe('hangar-x');
    } finally { act(() => root.unmount()); }
  });

  it('git como no PWA: commits a enviar e a trazer e linhas alteradas na linha de metadados', async () => {
    Platform.OS = 'ios';
    const { container, root } = await render({ ...base, name: 'api', provider: 'claude', cwd: '/repo', branch: 'main',
      git_ahead: 2, git_behind: 1, git_added: 10, git_removed: 3 });
    try {
      const after = (symbol: string) => {
        const icon = container.querySelector(`[data-symbol="${symbol}"]`);
        return icon?.nextElementSibling?.textContent;
      };
      expect(after('arrow.up'), 'a enviar').toBe('2');
      expect(after('arrow.down'), 'a trazer').toBe('1');
      expect(container.textContent).toContain('+10');
      expect(container.textContent).toContain('−3');
      expect(container.querySelector('button[aria-label^="api,"]')?.getAttribute('aria-label')).toContain('sync 2/1');
    } finally { act(() => root.unmount()); }
  });

  it('git em dia ou sem upstream não desenha nada', async () => {
    Platform.OS = 'ios';
    const { container, root } = await render({ ...base, name: 'api', provider: 'claude', cwd: '/repo', branch: 'main',
      git_ahead: 0, git_behind: null, git_added: 0, git_removed: null });
    try {
      expect(container.querySelector('[data-symbol="arrow.up"]')).toBeNull();
      expect(container.querySelector('[data-symbol="arrow.down"]')).toBeNull();
      expect(container.textContent).not.toMatch(/[+−]\d/);
      expect(container.querySelector('button[aria-label^="api,"]')?.getAttribute('aria-label')).not.toContain('sync');
    } finally { act(() => root.unmount()); }
  });

  it('servidor de convite: sem ação de worktree', async () => {
    const { container, root } = await render(
      { ...base, name: 'api', provider: 'claude', worktree: true, worktree_path: '/r/hangar-x', cwd: '/r/hangar', serverInvite: true }, { onWorktree: undefined });
    expect(container.querySelector('[data-action="worktree"]')).toBeNull();
    act(() => root.unmount());
  });

  it.each([
    { state: 'working', limited: false, ring: '#00f', badge: null, dot: true },
    { state: 'awaiting_input', limited: false, ring: '#0cc', badge: 'bubble.left.fill', dot: false },
    { state: 'idle', limited: false, ring: '#ccc', badge: 'checkmark', dot: false },
    { state: 'idle', limited: true, ring: '#f90', badge: 'hourglass', dot: false },
    { state: 'working', limited: true, ring: '#00f', badge: null, dot: true },
    { state: 'awaiting_input', limited: true, ring: '#0cc', badge: 'bubble.left.fill', dot: false },
    { state: 'dead', limited: true, ring: '#ccc', badge: null, dot: false },
  ] as const)('avatar para $state (limite=$limited) conserva estado e limite no VoiceOver', async ({ state, limited, ring, badge, dot }) => {
    Platform.OS = 'ios';
    const { container, root } = await render({ ...base, name: 'api', provider: 'claude', state, limited, limit_reset: limited ? '14:00' : undefined });
    try {
      const avatar = container.querySelector<HTMLElement>('[data-testid="session-avatar"]');
      expect(avatar).not.toBeNull();
      expect(avatar?.querySelector<HTMLElement>('[data-testid="session-avatar-ring"]')?.style.borderColor).toBe(ring);
      expect(!!avatar?.querySelector('[data-testid="session-avatar-dot"]')).toBe(dot);
      const seal = avatar?.querySelector<HTMLElement>('[data-testid="session-avatar-badge"]');
      if (badge) {
        expect(seal?.querySelector(`[data-symbol="${badge}"]`)).not.toBeNull();
        expect(seal?.style.backgroundColor).toBe(state === 'awaiting_input' ? '#0cc' : limited ? '#f90' : '#0a0');
      } else expect(seal).toBeNull();
      expect(avatar?.getAttribute('aria-hidden')).toBe('true');
      const lines = [...container.querySelectorAll('span')].map((el) => el.textContent);
      expect(lines).not.toContain(rotuloEstado(state));
      const label = container.querySelector('button[aria-label^="api,"]')?.getAttribute('aria-label');
      expect(label).toContain(rotuloEstado(state));
      if (limited) expect(label).toContain('sessao_limite_volta 14:00');
    } finally { act(() => root.unmount()); }
  });

  it('separa servidor e branch de worktree mesmo quando a pasta repete o nome', async () => {
    Platform.OS = 'ios';
    const { container, root } = await render({ ...base, name: 'hangar-x', provider: 'codex', serverLabel: 'notebook-jefferson',
      cwd: '/r/hangar-x', worktree: true, worktree_path: '/r/hangar-x', branch: 'feat/mobile-avatar-estado' }, { mostrarServidor: true });
    try {
      const server = [...container.querySelectorAll('span')].find(el => el.textContent === 'notebook-jefferson');
      const plate = server?.parentElement?.parentElement as HTMLElement | null;
      const branch = plate?.parentElement?.querySelector('[data-symbol="arrow.triangle.branch"]');
      expect(branch).not.toBeNull();
      expect(plate?.contains(branch ?? null)).toBe(false);
    } finally { act(() => root.unmount()); }
  });

  it('convite oferece parar de acompanhar, nunca excluir a sessão', async () => {
    const onExcluir = vi.fn();
    const session = { ...base, name: 'convidada', provider: 'claude' as const, serverInvite: true };
    const { container, root } = await render(session, { onExcluir });
    expect(container.querySelector('[data-action="delete"]')).toBeNull();
    const stop = container.querySelector<HTMLButtonElement>('[data-action="stop-following"]');
    expect(stop?.textContent).toBe('convite_parar');
    await act(async () => stop!.click());
    expect(onExcluir).toHaveBeenCalledExactlyOnceWith(session);
    act(() => root.unmount());
  });

  it('sessão de fora: marca do dono e só "Sair do pareamento" no menu', async () => {
    const onPair = vi.fn();
    const { container, root } = await render({ ...base, name: 'web', provider: 'claude', cwd: '/r/web', guest_kind: 'pair',
      outside: { alias: 'casa', owner: 'Ana', localServerId: 's1', localSession: 'api' } }, { onPair });
    expect(container.textContent).toContain('de Ana');
    expect(container.querySelector('[data-menu]')?.getAttribute('data-menu')).toBe('leave');
    act(() => root.unmount());
  });

  it('sessão própria com par: convidar, aceitar e desfazer um por dono', async () => {
    const pair = (owner: string, session: string) => ({ alias: owner.toLowerCase(), owner, session, address: 'https://x.ts.net:8443', level: 'view' as const, pending: false });
    const { container, root } = await render({ ...base, name: 'api', provider: 'claude',
      pair_externals: [pair('Ana', 'web'), pair('Bia', 'docs')] }, { onPair: vi.fn() });
    expect(container.querySelector('[data-menu]')?.getAttribute('data-menu')).toBe('rename pair-invite pair-accept undo:0 undo:1 delete');
    act(() => root.unmount());
  });

  it('acesso completo pendente mostra o selo e o botão Liberar', async () => {
    const onPair = vi.fn();
    const pair = { alias: 'casa', owner: 'Ana', session: 'web', address: 'https://x.ts.net:8443', level: 'full' as const, pending: true };
    const { container, root } = await render({ ...base, name: 'api', provider: 'claude', pair_externals: [pair] }, { onPair });
    expect(container.textContent).toContain('pair_full_pending');
    await act(async () => { (container.querySelector('[aria-label="liberar Ana"]') as HTMLElement).click(); });
    expect(onPair).toHaveBeenCalledWith(expect.objectContaining({ name: 'api' }), { kind: 'release', pair });
    act(() => root.unmount());
  });

  it('par da empresa: marca, menus e Liberar nomeiam a pessoa; sem ela, a máquina', async () => {
    const person = { account: 'ana', display_name: 'Ana Souza', org_slug: 'acme' };
    const fora = await render({ ...base, name: 'web', provider: 'claude', guest_kind: 'pair',
      outside: { alias: 'casa', owner: 'maquina-casa', localServerId: 's1', localSession: 'api', person } }, { onPair: vi.fn() });
    try {
      expect(fora.container.textContent).toContain('de Ana Souza');
      expect(fora.container.querySelector('[data-action="leave"]')?.textContent).toBe('sair Ana Souza');
      expect(fora.container.querySelector('button[aria-label^="web,"]')?.getAttribute('aria-label')).toContain('de Ana Souza');
      expect(fora.container.textContent).not.toContain('maquina-casa');
    } finally { act(() => fora.root.unmount()); }
    const pair = { alias: 'casa', owner: 'maquina-casa', session: 'web', address: 'https://x.ts.net:8443', level: 'full' as const, pending: true };
    const own = await render({ ...base, name: 'api', provider: 'claude', pair_externals: [{ ...pair, person }, { ...pair, alias: 'bia', owner: 'maquina-bia', session: 'docs' }] }, { onPair: vi.fn() });
    try {
      expect(own.container.querySelector('[data-action="undo:0"]')?.textContent).toBe('desfazer Ana Souza · web');
      expect(own.container.querySelector('[data-action="undo:1"]')?.textContent).toBe('desfazer maquina-bia · docs');
      expect(own.container.querySelector('[aria-label="liberar Ana Souza"]')).not.toBeNull();
      expect(own.container.querySelector('[aria-label="liberar maquina-bia"]')).not.toBeNull();
    } finally { act(() => own.root.unmount()); }
  });

  it('a revisão do trabalho vira chip que abre a folha; a sessão de fora não mostra', async () => {
    setWorkReviewSummaries('s1', {
      api: { review_id: 'r-7', state: 'waiting', badge: { text: 'mock: 2 para você', tone: 'warning' }, updated_at: 'x' },
    });
    try {
      const onWorkReview = vi.fn();
      const { container, root } = await render({ ...base, name: 'api', provider: 'claude' }, { onWorkReview });
      const chip = container.querySelector('[aria-label="mock: 2 para você"]') as HTMLElement;
      expect(chip).not.toBeNull();
      await act(async () => { chip.click(); });
      expect(onWorkReview).toHaveBeenCalledWith(expect.objectContaining({ name: 'api' }));
      act(() => root.unmount());

      const outside = await render({ ...base, name: 'api', provider: 'claude', outside: { owner: 'Ana', alias: 'casa', localServerId: 's1', localSession: 'web' } }, { onWorkReview });
      expect(outside.container.textContent).not.toContain('mock: 2 para você');
      act(() => outside.root.unmount());
    } finally {
      clearWorkReviewSummaries();
    }
  });

  it('desenha pelo layout escolhido: peça trazida de Ocultos aparece e a ocultada some', async () => {
    const session = { ...base, name: 'api', provider: 'claude' as const, last_reply: 'Resposta anterior', queue_waiting: 3 };
    const plain = await render(session);
    expect(plain.container.textContent).toContain('Resposta anterior');
    expect(plain.container.textContent).not.toContain('⏳');
    act(() => plain.root.unmount());
    const edit = (view: RowViewLayout, piece: 'summary' | 'queue', to: [ 'hidden' | 'line2', number ]) => {
      const r = moveItem(view, findPiece(view, piece)!, to);
      if (!r.ok) throw new Error(r.refusal.kind);
      return r.view;
    };
    const layout = edit(edit(defaultRowLayout(true).list, 'summary', ['hidden', 0]), 'queue', ['line2', 0]);
    const custom = await render(session, { layout });
    expect(custom.container.textContent).not.toContain('Resposta anterior');
    expect(custom.container.textContent).toContain('⏳ 3');
    act(() => custom.root.unmount());
  });

  it('sessão viva com o registro da troca de conversa ilegível diz isso na linha; outro problema dela segue só na conversa', async () => {
    const shown = await render({ ...base, name: 'api', provider: 'claude', problema: 'transfer_record_unreadable' });
    expect(shown.container.textContent).toContain(msg.problema_transfer_record_unreadable());
    act(() => shown.root.unmount());
    const other = await render({ ...base, name: 'api', provider: 'claude', problema: 'runtime_falhou' });
    expect(other.container.textContent).not.toContain(msg.problema_runtime_falhou());
    act(() => other.root.unmount());
    const asking = await render({ ...base, name: 'api', provider: 'claude', state: 'awaiting_input', question: 'Pode continuar?', problema: 'transfer_record_unreadable' });
    expect(asking.container.textContent).toContain('Pode continuar?');
    act(() => asking.root.unmount());
    // Respondida, a pergunta guardada não esconde o aviso.
    const answered = await render({ ...base, name: 'api', provider: 'claude', problema: 'transfer_record_unreadable' });
    expect(answered.container.textContent).toContain(msg.problema_transfer_record_unreadable());
    act(() => answered.root.unmount());
  });

  it('worktree apagada aparece como texto', async () => {
    const { container, root } = await render({ ...base, name: 'api', provider: 'claude', worktree_gone: true, worktree_path: '/r/hangar-x' });
    expect(container.textContent).toContain('worktree_apagada');
    expect(container.querySelector('[aria-label^="sessao_worktree"]')).toBeNull();
    act(() => root.unmount());
  });

  it('mantém a segunda linha do card quando a atividade some entre etapas e só limpa ao trocar de conversa', async () => {
    const container = document.createElement('div');
    const root = createRoot(container);
    const noop = () => {};
    const draw = (session: AggSession) => {
      trackSessionSummaries([session], new Set([session.serverId]), new Set([session.serverId]));
      return act(async () =>
        root.render(createElement(SessionRow, { session, mostrarServidor: false, onPress: noop })),
      );
    };
    try {
      await draw({ ...base, name: 'PM-20206', provider: 'antigravity', state: 'working', label: 'Loading...', jsonl: '/a.pb' });
      let subtitle = Array.from(container.querySelectorAll('span')).find(el => el.textContent === 'Loading...') as HTMLElement | undefined;
      expect(subtitle).toBeDefined();
      expect(subtitle?.style.fontStyle).toBe('italic');

      // Label some no poll seguinte: mantém o texto para o card não encolher.
      await draw({ ...base, name: 'PM-20206', provider: 'antigravity', state: 'working', label: null, jsonl: '/a.pb' });
      subtitle = Array.from(container.querySelectorAll('span')).find(el => el.textContent === 'Loading...') as HTMLElement | undefined;
      expect(subtitle).toBeDefined();
      expect(subtitle?.style.fontStyle).toBe('italic');

      // Turno encerra antes da resposta chegar: mantém o texto, agora sem itálico.
      await draw({ ...base, name: 'PM-20206', provider: 'antigravity', state: 'idle', label: null, last_reply: null, jsonl: '/a.pb' });
      subtitle = Array.from(container.querySelectorAll('span')).find(el => el.textContent === 'Loading...') as HTMLElement | undefined;
      expect(subtitle).toBeDefined();
      expect(subtitle?.style.fontStyle).not.toBe('italic');

      // Resposta chega e se mantém (com ◆) quando o próximo turno começa ainda sem atividade.
      await draw({ ...base, name: 'PM-20206', provider: 'antigravity', state: 'idle', last_reply: 'Pronto.', jsonl: '/a.pb' });
      expect(container.textContent).toContain('◆ Pronto.');
      await draw({ ...base, name: 'PM-20206', provider: 'antigravity', state: 'working', label: null, last_reply: null, jsonl: '/a.pb' });
      expect(container.textContent).toContain('◆ Pronto.');

      // Pergunta aberta fica em destaque; respondida e mantida no vão perde o destaque.
      await draw({ ...base, name: 'PM-20206', provider: 'antigravity', state: 'awaiting_input', question: 'Confirmar?', jsonl: '/a.pb' });
      subtitle = Array.from(container.querySelectorAll('span')).find(el => el.textContent === `${msg.home_sessions_awaiting()} · Confirmar?`) as HTMLElement | undefined;
      expect(subtitle?.style.color).toBe(useUnistyles().theme.tokens.text.primary);
      await draw({ ...base, name: 'PM-20206', provider: 'antigravity', state: 'working', question: null, label: null, jsonl: '/a.pb' });
      subtitle = Array.from(container.querySelectorAll('span')).find(el => el.textContent === 'Confirmar?') as HTMLElement | undefined;
      expect(subtitle).toBeDefined();
      expect(subtitle?.style.color).toBe(useUnistyles().theme.tokens.text.muted);

      // Troca de conversa (/clear) limpa a segunda linha antiga (tanto por jsonl novo quanto por jsonl null + tracked false).
      await draw({ ...base, name: 'PM-20206', provider: 'antigravity', state: 'idle', last_reply: null, jsonl: null, tracked: false });
      expect(container.textContent).not.toContain('Confirmar?');

      // Render de prévia/animação fora do store não contamina o cache global.
      await act(async () =>
        root.render(createElement(SessionRow, {
          session: { ...base, serverId: 'news', name: 'sample', state: 'working', label: 'Amostra', jsonl: null },
          mostrarServidor: false,
          onPress: noop,
        })),
      );
      await act(async () =>
        root.render(createElement(SessionRow, {
          session: { ...base, serverId: 'news', name: 'sample', state: 'idle', label: null, last_reply: null, jsonl: null },
          mostrarServidor: false,
          onPress: noop,
        })),
      );
      expect(container.textContent).not.toContain('Amostra');
    } finally {
      act(() => root.unmount());
    }
  });
});

describe('lista da tela inicial', () => {
  it.each(['fit', 'same'] as const)('conserva a ordem do grupo e da conta com altura %s', async (height) => {
    const layout = { ...defaultRowLayout(true).list, height };
    const { container, root } = await render({
      ...base, name: 'api', provider: 'claude', cwd: '/repo', branch: 'fix/session-list', conta: 'claude:/home/u/.claude-dev',
    }, { layout, listLevel: 'nested', crossBadgeMachines: 2, crossBadgeText: 'pair-tag' });
    try {
      const labels = Array.from(container.querySelectorAll('span'));
      const path = labels.find((el) => el.textContent === 'repo · fix/session-list')!;
      const group = labels.find((el) => el.textContent === 'pair-tag')!;
      const account = container.querySelector<HTMLElement>('[aria-label="conta dev"]')!;
      expect(path.compareDocumentPosition(group) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
      expect(group.compareDocumentPosition(account) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
      const line = path.parentElement!;
      if (height === 'fit') {
        expect(line.parentElement!.style.flexWrap).toBe('wrap');
        expect(line.nextElementSibling?.contains(group)).toBe(true);
        expect(line.nextElementSibling?.contains(account)).toBe(true);
      } else {
        expect(line.contains(group)).toBe(true);
        expect(line.contains(account)).toBe(true);
        expect(line.style.flexWrap).not.toBe('wrap');
      }
    } finally { act(() => root.unmount()); }
  });

  it('o grupo pode quebrar antes da máquina mesmo sem pasta nem branch', async () => {
    const { container, root } = await render({
      ...base, name: 'api', cwd: '/repo/api', provider: 'claude', conta: 'claude:/home/u/.claude-dev',
    }, { listLevel: 'nested', mostrarServidor: true, crossBadgeMachines: 2, crossBadgeText: 'pair-tag' });
    try {
      const account = container.querySelector<HTMLElement>('[aria-label="conta dev"]')!;
      const group = Array.from(container.querySelectorAll('span')).find((el) => el.textContent === 'pair-tag')!;
      const line = account.parentElement!.parentElement!;
      expect(line.style.flexWrap).toBe('wrap');
      expect(line.contains(group)).toBe(true);
      expect(line.textContent).toContain('casa');
    } finally { act(() => root.unmount()); }
  });

  it('o agendamento pode descer com a hora sem empurrar o nome para fora', async () => {
    vi.useFakeTimers({ toFake: ['Date'] });
    vi.setSystemTime(base.last_activity * 1000 + 60_000);
    const at = '2023-11-16T16:00:00Z';
    const name = 'relatorios-de-erros-da-semana';
    const { container, root } = await render({
      ...base, name, provider: 'claude', scheduled: { name: 'Resumo', task: 't1', next_run_at: at },
    }, { listLevel: 'top' });
    try {
      const label = Array.from(container.querySelectorAll('span')).find((el) => el.textContent === name)!;
      const line = label.parentElement!;
      expect(line.parentElement!.style.flexWrap).toBe('wrap');
      expect(line.nextElementSibling?.textContent).toContain(scheduledBadgeTime(at));
      expect(line.nextElementSibling?.textContent).toContain(relativeTime(base.last_activity));
    } finally {
      vi.useRealTimers();
      act(() => root.unmount());
    }
  });
});

describe('peso do nome', () => {
  const nameOf = (container: HTMLElement, name: string) => Array.from(container.querySelectorAll('span')).find((el) => el.textContent === name)!;
  it.each([
    ['parada', { state: 'idle' }, {}, 'secondary', '400'],
    ['trabalhando', { state: 'working' }, {}, 'primary', '400'],
    ['esperando você', { state: 'awaiting_input' }, {}, 'primary', '500'],
    ['com opções na resposta', { state: 'idle', awaiting_reply: true }, {}, 'primary', '500'],
    ['aberta', { state: 'idle' }, { selected: true }, 'primary', '500'],
  ] as const)('%s', async (_case, session, props, token, weight) => {
    const { container, root } = await render({ ...base, name: 'api', ...session } as AggSession, props);
    try {
      const name = nameOf(container, 'api');
      expect(name.style.color).toBe(useUnistyles().theme.tokens.text[token]);
      expect(name.style.fontWeight).toBe(weight);
    } finally { act(() => root.unmount()); }
  });
});

describe('melhorias opcionais da linha', () => {
  const only = (...on: RowOption[]) => useRowOptions.setState({ options: Object.fromEntries(ROW_OPTIONS.map((o) => [o, on.includes(o)])) as never });
  afterEach(() => { only(); clearKeptRowSummaries(); });
  const texts = (container: HTMLElement) => Array.from(container.querySelectorAll('span')).map((el) => el.textContent);

  it('o que está fazendo agora troca o "Pensando…" só com a opção ligada', async () => {
    const session: AggSession = { ...base, name: 'api', state: 'working', label: 'Pensando…', current_tool: { family: 'edit', name: 'Edit', target: 'app.rs' } };
    const off = await render(session);
    try { expect(off.container.textContent).toContain('Pensando…'); } finally { act(() => off.root.unmount()); }
    only('current_tool');
    const on = await render(session);
    try {
      expect(on.container.textContent).toContain(msg.current_tool_edit({ target: 'app.rs' }));
      expect(on.container.textContent).not.toContain('Pensando…');
    } finally { act(() => on.root.unmount()); }
  });

  it('dentro do grupo, enxugar tira o código do nome, a branch igual a ele, a conta padrão e o selo do grupo', async () => {
    const session: AggSession = { ...base, name: 'ABC-12-front', branch: 'abc-12', conta: 'claude:/home/u/.claude', pair_gid: 'g1', pair_peers: ['ABC-12-back'], cwd: '/repo/app' };
    const props = { inGroup: true, groupCode: 'ABC-12' };
    const off = await render(session, props);
    try {
      expect(texts(off.container)).toContain('ABC-12-front');
      expect(off.container.textContent).toContain('abc-12');
      expect(off.container.textContent).toContain('conta_padrao');
    } finally { act(() => off.root.unmount()); }
    only('group_rows_trim');
    const on = await render(session, props);
    try {
      expect(texts(on.container)).toContain('front');
      expect(texts(on.container)).not.toContain('ABC-12-front');
      expect(on.container.textContent).not.toContain('abc-12');
      expect(on.container.textContent).not.toContain('conta_padrao');
      expect(on.container.textContent).not.toContain('par_grupo');
      // O leitor de tela e a busca seguem com o nome inteiro.
      expect(on.container.querySelector('button[aria-label^="ABC-12-front,"]')).not.toBeNull();
    } finally { act(() => on.root.unmount()); }
    const outside = await render(session);
    try { expect(texts(outside.container)).toContain('ABC-12-front'); } finally { act(() => outside.root.unmount()); }
  });

  it('compacta mostra uma linha só, e a selecionada mostra os detalhes', async () => {
    only('row_compact');
    const session: AggSession = { ...base, name: 'api', last_reply: 'resposta pronta', branch: 'fix/api' };
    const plain = await render(session);
    try {
      expect(plain.container.textContent).not.toContain('resposta pronta');
      expect(plain.container.textContent).not.toContain('fix/api');
    } finally { act(() => plain.root.unmount()); }
    const picked = await render(session, { selected: true });
    try { expect(picked.container.textContent).toContain('resposta pronta'); } finally { act(() => picked.root.unmount()); }
  });

  it('sem marca, o nome do membro começa depois da faixa de espera', async () => {
    only('row_ask_fill');
    const layout = { ...defaultRowLayout(true).list, mark: 'none', groupLines: 'tree' };
    const { container, root } = await render({ ...base, name: 'api', state: 'awaiting_input', question: 'Continuar?' },
      { inGroup: true, listLevel: 'nested', layout });
    try {
      const row = container.querySelector<HTMLElement>('button[aria-label^="api,"]')!;
      const stripe = row.querySelector<HTMLElement>('[data-testid="ask-strip"]')!;
      expect(parseFloat(row.style.paddingLeft)).toBeGreaterThan(parseFloat(stripe.style.width));
    } finally { act(() => root.unmount()); }
  });

  it('quem aguarda ganha fundo na cor de quem espera, só com a opção', async () => {
    only();
    const session: AggSession = { ...base, name: 'api', state: 'awaiting_input', question: 'Posso seguir?' };
    const off = await render(session);
    try { expect(off.container.querySelector('[data-testid="ask-fill"]')).toBeNull(); } finally { act(() => off.root.unmount()); }
    only('row_ask_fill');
    const on = await render(session);
    try {
      const fill = on.container.querySelector<HTMLElement>('[data-testid="ask-fill"]')!;
      expect(fill).not.toBeNull();
      const probe = document.createElement('span');
      probe.style.backgroundColor = useUnistyles().theme.tokens.status.waiting;
      expect(fill.style.backgroundColor).toBe(probe.style.backgroundColor);
      expect(on.container.textContent).toContain('Posso seguir?');
    } finally { act(() => on.root.unmount()); }
  });

  it('parada com opções na resposta diz "Esperando você" antes da resposta e troca o robô pelo balão', async () => {
    const { container, root } = await render({ ...base, name: 'api', provider: 'claude', state: 'idle', awaiting_reply: true, subagents_running: 1, last_reply: 'A ou B?' });
    try {
      expect(texts(container)).toContain(`${msg.home_sessions_awaiting()} · A ou B?`);
      expect(container.querySelector('[data-testid="session-avatar-badge"]')).not.toBeNull();
      expect(container.querySelector('[data-testid="session-avatar-subagents"]')).toBeNull();
    } finally { act(() => root.unmount()); }
  });

  it('pergunta aberta no meio do turno também ganha o texto e o fundo', async () => {
    only('row_ask_fill');
    const { container, root } = await render({ ...base, name: 'api', state: 'working', pending_questions: 1, label: 'conferindo o servidor' });
    try {
      expect(texts(container)).toContain(msg.home_sessions_awaiting());
      expect(container.textContent).not.toContain('conferindo o servidor');
      expect(container.querySelector('[data-testid="ask-fill"]')).not.toBeNull();
    } finally { act(() => root.unmount()); }
  });

  it('sessão de fora que só se vê espera a dona dela, não você', async () => {
    only('row_ask_fill');
    const outside = { alias: 'casa', owner: 'Ana', localServerId: 's1', localSession: 'api' };
    const { container, root } = await render({ ...base, name: 'web', state: 'awaiting_input', question: 'Confirmar?', guest_kind: 'pair', outside });
    try {
      expect(container.textContent).not.toContain(msg.home_sessions_awaiting());
      expect(container.querySelector('[data-testid="ask-fill"]')).toBeNull();
    } finally { act(() => root.unmount()); }
  });

  it('pergunta já respondida não volta como o pedido de agora', async () => {
    const asked: AggSession = { ...base, name: 'api', state: 'awaiting_input', question: 'Confirmar?', jsonl: '/a.jsonl' };
    trackSessionSummaries([asked], new Set([asked.serverId]), new Set([asked.serverId]));
    const { container, root } = await render({ ...asked, question: null });
    try {
      expect(texts(container)).toContain(msg.home_sessions_awaiting());
      expect(container.textContent).not.toContain('Confirmar?');
    } finally { act(() => root.unmount()); }
  });

  it('enxugar tira a conta padrão mesmo com etiqueta de conta, e decide pelo nome próprio, não pelo texto traduzido', async () => {
    only('group_rows_trim');
    const props = { inGroup: true, groupCode: 'ABC-12' };
    const tagged = await render({ ...base, name: 'ABC-12-front', conta: 'claude:/home/u/.claude', accountTag: { name: 'ana', icon: 'key-round', color: 'blue' } }, props);
    try { expect(tagged.container.querySelector('[aria-label="conta ana"]')).toBeNull(); } finally { act(() => tagged.root.unmount()); }
    // Conta própria cujo nome coincide com o texto de "padrão" não é a padrão.
    const named = await render({ ...base, name: 'ABC-12-front', conta: 'claude:/home/u/.claude-conta_padrao' }, props);
    try { expect(named.container.querySelector('[aria-label="conta conta_padrao"]')).not.toBeNull(); } finally { act(() => named.root.unmount()); }
  });

  it('a linha selecionada que aguarda fica com o fundo de selecionada, sem o do destaque', async () => {
    only('row_ask_fill');
    const picked = await render({ ...base, name: 'api', state: 'awaiting_input', question: 'Posso seguir?' }, { selected: true });
    try { expect(picked.container.querySelector('[data-testid="ask-fill"]')).toBeNull(); } finally { act(() => picked.root.unmount()); }
  });

  it('máquina só quando é de fora: some na sessão da máquina em uso', async () => {
    only('machine_remote_only');
    const here = await render({ ...base, name: 'api' }, { mostrarServidor: true, hereServerId: 's1' });
    try { expect(here.container.textContent).not.toContain(base.serverLabel); } finally { act(() => here.root.unmount()); }
    const away = await render({ ...base, name: 'api' }, { mostrarServidor: true, hereServerId: 'outra' });
    try { expect(away.container.textContent).toContain(base.serverLabel); } finally { act(() => away.root.unmount()); }
  });
});

describe('SessionRow · mudança de máquina', () => {
  afterEach(() => { stores.servers = []; });
  const move = (extra: Record<string, unknown>) =>
    ({ state: 'running' as const, provider: 'claude', account: '', machine: 'nb', move_id: 'mv1', ...extra });

  it('a fase aparece com o nome da máquina de destino, também na linha compacta', async () => {
    stores.servers = [{ id: 'nb-app', label: 'Notebook', baseUrl: 'https://nb.test', token: 't', lan: { url: '', id: 'nb' } }];
    for (const compact of [false, true]) {
      const { container, root } = await render({ ...base, name: 'api', handoff: move({ move_phase: 'sent' }) }, { compact });
      try {
        const text = msg.machine_move_line({ machine: 'Notebook', phase: msg.machine_move_phase_sending() });
        expect(container.textContent).toContain(text);
        expect(container.querySelector('button[aria-label^="api,"]')?.getAttribute('aria-label')).toContain(text);
      } finally { act(() => root.unmount()); }
    }
  });

  it('o menu oferece a mudança só com o caminho dado pela lista e sem outra em curso', async () => {
    Platform.OS = 'android';
    const onMachineMove = vi.fn();
    const idle = await render({ ...base, name: 'api' }, { onMachineMove });
    try {
      await act(async () => { idle.container.querySelector<HTMLButtonElement>('[data-action="machine-move"]')!.click(); });
      expect(onMachineMove).toHaveBeenCalledWith(expect.objectContaining({ name: 'api' }));
    } finally { act(() => idle.root.unmount()); }
    const moving = await render({ ...base, name: 'api', handoff: move({ move_phase: 'opening' }) }, { onMachineMove });
    const without = await render({ ...base, name: 'api' });
    try {
      expect(moving.container.querySelector('[data-action="machine-move"]')).toBeNull();
      expect(without.container.querySelector('[data-action="machine-move"]')).toBeNull();
    } finally { act(() => { moving.root.unmount(); without.root.unmount(); }); }
  });

  it('destino mudo na abertura mostra Voltar aqui; a falha diz o motivo', async () => {
    const quiet = await render({ ...base, name: 'api', handoff: move({ move_phase: 'opening', uncertain: true }) });
    const failed = await render({ ...base, name: 'api', handoff: move({ state: 'failed', move_phase: 'rolled_back', code: 'codigo_xyz' }) });
    try {
      expect(quiet.container.textContent).toContain(msg.machine_move_uncertain({ machine: 'nb' }));
      expect(quiet.container.querySelector(`button[aria-label="${msg.machine_move_back()}"]`)).not.toBeNull();
      expect(failed.container.textContent).toContain(msg.machine_move_failed({ reason: 'codigo_xyz' }));
      expect(failed.container.querySelector(`button[aria-label="${msg.machine_move_back()}"]`)).toBeNull();
    } finally { act(() => { quiet.root.unmount(); failed.root.unmount(); }); }
  });

  it('com filha ativa a marca do pai mostra o agente dela, e volta ao certo quando ela termina', async () => {
    const parent: AggSession = { ...base, name: 'api', provider: 'claude' };
    const kid: AggSession = { ...base, name: 'api-tela', provider: 'antigravity', state: 'working', linked_by: 'api' };
    const track = (...rows: AggSession[]) => trackSessionSummaries(rows, new Set([base.serverId]), new Set([base.serverId]));
    const { container, root } = await render(parent);
    const badge = () => container.querySelector('[data-testid="session-avatar-subagents"]');
    try {
      expect(badge()).toBeNull();
      act(() => track(parent, kid));
      expect(badge()).not.toBeNull();
      act(() => track(parent, { ...kid, state: 'idle' }));
      expect(badge()).toBeNull();
    } finally { act(() => { track(); root.unmount(); }); }
  });

  it('linha da sessão aberta usa a conta da conversa e volta à da lista quando ela fecha', async () => {
    const { container, root } = await render({ ...base, name: 'api', subagents_running: 1 });
    const label = () => container.querySelector('button[aria-label^="api,"]')?.getAttribute('aria-label') ?? '';
    const open = { serverId: base.serverId, name: 'api' };
    try {
      expect(label()).toContain(subagentsCountLabel(1));
      act(() => publishOpenSubagents(open, { loaded: true, count: 3, since: null }));
      expect(label()).toContain(subagentsCountLabel(3));
      expect(container.textContent).toContain(subagentsCountLabel(3));
      act(() => publishOpenSubagents(open, { loaded: true, count: 0, since: null }));
      expect(label()).not.toContain(subagentsCountLabel(1));
      // Sem a conversa carregada, ela ainda não sabe: vale a lista.
      act(() => publishOpenSubagents(open, { loaded: false, count: 0, since: null }));
      expect(label()).toContain(subagentsCountLabel(1));
      act(() => publishOpenSubagents(open, null));
      expect(label()).toContain(subagentsCountLabel(1));
    } finally { act(() => { publishOpenSubagents(open, null); root.unmount(); }); }
  });
});
