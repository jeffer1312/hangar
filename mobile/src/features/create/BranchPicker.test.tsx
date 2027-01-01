// @vitest-environment happy-dom
import { act, createElement } from 'react';
import { createRoot } from 'react-dom/client';
import { describe, expect, it, vi } from 'vitest';
(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
vi.mock('react-native', async (original) => ({ ...await original<typeof import('react-native')>(),
  Pressable: (p: { accessibilityLabel?: string; onPress?: () => void; disabled?: boolean; children?: unknown }) =>
    createElement('button', { 'aria-label': p.accessibilityLabel, 'data-disabled': p.disabled ? 'true' : undefined, onClick: p.onPress }, p.children as never),
  TextInput: (p: { accessibilityLabel?: string; onChangeText?: (t: string) => void; placeholderTextColor?: string }) =>
    createElement('input', { 'aria-label': p.accessibilityLabel, 'data-placeholder-color': p.placeholderTextColor, onChange: (e: { target: { value: string } }) => p.onChangeText?.(e.target.value) }) }));
vi.mock('../../ui/Icon', () => ({ Icon: () => null }));
vi.mock('@hangar/core/src/paraglide/messages', async (importOriginal) => ({ ...await importOriginal<object>(), native_create_checkout_current: () => 'atual', native_create_checkout_loading: () => 'lendo',
  native_create_checkout_failed: ({ reason }: { reason: string }) => `falha:${reason}`, native_retry: () => 'de-novo', comum_voltar: () => 'voltar',
  worktree_menu_titulo: () => 'titulo', worktree_menu_pasta: () => 'pasta', new_chat_where_changed_one: () => 'um-alterado', new_chat_where_changed: ({ n }: { n: number }) => `${n} alterados`,
  native_where_new: () => 'nova', new_chat_where_base: () => 'parte', new_chat_sheet_done: () => 'pronto', new_chat_where_git: () => 'git-da-pasta',
  new_chat_where_name: () => 'branch', new_chat_where_existing_body: () => 'corpo-existente', worktree_menu_pasta_destino: () => 'destino', native_folder_git_not_repo: () => 'sem-git',
  worktree_menu_ja_existe: ({ branch }: { branch: string }) => `existe:${branch}`, worktree_nova_so_remoto: () => 'remoto',
  worktree_menu_ja_aberta: ({ branch, pasta }: { branch: string; pasta: string }) => `aberta:${branch}@${pasta}`,
  native_where_existing: () => 'existente', worktree_menu_nenhuma: () => 'nenhuma', new_chat_where_copies_one: () => 'uma',
  new_chat_where_copies: ({ n }: { n: number }) => `${n} wts`, worktree_menu_n_em_uso: ({ n }: { n: number }) => `${n} em-uso`,
  worktree_menu_existentes: () => 'existentes', worktree_menu_ocupada: ({ nome }: { nome: string }) => `ocupada:${nome}`,
  worktree_menu_em_uso: ({ nome }: { nome: string }) => `usa:${nome}`, worktree_parada_dias: ({ n }: { n: number }) => `parada:${n}`,
  worktree_dias_atras: ({ n }: { n: number }) => `ha:${n}`, worktree_subagentes: () => 'subagentes',
  native_folder_git_no_upstream: () => 'sem-remota', native_folder_git_up_to_date: () => 'atualizada', native_folder_git_behind: ({ n }: { n: number }) => `${n} atras`,
  native_folder_git_ahead: ({ n }: { n: number }) => `${n} frente`,
  native_folder_git_fetched: ({ quando }: { quando: string }) => `fetch:${quando}`, native_folder_git_never_fetched: () => 'sem-fetch',
  native_folder_git_fetch: () => 'fetch', native_folder_git_pull: () => 'pull', native_folder_git_fetch_done: () => 'fetch-ok',
  native_folder_git_pull_done: ({ upstream }: { upstream: string }) => `pull-ok:${upstream}`, native_folder_git_dirty: ({ n }: { n: number }) => `suja:${n}`,
  native_folder_git_no_upstream_pull: () => 'sem-de-onde', native_folder_git_diverged: ({ upstream }: { upstream: string }) => `divergiu:${upstream}`,
  native_git_branch_search: () => 'buscar-branch', native_git_no_branch: () => 'sem-branch', new_chat_base_suggested: () => 'sugeridas', new_chat_base_all: () => 'todas',
  new_chat_base_found_one: () => 'uma-encontrada', new_chat_base_found: ({ n }: { n: number }) => `${n} encontradas`, new_chat_base_main_fresh: () => 'principal-agora',
  worktree_menu_buscar: () => 'buscar', native_create_checkout_dirty: () => 'fica-na-pasta', worktree_menu_no_match: () => 'sem-resultado',
  worktree_menu_commits_left_out: ({ branch, n }: { branch: string; n: number }) => `fora:${branch}:${n}` }));
vi.mock('../../ui/haptics', () => ({ haptic: { success: vi.fn(), error: vi.fn(), selection: vi.fn() } }));
vi.mock('../usage/HomeUsageCard', () => ({ TextTabs: () => createElement('div', { 'data-menu': 'branches' }) }));
const MAIN = { main_base: null as string | null, current: 'main' as string | null, branches: ['main', 'x'], remotes: [] as string[], dirty: false, worktree_parent: null as string | null };
const folder = vi.hoisted(() => ({ value: null as unknown, held: null as Promise<unknown> | null, worktrees: [] as unknown[], git: null as unknown, gitFails: false, action: null as unknown as (action: string) => Promise<unknown>,
  switchTo: null as unknown as (branch: string) => Promise<unknown> }));
folder.value = { ...MAIN };
const GIT = { repo: true, current: 'main', upstream: 'origin/main', dirty: 0, ahead: 0, behind: 2, last_fetch: null };
folder.git = GIT;
folder.action = () => Promise.resolve(folder.git);
vi.mock('@hangar/core', async (original) => ({ ...await original<typeof import('@hangar/core')>(),
  getFolderBranchesForServer: () => folder.held ?? Promise.resolve(folder.value),
  getFolderGitForServer: () => folder.gitFails ? Promise.reject(new Error('sem rede')) : Promise.resolve(folder.git),
  folderGitActionForServer: (_server: unknown, _cwd: string, action: string) => folder.action(action),
  folderGitSwitchForServer: (_server: unknown, _cwd: string, branch: string) => folder.switchTo(branch),
  getWorktreesForServer: () => Promise.resolve([{ repo: '/r', worktrees: folder.worktrees }]) }));
import { useUnistyles } from 'react-native-unistyles';
import * as m from '@hangar/core/src/paraglide/messages';
import { BranchPicker } from './BranchPicker';
import { setFieldValue } from '../../tests/dom';

const wt = (name: string, sessions: string[] = []) => ({ path: `/r/.worktrees/${name}`, repo: '/r', exists: true, branch: name, sessions });

async function mount(props: Partial<{ cwd: string; worktreePath: string; value: unknown; basePicked: string }> = {}) {
  const onChange = vi.fn();
  const onPickFolder = vi.fn();
  const onDone = vi.fn();
  const onTouched = vi.fn();
  const el = document.createElement('div');
  await act(async () => { createRoot(el).render(createElement(BranchPicker, {
    server: { id: 's' } as never, cwd: props.cwd ?? '/r', worktreePath: props.worktreePath, provider: 'claude', sessionName: 'rust-parte3', value: (props.value ?? null) as never, onChange, basePicked: { current: props.basePicked ?? null }, onTouched, onPickFolder, onDone })); });
  return { el, onChange, onTouched, onPickFolder, onDone };
}
const press = (el: HTMLElement, label: string) => act(async () => { (el.querySelector(`[aria-label="${label}"]`) as HTMLElement).click(); });
const type = (el: HTMLElement, text: string, label = 'branch') => act(async () =>
  setFieldValue(el.querySelector(`[aria-label="${label}"]`) as HTMLInputElement, text));

describe('BranchPicker', () => {
  // Sem nome digitado a branch vai vazia: o store a preenche com o nome final da sessão.
  it('worktree nova sem nome devolve new_branch com a base atual', async () => {
    const { el, onChange } = await mount();
    expect(onChange).toHaveBeenLastCalledWith(null);
    await press(el, 'nova');
    expect(onChange).toHaveBeenLastCalledWith({ branch: '', new_branch: true, base: 'main' });
  });

  it('branch local atrás: a worktree nova parte da remota e avisa o commit que fica de fora', async () => {
    folder.value = { ...MAIN, upstreams: { main: { upstream: 'origin/main', ahead: 1, behind: 112 } } };
    try {
      const { el, onChange } = await mount();
      await press(el, 'nova');
      expect(onChange).toHaveBeenLastCalledWith({ branch: '', new_branch: true, base: 'origin/main' });
      expect(el.textContent).toContain('fora:main:1');
      await press(el, 'parte origin/main');
      expect(el.textContent).toContain('112 atras');
      await press(el, 'main');
      expect(onChange).toHaveBeenLastCalledWith({ branch: '', new_branch: true, base: 'main' });
      expect(el.textContent).not.toContain('fora:main');
    } finally { folder.value = { ...MAIN }; }
  });

  it('o fetch da abertura leva para a remota a base padrão, mas não a escolhida', async () => {
    const behind = { ...MAIN, upstreams: { main: { upstream: 'origin/main', ahead: 0, behind: 3 } } };
    folder.action = () => { folder.value = behind; return Promise.resolve(folder.git); };
    try {
      const { el, onChange } = await mount();
      await press(el, 'nova');
      expect(onChange).toHaveBeenLastCalledWith({ branch: '', new_branch: true, base: 'origin/main' });
      folder.value = { ...MAIN };
      const reopened = await mount({ value: { branch: '', new_branch: true, base: 'main' } });
      expect(reopened.onChange).toHaveBeenLastCalledWith({ branch: '', new_branch: true, base: 'origin/main' });
      folder.value = { ...MAIN };
      // Reabrir depois de digitar uma branch que já existe: o valor do pai vem sem base, e a escolha continua.
      const chosen = await mount({ value: { branch: '', new_branch: true }, basePicked: 'main' });
      expect(chosen.onChange).toHaveBeenLastCalledWith({ branch: '', new_branch: true, base: 'main' });
    } finally { folder.value = { ...MAIN }; folder.action = () => Promise.resolve(folder.git); }
  });

  it('a escolha feita durante a releitura vence a remota que ela traz', async () => {
    let release = (_: unknown) => {};
    folder.action = () => { folder.held = new Promise((done) => { release = done; }); return Promise.resolve(folder.git); };
    try {
      const { el, onChange } = await mount();
      await press(el, 'nova');
      await press(el, 'parte main');
      await press(el, 'x');
      await act(async () => { release({ ...MAIN, upstreams: { main: { upstream: 'origin/main', ahead: 0, behind: 3 } } }); });
      expect(onChange).toHaveBeenLastCalledWith({ branch: '', new_branch: true, base: 'x' });
    } finally { folder.held = null; folder.action = () => Promise.resolve(folder.git); }
  });

  it('a lista das bases mora em página própria: escolher volta para a cópia nova', async () => {
    const { el, onChange } = await mount();
    expect(el.querySelector('[aria-label="x"]')).toBeNull();
    await press(el, 'nova');
    expect(el.querySelector('[aria-label="x"]')).toBeNull();
    await press(el, 'parte main');
    expect(el.querySelector('[aria-label="nova"]')).toBeNull();
    await press(el, 'x');
    expect(onChange).toHaveBeenLastCalledWith({ branch: '', new_branch: true, base: 'x' });
    expect(el.querySelector('[aria-label="parte x"]')).toBeTruthy();
  });

  it('parte da principal do remoto, mostrada sem o remoto, e não da branch aberta', async () => {
    folder.value = { ...MAIN, main_base: 'origin/main', current: 'x' };
    try {
      const { el, onChange } = await mount();
      await press(el, 'nova');
      expect(onChange).toHaveBeenLastCalledWith({ branch: '', new_branch: true, base: 'origin/main' });
      await press(el, 'parte main');
      expect(el.textContent).toContain('sugeridas');
      expect(el.textContent).toContain('principal-agora');
      await press(el, 'x');
      expect(onChange).toHaveBeenLastCalledWith({ branch: '', new_branch: true, base: 'x' });
    } finally { folder.value = { ...MAIN }; }
  });

  it('a busca da base conta as encontradas, acha as que só o remoto tem e diz quando não há', async () => {
    folder.value = { ...MAIN, branches: ['main', 'feat/voz', 'beta'], remotes: ['fix/voz-ios'] };
    try {
      const { el } = await mount();
      await press(el, 'nova');
      await press(el, 'parte main');
      await type(el, 'VOZ', 'buscar-branch');
      expect(el.textContent).toContain('2 encontradas');
      expect(el.querySelector('[aria-label="feat/voz"]')).toBeTruthy();
      expect(el.querySelector('[aria-label="fix/voz-ios"]')).toBeTruthy();
      expect(el.querySelector('[aria-label="beta"]')).toBeNull();
      await type(el, 'bet', 'buscar-branch');
      expect(el.textContent).toContain('uma-encontrada');
      await type(el, 'zzz', 'buscar-branch');
      expect(el.textContent).toContain('sem-branch');
    } finally { folder.value = { ...MAIN }; }
  });

  it('"Direto na sua pasta" diz a branch e quantos alterados, e só o Pronto fecha', async () => {
    folder.git = { ...GIT, dirty: 2 };
    try {
      const { el, onPickFolder, onDone } = await mount();
      expect(el.textContent).toContain('main · 2 alterados');
      await press(el, 'nova');
      await press(el, 'pasta');
      expect(onPickFolder).not.toHaveBeenCalled();
      expect(onDone).not.toHaveBeenCalled();
      await press(el, 'pronto');
      expect(onDone).toHaveBeenCalledOnce();
    } finally { folder.git = GIT; }
  });

  it('nome digitado de uma branch que já existe abre a worktree nela e trava a base', async () => {
    const { el, onChange } = await mount();
    await press(el, 'nova');
    await type(el, 'x');
    expect(onChange).toHaveBeenLastCalledWith({ branch: 'x' });
    expect(el.querySelector('[aria-label="parte main"]')!.getAttribute('data-disabled')).toBe('true');
    expect(el.textContent).toContain('existe:x');
    await type(el, 'nova-coisa');
    expect(onChange).toHaveBeenLastCalledWith({ branch: 'nova-coisa', new_branch: true, base: 'main' });
  });

  it('branch só no remoto avisa que cria a local; a atual avisa que já está na pasta', async () => {
    folder.value = { ...MAIN, remotes: ['feat'] };
    try {
      const { el, onChange } = await mount();
      await press(el, 'nova');
      await type(el, 'feat');
      expect(el.textContent).toContain('existe:feat (remoto)');
      await type(el, 'main');
      expect(onChange).toHaveBeenLastCalledWith({ branch: 'main', new_branch: true, base: 'main' });
      expect(el.textContent).toContain('aberta:main@');
    } finally { folder.value = { ...MAIN }; }
  });

  it('com nome digitado, mostra a pasta onde a worktree nasce, pela regra do servidor', async () => {
    folder.value = { ...MAIN, worktree_parent: '/home/u/wt/r/' };
    try {
      const { el } = await mount();
      await press(el, 'nova');
      expect(el.textContent).not.toContain('destino');
      await type(el, 'Área X');
      expect(el.textContent).toContain('destino: /home/u/wt/r/Area-X');
    } finally { folder.value = { ...MAIN }; }
  });

  it('remontar com uma worktree nova escolhida mantém o nome digitado e a base', async () => {
    const { el, onChange } = await mount({ value: { branch: 'novo', new_branch: true, base: 'main' } });
    expect(el.querySelector('[aria-label="branch"]')!.getAttribute('data-placeholder-color')).toBe(useUnistyles().theme.tokens.text.secondary);
    expect(onChange).toHaveBeenLastCalledWith({ branch: 'novo', new_branch: true, base: 'main' });
    expect(onChange).not.toHaveBeenCalledWith(null);
  });

  it('HEAD solto: a base da worktree nova é a primeira branch de verdade', async () => {
    folder.value = { ...MAIN, current: null, branches: ['dev', 'main'] };
    try {
      const { el, onChange } = await mount();
      await press(el, 'nova');
      expect(onChange).toHaveBeenLastCalledWith({ branch: '', new_branch: true, base: 'dev' });
    } finally { folder.value = { ...MAIN }; }
  });

  it('escolher uma worktree que já existe abre a sessão na pasta dela e volta para a página do desenho', async () => {
    folder.worktrees = [wt('livre'), wt('cheia', ['outra']), wt('agent-0123abcd')];
    try {
      const { el, onPickFolder } = await mount();
      expect(el.textContent).toContain('3 wts, 1 em-uso');
      await press(el, 'existente');
      expect(el.querySelector('[aria-label="agent-0123abcd"]')).toBeNull();
      await press(el, 'subagentes');
      expect(el.querySelector('[aria-label="agent-0123abcd"]')).toBeTruthy();
      await press(el, 'cheia');
      expect(onPickFolder).toHaveBeenLastCalledWith('/r/.worktrees/cheia', '/r');
      expect(el.querySelector('[aria-label="voltar"]')).toBeNull();
      await press(el, 'existente');
      await press(el, 'livre');
      expect(onPickFolder).toHaveBeenLastCalledWith('/r/.worktrees/livre', '/r');
    } finally { folder.worktrees = []; }
  });

  it('dentro de uma worktree ocupada mostra o aviso, e "Direto na sua pasta" volta à principal', async () => {
    folder.worktrees = [wt('cheia', ['outra'])];
    try {
      const { el, onPickFolder } = await mount({ cwd: '/r/.worktrees/cheia' });
      expect(el.textContent).toContain('ocupada:outra');
      await press(el, 'pasta');
      expect(onPickFolder).toHaveBeenLastCalledWith('/r');
    } finally { folder.worktrees = []; }
  });

  it('com uma worktree escolhida o menu lê o repositório e ela segue marcada', async () => {
    folder.worktrees = [wt('livre')];
    try {
      const { el, onPickFolder } = await mount({ cwd: '/r', worktreePath: '/r/.worktrees/livre' });
      expect(el.textContent).toContain('livre');
      expect(el.textContent).toContain('corpo-existente');
      await press(el, 'pasta');
      expect(onPickFolder).toHaveBeenLastCalledWith('/r');
    } finally { folder.worktrees = []; }
  });

  it('a busca da lista acha worktree pelo nome, inclusive de subagente fechada', async () => {
    folder.worktrees = [wt('livre'), wt('agent-0123abcd')];
    try {
      const { el } = await mount();
      await press(el, 'existente');
      await type(el, 'agent', 'buscar');
      expect(el.querySelector('[aria-label="livre"]')).toBeNull();
      expect(el.querySelector('[aria-label="agent-0123abcd"]')).toBeTruthy();
    } finally { folder.worktrees = []; }
  });

  it('busca sem resultado diz isso em vez de deixar a lista em branco', async () => {
    folder.worktrees = [wt('livre')];
    try {
      const { el } = await mount();
      await press(el, 'existente');
      await type(el, 'xyz', 'buscar');
      expect(el.textContent).toContain('sem-resultado');
    } finally { folder.worktrees = []; }
  });

  it('cópia nova com a pasta alterada avisa, no Git da pasta, que as mudanças ficam nela', async () => {
    folder.value = { ...MAIN, dirty: true };
    try {
      const { el } = await mount();
      await press(el, 'nova');
      await press(el, 'git-da-pasta');
      expect(el.textContent).toContain('fica-na-pasta');
    } finally { folder.value = { ...MAIN }; }
  });

  it('o Git da pasta abre em página própria com o menu de branches', async () => {
    const { el } = await mount();
    expect(el.querySelector('[aria-label="pull"]')).toBeNull();
    await press(el, 'git-da-pasta');
    expect(el.querySelector('[data-menu="branches"]')).toBeTruthy();
    expect(el.querySelector('[aria-label="pull"]')).toBeTruthy();
  });

  it('abrir faz um fetch calado e mostra quantos commits a branch está atrás', async () => {
    const calls: string[] = [];
    folder.action = (action) => { calls.push(action); return Promise.resolve(folder.git); };
    try {
      const { el } = await mount();
      expect(calls).toEqual(['fetch']);
      await press(el, 'git-da-pasta');
      expect(el.querySelector('[aria-label="2 atras"]')).toBeTruthy();
      expect(el.textContent).toContain('r · origin/main · sem-fetch');
      expect(el.textContent).not.toContain('fetch-ok');
    } finally { folder.action = () => Promise.resolve(folder.git); }
  });

  it('fetch da abertura que falha vai só ao log; o que a pessoa pede avisa', async () => {
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
    folder.git = { ...GIT, behind: 0, last_fetch: 1 };
    folder.action = () => Promise.reject(new Error('502: remoto fora'));
    try {
      const { el } = await mount();
      expect(warn).toHaveBeenCalledWith('new_chat_folder_fetch_failed', expect.any(Error));
      expect(el.textContent).not.toContain('remoto fora');
      // O servidor atualiza a data mesmo no fetch que falha: nem ela nem "Atualizada" podem aparecer.
      await press(el, 'git-da-pasta');
      expect(el.textContent).not.toContain('remoto fora');
      for (const claim of ['atualizada', 'fetch:', 'sem-fetch']) expect(el.textContent).not.toContain(claim);
      await press(el, 'fetch');
      expect(el.textContent).toContain('remoto fora');
      folder.action = () => Promise.resolve(folder.git);
      await press(el, 'fetch');
      for (const claim of ['atualizada', 'fetch:']) expect(el.textContent).toContain(claim);
    } finally { warn.mockRestore(); folder.git = GIT; folder.action = () => Promise.resolve(folder.git); }
  });

  const gitLocked = (el: HTMLElement) => ['fetch', 'pull'].map((label) => el.querySelector(`[aria-label="${label}"]`)!.getAttribute('data-disabled') === 'true');

  it('com a troca de branch em curso, Fetch e Pull esperam a branch nova, mesmo saindo da página e voltando', async () => {
    const answer = Promise.withResolvers<unknown>();
    folder.switchTo = () => answer.promise;
    const { el } = await mount();
    await press(el, 'git-da-pasta');
    expect(gitLocked(el)).toEqual([false, false]);
    await press(el, 'x');
    expect(gitLocked(el)).toEqual([true, true]);
    await press(el, 'voltar');
    await press(el, 'git-da-pasta');
    expect(gitLocked(el)).toEqual([true, true]);
    await act(async () => { answer.resolve({ ...GIT, current: 'x' }); });
    expect(gitLocked(el)).toEqual([false, false]);
    expect(el.textContent).toContain(m.native_folder_git_switched({ branch: 'x' }));
  });

  it('troca de branch recusada solta o Fetch e o Pull', async () => {
    const answer = Promise.withResolvers<unknown>();
    folder.switchTo = () => answer.promise;
    const { el } = await mount();
    await press(el, 'git-da-pasta');
    await press(el, 'x');
    expect(gitLocked(el)).toEqual([true, true]);
    await act(async () => { answer.reject(new Error('409: troca recusada')); });
    expect(el.textContent).toContain('troca recusada');
    expect(gitLocked(el)).toEqual([false, false]);
  });

  it('com o Fetch recusado no cartão, o aviso de alteração passa para o menu de branches', async () => {
    folder.git = { ...GIT, dirty: 2 };
    try {
      const { el } = await mount();
      await press(el, 'git-da-pasta');
      expect(el.textContent!.split('suja:2')).toHaveLength(2);
      folder.action = () => Promise.reject(new Error('409: fetch recusado'));
      await press(el, 'fetch');
      expect(el.textContent).toContain('fetch recusado');
      expect(el.textContent!.split('suja:2')).toHaveLength(2);
    } finally { folder.git = GIT; folder.action = () => Promise.resolve(folder.git); }
  });

  it('só o que a pessoa escolhe conta como escolha, não o que a tela publica ao carregar', async () => {
    const { el, onChange, onTouched } = await mount();
    expect(onChange).toHaveBeenCalled();
    expect(onTouched).not.toHaveBeenCalled();
    const touches = async (choose: () => Promise<unknown>) => { onTouched.mockClear(); await choose(); expect(onTouched).toHaveBeenCalledOnce(); };
    await touches(() => press(el, 'nova'));
    await touches(() => type(el, 'feat-nova'));
    await press(el, 'parte main');
    await touches(() => press(el, 'x'));
    await touches(() => press(el, 'pasta'));
  });

  it('leitura do Git que falha na abertura, e impede o fetch, avisa já na página do desenho', async () => {
    folder.gitFails = true;
    try {
      const { el } = await mount();
      expect(el.querySelector('[aria-label="nova"]')).toBeTruthy();
      expect(el.textContent).toContain('sem rede');
    } finally { folder.gitFails = false; }
  });

  it('Pull atualiza a situação e diz com qual remota ficou igual', async () => {
    const calls: string[] = [];
    folder.action = (action) => { calls.push(action); return Promise.resolve(action === 'pull' ? { ...GIT, behind: 0 } : GIT); };
    try {
      const { el } = await mount();
      await press(el, 'git-da-pasta');
      await press(el, 'pull');
      expect(calls).toEqual(['fetch', 'pull']);
      expect(el.textContent).toContain('atualizada');
      expect(el.textContent).toContain('pull-ok:origin/main');
    } finally { folder.action = () => Promise.resolve(folder.git); }
  });

  it('pasta suja trava o Pull e diz o motivo antes do toque', async () => {
    folder.git = { ...GIT, dirty: 3 };
    try {
      const { el } = await mount();
      await press(el, 'git-da-pasta');
      expect(el.querySelector('[aria-label="pull"]')!.getAttribute('data-disabled')).toBe('true');
      expect(el.querySelector('[aria-label="fetch"]')!.getAttribute('data-disabled')).toBeNull();
      expect(el.textContent).toContain('suja:3');
    } finally { folder.git = GIT; }
  });

  it('recusa do servidor aparece sem o status HTTP', async () => {
    folder.action = (action) => action === 'pull' ? Promise.reject(new Error('409: divergiu agora')) : Promise.resolve(folder.git);
    try {
      const { el } = await mount();
      await press(el, 'git-da-pasta');
      await press(el, 'pull');
      expect(el.textContent).toContain('divergiu agora');
      expect(el.textContent).not.toContain('409');
    } finally { folder.action = () => Promise.resolve(folder.git); }
  });

  it('pull recusado com a releitura também falhando mantém o motivo na tela', async () => {
    folder.action = (action) => action === 'pull' ? Promise.reject(new Error('409: divergiu agora')) : Promise.resolve(folder.git);
    try {
      const { el } = await mount();
      await press(el, 'git-da-pasta');
      folder.gitFails = true;
      await press(el, 'pull');
      expect(el.textContent).toContain('divergiu agora');
      expect(el.querySelector('[aria-label="pull"]')).toBeTruthy();
    } finally { folder.gitFails = false; folder.action = () => Promise.resolve(folder.git); }
  });

  it('sem worktrees o resumo diz que não há nenhuma', async () => {
    const { el } = await mount();
    expect(el.textContent).toContain('nenhuma');
  });
});
