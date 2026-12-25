// @vitest-environment happy-dom
// Bloqueador da round 1 da Task 5 (parecer task5-a341c12): a escolha de modelo/esforço de uma
// abertura sobrevive à reabertura quando o /api/claude-configs falha. Duas metades protegem
// cenários distintos, e o teste cobre as duas:
//  A) fetch PENDENTE (host lento): nem .then nem .catch rodam — só o reset do $effect de abertura
//     zera os cinco campos novos. Sem ele, provider=claude + model=openai-codex/gpt-5.6-luna vai
//     pro create — pane sobe e o Claude reclama no primeiro turno, calado.
//  B) fetch REJEITANDO (404): o .catch precisa re-pedir a lista (carregarModelos) — senão a tela
//     fica com o combo só com "Padrão", mesmo com o backend vivo por trás.
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { mount, unmount, tick, createRawSnippet } from 'svelte';
import * as m from '../paraglide/messages';
// Harness, não o sheet: segura `open` e alterna por clique (o $set do mount é bloqueado em DEV no
// Svelte 5 — component_api_changed), reproduzindo o ciclo fechar/reabrir do app real.
import Harness from './CreateSessionSheet.harness.svelte';
import * as api from '@hangar/core';
import * as contaEstado from '../lib/contaEstado';
import { quotaFeed } from '../lib/quotaFeed.svelte';
import { papelDo } from '../lib/papel.svelte';

// Assinatura larga: o teste do "Sem terminal" lê `mock.calls[...][9]`, e um `vi.fn(async () => {})`
// tipa as chamadas como tupla vazia — o svelte-check recusava e o CI ficou vermelho (dist parado).
const onCreate = vi.hoisted(() => vi.fn(async (..._args: unknown[]) => {}));
vi.mock('../lib/papel.svelte', () => ({ papelDo: vi.fn(() => 'owner') }));

vi.mock('@hangar/core', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@hangar/core')>()),
  getPermissionModes: vi.fn().mockResolvedValue({ current: 'plan', modes: ['plan', 'auto', 'manual', 'acceptEdits'] }),
  setPermissionMode: vi.fn().mockResolvedValue({ mode: 'plan', current: 'plan' }),
  isTimeoutError: vi.fn(() => false),
  isAbortError: vi.fn(() => false),
  listClaudeConfigs: vi.fn(),
  getClaudeAccountSuggestion: vi.fn(),
  // Devolve a lista certa por provider: pro Claude os aliases (como o backend real), pro Pi o
  // modelo fake — a memória do Pi jamais pode casar com a lista do Claude.
  modelOptions: vi.fn(async (provider: string) =>
    provider === 'pi'
      ? { kind: 'pi', reduced: false,
          models: [{ provider: 'openai-codex', id: 'gpt-5.6-luna', context: '272K', images: true }] }
      : { kind: 'claude', reduced: true, models: [{ id: 'opus' }, { id: 'sonnet' }, { id: 'haiku' }] }),
  getSessions: vi.fn(async () => []),
  getCodexAccountsForServer: vi.fn(async () => [{ id: 'default', name: 'Default', is_default: true,
    auth: { method: 'oauth', status: 'connected', email: 'b@example.test', plan: 'plus' },
    sync: { status: 'ready', trust_pending: false, issues: [] } }]),
  prepareCodexAccountForServer: vi.fn(async () => ({ status: 'ready', trust_pending: false, issues: [] })),
  getCodexPreparationForServer: vi.fn(),
  createSessionForServer: vi.fn(async () => ({ name: 'x' })),
  // Pasta de teste fora de git: o seletor de branch some e o 13º argumento do onCreate é null.
  getFolderBranchesForServer: vi.fn(async () => { throw new Error('not a git repository'); }),
  modelOptionsForServer: vi.fn(),
  codexOpcoes: vi.fn(async () => ({ contexto_estendido: false })),
  getEngines: vi.fn(async () => ({ motores: {}, arquivo_corrompido: false, arquivo_caminho: '' })),
  getProviders: vi.fn(async () => ({ claude: { disponivel: true, motivo: null }, codex: { disponivel: true, motivo: null }, pi: { disponivel: true, motivo: null }, kimi: { disponivel: true, motivo: null } })),
  criarConta: vi.fn(), apagarConta: vi.fn(),
  // O atalho de RETOMAR conversa da pasta. Sem estes três o `$effect` que os chama estourava
  // "No X export is defined on the mock" — 29 rejeições não tratadas por rodada, com os testes
  // passando assim mesmo, porque erro dentro de `.then` não derruba o caso.
  getArchivePorCwd: vi.fn(async () => []),
  getArchiveHistory: vi.fn(async () => []),
  resumeArchivedConversation: vi.fn(),
  // Passagem de bastão. O GET só é chamado quando alguém abre a prévia (recolhida por padrão);
  // o POST é a ação, e os testes abaixo afirmam que ele NÃO acontece quando a folha recusa.
  getBastao: vi.fn(async () => '# dossiê'),
  passarBastao: vi.fn(),
  patchConfig: vi.fn(async () => ({ campos: {} })),
  getConfig: vi.fn(async () => ({ campos: {}, somente_leitura: {} })),
  getConfigForServer: vi.fn(async () => ({ campos: { headless_default: { valor: false } }, somente_leitura: {} })),
  patchConfigForServer: vi.fn(async () => ({ campos: {} })),
}));
vi.mock('./FolderScanner.svelte', () => ({
  default: createRawSnippet(() => ({ render: () => '<div />' })),
}));
vi.mock('../lib/contaEstado', async (original) => ({
  ...await original<typeof import('../lib/contaEstado')>(), listarCotas: vi.fn(async () => []),
}));

function flush(): Promise<void> {
  // Microtasks do fetch mockado + um tick de render do Svelte, várias vezes: o loadConfigs dispara
  // promises encadeadas (.then/.catch -> carregarModelos -> modelOptions).
  return (async () => {
    for (let i = 0; i < 5; i++) { await tick(); await new Promise((r) => setTimeout(r, 0)); }
  })();
}

function montar() {
  const el = document.createElement('div');
  document.body.appendChild(el);
  const comp = mount(Harness, {
    target: el,
    props: { onCreate, onOpenSession: vi.fn(), servidores: [{ id: "test", label: "test", baseUrl: "http://test", token: "test" }] },
  });
  return { el, comp };
}

// Leva a folha até o passo 2 (pasta escolhida) pelo caminho manual — o scanner é stub. O conteúdo
// do sheet vive num PORTAL pro document.body (BottomSheet), então as buscas usam `document`.
async function escolherPasta() {
  (document.querySelector('.advanced-toggle') as HTMLElement).click();
  await tick();
  const input = document.querySelector('.manual-form input') as HTMLInputElement;
  input.value = '/tmp/x';
  input.dispatchEvent(new Event('input'));
  await tick();
  const form = document.querySelector('.manual-form') as HTMLFormElement;
  form.dispatchEvent(new Event('submit', { cancelable: true }));
  await flush();
}

async function escolherNoCombo(sel: string, texto: string) {
  (document.querySelector(sel) as HTMLElement).click();
  await tick();
  const itens = [...document.querySelectorAll('.sel-item')] as HTMLElement[];
  const alvo = itens.find((b) => b.textContent?.includes(texto));
  if (!alvo) throw new Error(`opção "${texto}" não encontrada no combo ${sel}`);
  alvo.click();
  await tick();
}

// Suja o estado com a escolha de "abertura anterior": Pi + openai-codex/gpt-5.6-luna + high.
async function escolhaAnterior() {
  [...(document.querySelectorAll('.provider-tile') as unknown as HTMLElement[])]
    .find((b) => b.textContent!.trim().endsWith('Pi'))!.click();
  await flush();
  await escolherNoCombo('#model-pick', 'gpt-5.6-luna');
  await escolherNoCombo('#effort-pick', 'high');
}

function reabrir() {
  (document.querySelector('[data-testid="sheet-toggle"]') as HTMLElement).click();
  // Sem o flush entre os dois cliques o harness alterna duas vezes e volta ao estado inicial.
  return (async () => {
    await flush();
    (document.querySelector('[data-testid="sheet-toggle"]') as HTMLElement).click();
    await flush();
    // O reset de abertura volta ao passo 1 (pasta), como no app real.
    await escolherPasta();
  })();
}

// Reabrir PARTINDO de fechado: depois de um create bem-sucedido o onClose derrubou o sheet, então
// o primeiro clique já abre (a função reabrir() acima alternaria duas vezes e voltaria a fechar).
async function reabrirFechado() {
  (document.querySelector('[data-testid="sheet-toggle"]') as HTMLElement).click();
  await flush();
  await escolherPasta();
}

// Catálogos DISJUNTOS por conta (B4): a conta ativa conhece sonnet; a .claude-nova só conhece
// gpt-novo. Se o catálogo da conta anterior sobreviver à troca, a opção errada fica clicável.
function mockModelosPorConta() {
  vi.mocked(api.modelOptions).mockImplementation(async (_p, _e, cfg) =>
    cfg === '/home/x/.claude-nova'
      ? { kind: 'claude', reduced: false, models: [{ id: 'gpt-novo' }] }
      : { kind: 'claude', reduced: true, models: [{ id: 'opus' }, { id: 'sonnet' }, { id: 'haiku' }] },
  );
}

async function confirmarApagar() {
  [...(document.querySelectorAll('.conta-add') as unknown as HTMLElement[])]
    .find((b) => b.textContent === m.criar_apagar())!.click();
  await tick();
  // Com confirmandoApagar=true o botão da linha some — o único 'apagar' restante é o da
  // confirmação (o mesmo find volta a pegar o certo).
  [...(document.querySelectorAll('.conta-add') as unknown as HTMLElement[])]
    .find((b) => b.textContent === m.criar_apagar())!.click();
  await flush();
}

beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(papelDo).mockReturnValue('owner');
  quotaFeed.resetParaTeste();
  localStorage.clear();
  document.body.innerHTML = '';
  // Default: fetch de contas PENDENTE (nunca resolve) — o cenário A.
  vi.mocked(api.listClaudeConfigs).mockImplementation(() => new Promise(() => {}));
  vi.mocked(api.getClaudeAccountSuggestion).mockRejectedValue(new Error('sem-conta-legivel'));
});

describe('CreateSessionSheet — conta sugerida pela cota', () => {
  const accounts = [
    { path: '/home/x/.claude', label: 'atual', active: true },
    { path: '/home/x/.claude-nova', label: '.claude-nova', active: false },
  ];

  it('mostra a sugestão disponível e usa seu catálogo e conta na criação', async () => {
    vi.mocked(api.listClaudeConfigs).mockResolvedValue(accounts);
    vi.mocked(api.getClaudeAccountSuggestion).mockResolvedValue({ path: accounts[1].path });
    const { comp } = montar();
    await flush();
    await escolherPasta();
    expect(document.querySelector('#cfg-pick')!.textContent).toContain('.claude-nova');
    expect(api.modelOptions).toHaveBeenLastCalledWith('claude', '', accounts[1].path, undefined);
    (document.querySelector('.primary-btn') as HTMLElement).click();
    await flush();
    expect(onCreate.mock.calls[0]?.[2]).toBe(accounts[1].path);
    unmount(comp);
  });

  it.each(['indisponível', 'desconhecida'])('mostra a conta ativa com sugestão %s e não a manda (D-003: o servidor decide)', async (scenario) => {
    vi.mocked(api.listClaudeConfigs).mockResolvedValue(accounts);
    if (scenario === 'desconhecida') vi.mocked(api.getClaudeAccountSuggestion).mockResolvedValue({ path: '/outra-conta' });
    const { comp } = montar();
    await flush();
    await escolherPasta();
    expect(document.querySelector('#cfg-pick')!.textContent).toContain('atual');
    (document.querySelector('.primary-btn') as HTMLElement).click();
    await flush();
    expect(onCreate.mock.calls[0]?.[2]).toBeNull();
    unmount(comp);
  });

  it('a conta ativa escolhida à mão é mandada', async () => {
    vi.mocked(api.listClaudeConfigs).mockResolvedValue(accounts);
    const { comp } = montar();
    await flush();
    await escolherPasta();
    await escolherNoCombo('#cfg-pick', '.claude-nova');
    await escolherNoCombo('#cfg-pick', 'atual');
    (document.querySelector('.primary-btn') as HTMLElement).click();
    await flush();
    expect(onCreate.mock.calls[0]?.[2]).toBe(accounts[0].path);
    unmount(comp);
  });

  it('descarta sugestão tardia depois de escolher outra conta manualmente', async () => {
    vi.mocked(api.listClaudeConfigs).mockResolvedValue(accounts);
    let finish!: (value: { path: string }) => void;
    vi.mocked(api.getClaudeAccountSuggestion).mockImplementation(() => new Promise((resolve) => { finish = resolve; }));
    const { comp } = montar();
    await flush();
    await escolherPasta();
    await escolherNoCombo('#cfg-pick', '.claude-nova');
    finish({ path: accounts[0].path });
    await flush();
    expect(document.querySelector('#cfg-pick')!.textContent).toContain('.claude-nova');
    unmount(comp);
  });

  it.each([
    ['#model-pick', 'opus', 5],
    ['#effort-pick', 'high', 6],
  ] as const)('preserva a escolha manual em %s quando a sugestão chega depois', async (selector, value, argument) => {
    vi.mocked(api.listClaudeConfigs).mockResolvedValue(accounts);
    let finish!: (value: { path: string }) => void;
    vi.mocked(api.getClaudeAccountSuggestion).mockImplementation(() => new Promise((resolve) => { finish = resolve; }));
    const { comp } = montar();
    await flush();
    await escolherPasta();
    await escolherNoCombo(selector, value);
    finish({ path: accounts[1].path });
    await flush();
    expect(document.querySelector('#cfg-pick')!.textContent).toContain('atual');
    expect(document.querySelector(selector)!.textContent).toContain(value);
    (document.querySelector('.primary-btn') as HTMLElement).click();
    await flush();
    expect(onCreate.mock.calls[0]?.[2]).toBeNull();
    expect(onCreate.mock.calls[0]?.[argument]).toBe(value);
    unmount(comp);
  });
});

describe('CreateSessionSheet — reabertura com a lista de contas fora do ar', () => {
  it('A: fetch pendente — a escolha da abertura anterior não sobrevive ao reabrir', async () => {
    // Memória simulada de uma escolha feita (o create a gravaria): a chave é do Pi, e a lista do
    // Claude não pode casá-la — vira Padrão, nunca flag.
    localStorage.setItem('cp_last_model:test:pi:-', 'openai-codex/gpt-5.6-luna');
    localStorage.setItem('cp_last_model:test:pi:-:effort', 'high');

    const { comp } = montar();
    await flush();
    await escolherPasta();
    await escolhaAnterior();
    await reabrir();

    // O $effect de abertura zerou os cinco campos (nenhum fetch resolveu pra re-pedir a lista).
    expect(document.querySelector('#model-pick')!.textContent).toContain(m.criar_padrao());
    expect(document.querySelector('#effort-pick')!.textContent).toContain(m.criar_padrao());

    // A LISTA também não pode ser a do Pi: sem o `modelos = []` do reset, a lista antiga com
    // gpt-5.6-luna continuaria clicável dentro de uma sessão Claude (o combo abriria e o id do Pi
    // estaria lá pra ser escolhido).
    (document.querySelector('#model-pick') as HTMLElement).click();
    await tick();
    const rotulos = [...document.querySelectorAll('.sel-item')].map((b) => b.textContent ?? '');
    expect(rotulos.some((t) => t.includes('gpt-5.6-luna'))).toBe(false);
    (document.body.querySelector('.sel-fora') as HTMLElement)?.click();
    await tick();

    // O create manda provider=claude com model/effort NULOS — o cenário do bloqueador morre aqui.
    (document.querySelector('.primary-btn') as HTMLElement).click();
    await flush();
    expect(onCreate).toHaveBeenCalledWith('x', '/tmp/x', null, 'claude', null, null, null, null, null, false, null, false, null);
    unmount(comp);
  });

  it('celular: Claude sem escolha de permissão não manda o modo (vale o da conta)', async () => {
    const real = window.matchMedia;
    window.matchMedia = ((q: string) => ({ ...real.call(window, q), matches: false,
      addEventListener() {}, removeEventListener() {} })) as typeof window.matchMedia;
    try {
      const { comp } = montar();
      await flush();
      await escolherPasta();
      (document.querySelector('.primary-btn') as HTMLElement).click();
      await flush();
      expect(onCreate.mock.calls.at(-1)?.[7]).toBeNull();
      unmount(comp);
    } finally { window.matchMedia = real; }
  });

  it('B: fetch rejeitando — o .catch re-pede a lista (a tela não fica sem modelos)', async () => {
    vi.mocked(api.listClaudeConfigs).mockRejectedValue(new Error('fora do ar'));

    const { comp } = montar();
    await flush();
    await escolherPasta();

    // Com o .catch chamando carregarModelos, a lista do Claude (aliases) carrega mesmo com a
    // lista de contas fora do ar — o combo tem opções além de "Padrão". E o aviso de lista
    // reduzida é uma live region (role=status), não um texto mudo.
    (document.querySelector('#model-pick') as HTMLElement).click();
    await tick();
    const rotulos = [...document.querySelectorAll('.sel-item')].map((b) => b.textContent);
    expect(rotulos.some((t) => t?.includes('opus'))).toBe(true);
    (document.body.querySelector('.sel-fora') as HTMLElement)?.click();
    await tick();
    const aviso = [...document.querySelectorAll('.model-hint')]
      .find((p) => p.textContent?.includes(m.criar_lista_reduzida()));
    expect(aviso?.getAttribute('role')).toBe('status');
    unmount(comp);
  });

  it('modelo dos subagentes escolhido vai no fim do onCreate', async () => {
    vi.mocked(api.listClaudeConfigs).mockRejectedValue(new Error('fora do ar'));
    const { comp } = montar();
    await flush();
    await escolherPasta();
    const cab = document.querySelector('.mais-cab') as HTMLElement;
    expect(cab.textContent).toContain(m.criar_subagente_padrao());
    cab.click();
    await flush();
    await escolherNoCombo('#subagent-pick', 'sonnet');
    (document.querySelector('.primary-btn') as HTMLElement).click();
    await flush();
    expect(onCreate).toHaveBeenCalledWith('x', '/tmp/x', null, 'claude', null, null, null, null, null, false, 'sonnet', false, null);
    unmount(comp);
  });


  it('cartão "Sem terminal" cria a sessão sem terminal', async () => {
    vi.mocked(api.listClaudeConfigs).mockRejectedValue(new Error('fora do ar'));
    const { comp } = montar();
    await flush();
    await escolherPasta();
    const cartoes = [...document.querySelectorAll('.modo')] as HTMLElement[];
    expect(cartoes.map((c) => c.getAttribute('aria-pressed'))).toEqual(['true', 'false']);
    cartoes[1].click();
    await flush();
    expect(cartoes[1].getAttribute('aria-pressed')).toBe('true');
    (document.querySelector('.primary-btn') as HTMLElement).click();
    await flush();
    expect(onCreate.mock.calls.at(-1)?.[9]).toBe(true);
    unmount(comp);
  });

  it('C: rejeição de chamada SUPERADA não apaga a escolha feita depois (guarda de geração)', async () => {
    // 1ª chamada fica pendente (a do "servidor A", que depois cai); a 2ª resolve.
    let rejeitar1!: (e: Error) => void;
    let chamadas = 0;
    vi.mocked(api.listClaudeConfigs).mockImplementation(() => {
      chamadas++;
      if (chamadas === 1) {
        return new Promise((_res, rej) => { rejeitar1 = rej; });
      }
      return Promise.resolve([]);
    });

    const { comp } = montar();
    await flush();
    await escolherPasta();            // loadConfigs #1 em voo (pendente)
    await reabrir();                  // loadConfigs #2 resolve -> lista do Claude na tela
    await escolherNoCombo('#model-pick', 'sonnet');

    // A chamada #1, já superada, finalmente rejeita — com a guarda, é descartada.
    rejeitar1(new Error('servidor A caiu'));
    await flush();

    expect(document.querySelector('#model-pick')!.textContent).toContain('sonnet');
    (document.querySelector('.primary-btn') as HTMLElement).click();
    await flush();
    expect(onCreate).toHaveBeenCalledWith('x', '/tmp/x', null, 'claude', null, 'sonnet', null, null, null, false, null, false, null);
    unmount(comp);
  });

  it('D: nome acessível do esforço e roles dos avisos (WCAG 2.5.3 e 4.1.3)', async () => {
    vi.mocked(api.listClaudeConfigs).mockRejectedValue(new Error('fora do ar'));

    const { comp } = montar();
    await flush();
    await escolherPasta();

    // Claude: nome acessível "Esforço" (igual ao rótulo visível).
    expect(document.querySelector('#effort-pick')!.getAttribute('aria-label')).toBe(m.composer_esforco());

    // Pi: o rótulo visível vira "Raciocínio" e o nome acessível tem que acompanhar (Label in Name).
    [...(document.querySelectorAll('.provider-tile') as unknown as HTMLElement[])]
      .find((b) => b.textContent!.trim().endsWith('Pi'))!.click();
    await flush();
    expect(document.querySelector('#effort-pick')!.getAttribute('aria-label')).toBe(m.criar_raciocinio());

    // Erro de listagem: modelOptions rejeita -> aviso com role=alert (o mesmo padrão do aviso de
    // conta deste arquivo), anunciado em vez de mudo.
    vi.mocked(api.modelOptions).mockRejectedValueOnce(new Error('provedor fora do ar'));
    [...(document.querySelectorAll('.provider-tile') as unknown as HTMLElement[])]
      .find((b) => b.textContent!.trim().endsWith('Claude'))!.click();
    await flush();
    const erro = [...document.querySelectorAll('.model-hint')]
      .find((p) => p.textContent?.includes(m.criar_abre_padrao({ erro: 'x' }).slice(m.criar_abre_padrao({ erro: 'x' }).indexOf('—'))));
    expect(erro?.getAttribute('role')).toBe('alert');

    // A mensagem de FALHA AO CRIAR também é anunciada (role=alert) — é o erro do fluxo principal
    // desta tela, e é a que nenhum teste cobria.
    vi.mocked(onCreate).mockRejectedValueOnce(new Error('falha ao criar'));
    (document.querySelector('.primary-btn') as HTMLElement).click();
    await flush();
    expect(document.querySelector('.error-msg')?.getAttribute('role')).toBe('alert');
    unmount(comp);
  });
});

describe('CreateSessionSheet — B4/B6 da revisão final da branch', () => {
  it('B4: criar conta recarrega o catálogo — modelo da conta anterior não vaza pro create', async () => {
    vi.mocked(api.listClaudeConfigs).mockResolvedValue([
      { path: '/home/x/.claude', label: 'atual', active: true },
      { path: '/home/x/.claude-nova', label: '.claude-nova', active: false },
    ]);
    mockModelosPorConta();
    vi.mocked(api.criarConta).mockResolvedValue(
      { path: '/home/x/.claude-nova', label: '.claude-nova', active: false });

    const { comp } = montar();
    await flush();
    await escolherPasta();
    await escolherNoCombo('#model-pick', 'sonnet');   // escolha na conta A

    // "+ conta": caminho programático que não recarregava o catálogo (B4).
    (document.querySelector('.conta-row .conta-add') as HTMLElement).click();
    await tick();
    const input = document.querySelector('.conta-nova input') as HTMLInputElement;
    input.value = 'nova';
    input.dispatchEvent(new Event('input'));
    await tick();
    (document.querySelector('.conta-nova .conta-add') as HTMLElement).click(); // criar
    await flush();

    // A conta nova virou a seleção e a escolha da conta A foi zerada: combo em Padrão, e a
    // lista agora é a da conta B (disjunta) — 'sonnet' nem está clicável.
    expect((document.querySelector('#model-pick') as HTMLElement).textContent).toContain(m.criar_padrao());
    (document.querySelector('#model-pick') as HTMLElement).click();
    await tick();
    const rotulos = [...document.querySelectorAll('.sel-item')].map((b) => b.textContent ?? '');
    expect(rotulos.some((t) => t.includes('sonnet'))).toBe(false);
    expect(rotulos.some((t) => t.includes('gpt-novo'))).toBe(true);
    (document.body.querySelector('.sel-fora') as HTMLElement)?.click();
    await tick();

    // create manda model/effort NULOS até o usuário escolher na lista B.
    (document.querySelector('.primary-btn') as HTMLElement).click();
    await flush();
    expect(onCreate).toHaveBeenCalledWith(
      'x', '/tmp/x', '/home/x/.claude-nova', 'claude', null, null, null, null, null, false, null, false, null);
    vi.mocked(api.modelOptions).mockRestore();
    unmount(comp);
  });

  it('B4: apagar conta recarrega o catálogo — modelo da conta apagada não vaza pro create', async () => {
    vi.mocked(api.listClaudeConfigs)
      .mockResolvedValueOnce([
        { path: '/home/x/.claude', label: 'atual', active: true },
        { path: '/home/x/.claude-nova', label: '.claude-nova', active: false },
      ])
      .mockResolvedValue([{ path: '/home/x/.claude', label: 'atual', active: true }]);
    mockModelosPorConta();
    vi.mocked(api.apagarConta).mockResolvedValue({ ok: true });

    const { comp } = montar();
    await flush();
    await escolherPasta();
    // Seleciona a conta apagável: o onchange do combo já recarrega a lista dela (caminho vivo).
    await escolherNoCombo('#cfg-pick', '.claude-nova');
    await escolherNoCombo('#model-pick', 'gpt-novo');
    await confirmarApagar();

    // A seleção voltou pra conta ativa, a escolha da apagada foi zerada e a lista é a da ativa.
    expect((document.querySelector('#model-pick') as HTMLElement).textContent).toContain(m.criar_padrao());
    (document.querySelector('#model-pick') as HTMLElement).click();
    await tick();
    const rotulos = [...document.querySelectorAll('.sel-item')].map((b) => b.textContent ?? '');
    expect(rotulos.some((t) => t.includes('gpt-novo'))).toBe(false);
    expect(rotulos.some((t) => t.includes('sonnet'))).toBe(true);
    (document.body.querySelector('.sel-fora') as HTMLElement)?.click();
    await tick();

    (document.querySelector('.primary-btn') as HTMLElement).click();
    await flush();
    expect(onCreate).toHaveBeenCalledWith(
      'x', '/tmp/x', '/home/x/.claude', 'claude', null, null, null, null, null, false, null, false, null);
    vi.mocked(api.modelOptions).mockRestore();
    unmount(comp);
  });

  it('B4: apagar com a lista de contas fora do ar também recarrega o catálogo', async () => {
    vi.mocked(api.listClaudeConfigs)
      .mockResolvedValueOnce([
        { path: '/home/x/.claude', label: 'atual', active: true },
        { path: '/home/x/.claude-nova', label: '.claude-nova', active: false },
      ])
      .mockRejectedValue(new Error('fora do ar'));
    mockModelosPorConta();
    vi.mocked(api.apagarConta).mockResolvedValue({ ok: true });

    const { comp } = montar();
    await flush();
    await escolherPasta();
    await escolherNoCombo('#cfg-pick', '.claude-nova');
    await escolherNoCombo('#model-pick', 'gpt-novo');
    await confirmarApagar();

    // O aviso de refresh falho aparece, a seleção volta pra ativa e a escolha da apagada some.
    expect(document.body.textContent).toContain(m.contas_conversas_nao_confirmadas({ nome: 'nova' }));
    expect(document.body.textContent).toContain(m.criar_conta_lista_falhou());
    expect((document.querySelector('#model-pick') as HTMLElement).textContent).toContain(m.criar_padrao());
    (document.querySelector('.primary-btn') as HTMLElement).click();
    await flush();
    expect(onCreate).toHaveBeenCalledWith(
      'x', '/tmp/x', '/home/x/.claude', 'claude', null, null, null, null, null, false, null, false, null);
    vi.mocked(api.modelOptions).mockRestore();
    unmount(comp);
  });

  it('conta presa: a confirmação lista o que prende e Liberar reapaga com release', async () => {
    vi.mocked(api.listClaudeConfigs).mockResolvedValue([
      { path: '/home/x/.claude', label: 'atual', active: true },
      { path: '/home/x/.claude-nova', label: '.claude-nova', active: false },
    ]);
    mockModelosPorConta();
    vi.mocked(api.apagarConta)
      .mockRejectedValueOnce(Object.assign(new Error('preso'), { status: 409,
        envelope: { code: 'erro_sessao_usa_conta', params: { sessoes: ['s1'], processos: [] } } }))
      .mockResolvedValue({ ok: true });

    const { comp } = montar();
    await flush();
    await escolherPasta();
    await escolherNoCombo('#cfg-pick', '.claude-nova');
    await confirmarApagar();

    expect(document.body.textContent).toContain(m.contas_liberar_titulo({ nome: 'nova' }));
    expect(document.body.textContent).toContain(m.contas_liberar_sessoes({ lista: 's1' }));
    [...(document.querySelectorAll('.conta-add') as unknown as HTMLElement[])]
      .find((b) => b.textContent === m.contas_liberar_confirmar())!.click();
    await flush();
    expect(api.apagarConta).toHaveBeenLastCalledWith(null, 'nova', true, true);
    vi.mocked(api.modelOptions).mockRestore();
    unmount(comp);
  });

  it('B6: escolher Padrão apaga a preferência — a reabertura seguinte abre em Padrão', async () => {
    vi.mocked(api.listClaudeConfigs)
      .mockResolvedValue([{ path: '/home/x/.claude', label: 'atual', active: true }]);

    const { comp } = montar();
    await flush();

    // 1ª abertura: escolhe sonnet/high e cria — a memória é gravada.
    await escolherPasta();
    await escolherNoCombo('#model-pick', 'sonnet');
    await escolherNoCombo('#effort-pick', 'high');
    (document.querySelector('.primary-btn') as HTMLElement).click();
    await flush();
    expect(localStorage.getItem('cp_last_model:test:claude:-')).toBe('sonnet');
    expect(localStorage.getItem('cp_last_model:test:claude:-:effort')).toBe('high');

    // 2ª abertura: a memória restaura sonnet/high; o usuário escolhe Padrão nos dois e cria.
    await reabrirFechado();
    expect((document.querySelector('#model-pick') as HTMLElement).textContent).toContain('sonnet');
    await escolherNoCombo('#model-pick', m.criar_padrao());
    await escolherNoCombo('#effort-pick', m.criar_padrao());
    (document.querySelector('.primary-btn') as HTMLElement).click();
    await flush();

    // B6: o create APAGA as chaves — sem o removeItem, a 3ª abertura restauraria sonnet/high.
    expect(localStorage.getItem('cp_last_model:test:claude:-')).toBeNull();
    expect(localStorage.getItem('cp_last_model:test:claude:-:effort')).toBeNull();

    // 3ª abertura: abre em Padrão, não na escolha da 1ª.
    await reabrirFechado();
    expect((document.querySelector('#model-pick') as HTMLElement).textContent).toContain(m.criar_padrao());
    expect((document.querySelector('#effort-pick') as HTMLElement).textContent).toContain(m.criar_padrao());
    unmount(comp);
  });
});

describe('CreateSessionSheet — provider sonda (C5)', () => {
  it('pré-seleciona Codex quando é o padrão do servidor com Claude instalado', async () => {
    vi.mocked(api.getProviders).mockResolvedValueOnce({
      claude: { disponivel: true, motivo: null, default: false },
      codex: { disponivel: true, motivo: null, default: true },
    });
    const { comp } = montar();
    await flush();
    await escolherPasta();
    const selected = document.querySelector('.provider-tile[aria-pressed="true"]');
    expect(selected?.textContent).toContain('Codex');
    unmount(comp);
  });

  it('provider ausente desabilita botão, mostra frase e bloqueia criação', async () => {
    vi.mocked(api.getProviders).mockResolvedValue({
      claude: { disponivel: false, motivo: 'nao_encontrado' },
      codex: { disponivel: true, motivo: null },
      pi: { disponivel: true, motivo: null },
      kimi: { disponivel: true, motivo: null },
    });
    const { comp } = montar();
    await flush();
    await escolherPasta();
    const claudeBtn = [...document.querySelectorAll('.provider-tile') as unknown as HTMLButtonElement[]].find(b => b.textContent!.trim().endsWith('Claude'))!;
    expect(claudeBtn.disabled).toBe(true);
    expect(document.body.textContent).toContain(m.criar_provider_ausente({ p: 'claude' }));
    const primary = document.querySelector('.primary-btn') as HTMLButtonElement;
    expect(primary.disabled).toBe(true);
    primary.click();
    await flush();
    expect(onCreate).not.toHaveBeenCalled();
    unmount(comp);
  });

  it('falha da sonda não desabilita ninguém (fail-open)', async () => {
    vi.mocked(api.getProviders).mockRejectedValue(new Error('falha'));
    const { comp } = montar();
    await flush();
    await escolherPasta();
    for (const name of ['Claude', 'Codex', 'Pi', 'Kimi']) {
      const btn = [...document.querySelectorAll('.provider-tile') as unknown as HTMLButtonElement[]].find(b => b.textContent!.trim().endsWith(name))!;
      expect(btn.disabled).toBe(false);
    }
    expect(document.body.textContent).not.toContain('não encontrado');
    unmount(comp);
  });

  it('abertura com alvo faz uma única chamada à sonda', async () => {
    let chamadas = 0;
    vi.mocked(api.getProviders).mockImplementation(async () => {
      chamadas++;
      return { claude: { disponivel: true, motivo: null }, codex: { disponivel: true, motivo: null }, pi: { disponivel: true, motivo: null }, kimi: { disponivel: true, motivo: null } };
    });
    const { comp } = montar();
    await flush();
    await escolherPasta();
    expect(chamadas).toBe(1);
    unmount(comp);
  });

  it('resposta velha não vence troca de servidor', async () => {
    // Deferred para controlar ordem
    let resolveVelha!: (v: any) => void;
    let resolveNova!: (v: any) => void;
    const velha = new Promise<any>(r => { resolveVelha = r; });
    const nova = new Promise<any>(r => { resolveNova = r; });
    let chamadas = 0;
    vi.mocked(api.getProviders).mockImplementation(() => {
      chamadas++;
      if (chamadas === 1) return velha;
      if (chamadas === 2) return nova;
      return Promise.resolve({ claude: { disponivel: true, motivo: null }, codex: { disponivel: true, motivo: null }, pi: { disponivel: true, motivo: null }, kimi: { disponivel: true, motivo: null } });
    });
    const { comp } = montar();
    await flush();
    await escolherPasta();
    // primeira chamada é da abertura (velha pendente)
    // simula troca de servidor: pickTarget com novo servidor
    // Como o harness tem servers=[], pickTarget não é chamado com dois servidores; simulamos fechando e reabrindo
    // Fecha e reabre para gerar segunda chamada (nova)
    (document.querySelector('[data-testid="sheet-toggle"]') as HTMLElement).click();
    await flush();
    (document.querySelector('[data-testid="sheet-toggle"]') as HTMLElement).click();
    await flush();
    await escolherPasta();
    // Agora temos duas chamadas pendentes: velha (1) e nova (2)
    // Resolve nova primeiro como todos disponíveis, depois velha como claude ausente
    resolveNova({ claude: { disponivel: true, motivo: null }, codex: { disponivel: true, motivo: null }, pi: { disponivel: true, motivo: null }, kimi: { disponivel: true, motivo: null } });
    await flush();
    resolveVelha({ claude: { disponivel: false, motivo: 'nao_encontrado' }, codex: { disponivel: true, motivo: null }, pi: { disponivel: true, motivo: null }, kimi: { disponivel: true, motivo: null } });
    await flush();
    const claudeBtn = [...document.querySelectorAll('.provider-tile') as unknown as HTMLButtonElement[]].find(b => b.textContent!.trim().endsWith('Claude'))!;
    // A resposta velha (ausente) não deve vencer
    expect(claudeBtn.disabled).toBe(false);
    unmount(comp);
  });

  it('fechar e reabrir descarta resposta velha', async () => {
    let resolveVelha!: (v: any) => void;
    let resolveNova!: (v: any) => void;
    const velha = new Promise<any>(r => { resolveVelha = r; });
    const nova = new Promise<any>(r => { resolveNova = r; });
    let chamadas = 0;
    vi.mocked(api.getProviders).mockImplementation(() => {
      chamadas++;
      if (chamadas === 1) return velha;
      return nova;
    });
    const { comp } = montar();
    await flush();
    await escolherPasta();
    // Fecha antes da velha resolver
    (document.querySelector('[data-testid="sheet-toggle"]') as HTMLElement).click();
    await flush();
    // Reabre, nova chamada
    (document.querySelector('[data-testid="sheet-toggle"]') as HTMLElement).click();
    await flush();
    await escolherPasta();
    resolveNova({ claude: { disponivel: true, motivo: null }, codex: { disponivel: true, motivo: null }, pi: { disponivel: true, motivo: null }, kimi: { disponivel: true, motivo: null } });
    await flush();
    resolveVelha({ claude: { disponivel: false, motivo: 'nao_encontrado' }, codex: { disponivel: true, motivo: null }, pi: { disponivel: true, motivo: null }, kimi: { disponivel: true, motivo: null } });
    await flush();
    const claudeBtn = [...document.querySelectorAll('.provider-tile') as unknown as HTMLButtonElement[]].find(b => b.textContent!.trim().endsWith('Claude'))!;
    expect(claudeBtn.disabled).toBe(false);
    unmount(comp);
  });

  it('sonda pendente mantém criação bloqueada e guarda bloqueia clique sintético', async () => {
    let resolve!: (v: any) => void;
    const pending = new Promise<any>(r => { resolve = r; });
    vi.mocked(api.getProviders).mockReturnValue(pending);
    const { comp } = montar();
    await flush();
    await escolherPasta();
    const primary = document.querySelector('.primary-btn') as HTMLButtonElement;
    expect(primary.disabled).toBe(true);
    // libera via DOM para provar a guarda defensiva de create()
    primary.disabled = false;
    primary.click();
    await flush();
    expect(onCreate).not.toHaveBeenCalled();
    // resolve como todos disponíveis → libera
    resolve({ claude: { disponivel: true, motivo: null }, codex: { disponivel: true, motivo: null }, pi: { disponivel: true, motivo: null }, kimi: { disponivel: true, motivo: null } });
    await flush();
    expect((document.querySelector('.primary-btn') as HTMLButtonElement).disabled).toBe(false);
    unmount(comp);
  });
});

describe('CreateSessionSheet — seletor nativo de pasta (shell Electron)', () => {
  it('com window.hangar.pickFolder: botão "Abrir pasta…" aparece e escolher preenche o passo 2', async () => {
    const pickFolder = vi.fn().mockResolvedValue('/home/jefferson/pasta-do-dialog');
    (window as unknown as { hangar?: unknown }).hangar = { pickFolder };
    try {
      const { comp } = montar();
      await flush();
      const abrir = document.querySelector('.abrir-btn') as HTMLButtonElement;
      expect(abrir).not.toBeNull();
      expect(abrir.textContent).toContain(m.criar_pasta_computador());
      // O toggle de digitar caminho continua existindo ao lado (fallback universal).
      expect(document.querySelector('.advanced-toggle')).not.toBeNull();
      abrir.click();
      await flush();
      expect(pickFolder).toHaveBeenCalledOnce();
      // desktop mostra .form-caminho; mobile, .picked-path — o que importa é o caminho na tela
      const caminho = document.querySelector('.picked-path') ?? document.querySelector('.form-caminho');
      expect((caminho as HTMLElement).textContent).toBe('/home/jefferson/pasta-do-dialog');
      unmount(comp);
    } finally {
      delete (window as unknown as { hangar?: unknown }).hangar;
    }
  });

  it('cancelar o dialog (null) não sai do passo 1', async () => {
    (window as unknown as { hangar?: unknown }).hangar = { pickFolder: vi.fn().mockResolvedValue(null) };
    try {
      const { comp } = montar();
      await flush();
      (document.querySelector('.abrir-btn') as HTMLButtonElement).click();
      await flush();
      expect(document.querySelector('.picked-path')).toBeNull();
      expect(document.querySelector('.form-caminho')).toBeNull();
      unmount(comp);
    } finally {
      delete (window as unknown as { hangar?: unknown }).hangar;
    }
  });

  it('sem window.hangar (navegador/celular): sem botão, toggle ocupa a linha', async () => {
    const { comp } = montar();
    await flush();
    expect(document.querySelector('.abrir-btn')).toBeNull();
    expect(document.querySelector('.advanced-toggle')!.classList.contains('sozinho')).toBe(true);
    unmount(comp);
  });
});

describe('CreateSessionSheet — retomar conversa da pasta', () => {
  function conversa(over: Partial<api.ArchiveEntry>): api.ArchiveEntry {
    return {
      project: '-tmp-x', cwd: '/tmp/x', session_id: 'sid', mtime: 1_700_000_000,
      preview: 'primeira', ultima: 'ultima', live: false, config_dir: null,
      conta: 'padrão', provider: 'claude', ...over,
    };
  }

  it('conversa ABERTA fica de fora da lista de retomáveis', async () => {
    // Ela e a mais recente, entao ocuparia o topo empurrando pra baixo justamente as que dá pra
    // continuar — e retomar não se aplica a uma sessão que já está viva na barra lateral.
    vi.mocked(api.getArchivePorCwd).mockResolvedValueOnce([
      conversa({ session_id: 'viva', ultima: 'esta esta aberta', live: true }),
      conversa({ session_id: 'parada', ultima: 'esta da pra retomar' }),
    ]);
    const { comp } = montar();
    await flush();
    await escolherPasta();
    expect(api.getArchivePorCwd).toHaveBeenCalledWith('/tmp/x', null, 'claude');

    (document.querySelector('.retomar-check input') as HTMLInputElement).click();
    await flush();
    const rotulos = [...document.querySelectorAll('.conversas .conversa')].map((b) => b.textContent ?? '');
    expect(rotulos.some((t) => t.includes('esta da pra retomar'))).toBe(true);
    expect(rotulos.some((t) => t.includes('esta esta aberta'))).toBe(false);
    unmount(comp);
  });
});

describe('CreateSessionSheet — servidor fora do ar', () => {
  const TRES = [
    { id: 'srv-a', label: 'Servidor A', baseUrl: 'http://a', token: 'x' },
    { id: 'srv-b', label: 'Servidor B', baseUrl: 'http://b', token: 'y' },
    { id: 'srv-c', label: 'Servidor C', baseUrl: 'http://c', token: 'z' },
  ];

  function montar(props: Record<string, unknown>) {
    const el = document.createElement('div');
    document.body.appendChild(el);
    const comp = mount(Harness, {
      target: el,
      props: { onCreate, onOpenSession: vi.fn(), ...props } as never,
    });
    return comp;
  }

  const rotulos = () =>
    [...document.querySelectorAll<HTMLButtonElement>('.server-chip')].map((c) => c.textContent!.trim());

  it('máquina desligada não é oferecida — criar sessão nela não funcionaria', async () => {
    const comp = montar({ servidores: TRES, offline: new Set(['srv-c']) });
    await flush();
    expect(rotulos()).toEqual(['Servidor A', 'Servidor B']);
    unmount(comp);
  });

  it('marca a rota mais rápida entre as visíveis, e não marca com uma medida só', async () => {
    // A mesma máquina cadastrada por duas rotas (Tailscale e VPS) é o caso real: o número é o que
    // diz qual escolher. B é o mais rápido; C está fora do ar e nem aparece.
    const comp = montar({
      servidores: TRES,
      offline: new Set(['srv-c']),
      latencias: new Map([['srv-a', 134], ['srv-b', 45]]),
    });
    await flush();
    const chips = [...document.querySelectorAll<HTMLButtonElement>('.server-chip')];
    const rapido = chips.find((c) => c.querySelector('.chip-ms.rapido'));
    expect(rapido?.textContent).toContain('Servidor B');
    expect(chips.map((c) => c.querySelector('.chip-ms')?.textContent)).toEqual(['134ms', '45ms']);
    unmount(comp);
  });

  it('uma medida só não ganha coroa — "o mais rápido" seria o único', async () => {
    const comp = montar({ servidores: TRES, latencias: new Map([['srv-a', 134]]) });
    await flush();
    expect(document.querySelector('.chip-ms.rapido')).toBeNull();
    expect(document.querySelector('.chip-ms')?.textContent).toBe('134ms');
    unmount(comp);
  });

  it('o alvo ATUAL continua visível mesmo offline: sem ele a folha ficaria sem seleção', async () => {
    // Sem servidor ativo no localStorage o alvo cai em `servers[0]` = A. Se A cair, esconder o chip
    // dele deixaria a lista inteira sem nenhum `.on` — a pessoa não veria onde a sessão vai nascer.
    const comp = montar({ servidores: TRES, offline: new Set(['srv-a', 'srv-c']) });
    await flush();
    expect(rotulos()).toEqual(['Servidor A', 'Servidor B']);
    const ligado = [...document.querySelectorAll<HTMLButtonElement>('.server-chip')]
      .find((c) => c.classList.contains('on'));
    expect(ligado?.textContent?.trim()).toBe('Servidor A');
    unmount(comp);
  });
});

describe('CreateSessionSheet — modo bastão', () => {
  const SERVIDORES = [
    { id: 'srv-a', label: 'Servidor A', baseUrl: 'http://a', token: 'x' },
    { id: 'srv-b', label: 'Servidor B', baseUrl: 'http://b', token: 'y' },
  ];

  function montarBastao(props: { servidores?: unknown[]; bastao: unknown }) {
    const el = document.createElement('div');
    document.body.appendChild(el);
    const comp = mount(Harness, {
      target: el,
      props: { onCreate, onOpenSession: vi.fn(), ...props } as never,
    });
    return { el, comp };
  }

  const campoNome = () => (document.querySelector('#session-name') as HTMLInputElement | null)?.value;

  it('abre no servidor da ORIGEM, não no ativo, e trava os outros chips', async () => {
    // Sem servidor ativo em localStorage o fallback do sheet é `servers[0]` = Servidor A. O modo
    // bastão tem que vencer isso: o dossiê é arquivo no disco do B, e criar no A daria uma sessão
    // apontando pra um caminho que não existe lá.
    const { comp } = montarBastao({
      servidores: SERVIDORES,
      bastao: { name: 'sess-1', cwd: '/tmp/x', serverId: 'srv-b' },
    });
    await flush();
    const chips = [...document.querySelectorAll<HTMLButtonElement>('.server-chip')];
    expect(chips.find((c) => c.classList.contains('on'))?.textContent?.trim()).toBe('Servidor B');
    expect(chips.find((c) => c.textContent?.includes('Servidor A'))!.disabled).toBe(true);
    expect(chips.find((c) => c.textContent?.includes('Servidor B'))!.disabled).toBe(false);
    // A frase nomeia a máquina, então tem que ser a da ORIGEM — não a que estiver selecionada.
    expect(document.querySelector('.hint-travado')?.textContent).toContain('Servidor B');
    unmount(comp);
  });

  it('servidor da origem fora da lista: recusa em vez de nomear a máquina errada', async () => {
    const { comp } = montarBastao({
      servidores: SERVIDORES,
      bastao: { name: 'sess-1', cwd: '/tmp/x', serverId: 'srv-que-sumiu' },
    });
    await flush();
    // Nada de "o dossiê está no disco de Servidor A" — a frase travada some, e a recusa aparece
    // já no cabeçalho (sem pasta escolhida o formulário nem existe).
    expect(document.querySelector('.hint-travado')).toBeNull();
    expect(document.body.textContent).toContain(m.bastao_servidor_sumiu());
    // E com a pasta escolhida o botão continua travado — `disabled` E guarda no clique.
    await escolherPasta();
    const botao = [...document.querySelectorAll<HTMLButtonElement>('.primary-btn')].at(-1)!;
    expect(botao.disabled).toBe(true);
    botao.click();
    await flush();
    expect(onCreate).not.toHaveBeenCalled();
    expect(api.passarBastao).not.toHaveBeenCalled();
    unmount(comp);
  });

  it('nome do sucessor: próxima letra livre a partir da origem', async () => {
    vi.mocked(api.getSessions).mockResolvedValueOnce(
      [{ name: 'pm18368-t24' }, { name: 'pm18368-t24b' }] as never,
    );
    const { comp } = montarBastao({
      servidores: SERVIDORES,
      bastao: { name: 'pm18368-t24', cwd: '/tmp/x', serverId: 'srv-a' },
    });
    await flush();
    expect(campoNome()).toBe('pm18368-t24c');
    unmount(comp);
  });

  it('nome do sucessor sanitiza como o backend antes de comparar e de mostrar', async () => {
    // `api.v2` vira `api-v2` no backend (sanitize_session_name). Sem sanitizar aqui, a tela
    // mostraria `api.v2b` e a checagem de colisão compararia contra um nome que não existe —
    // o choque com o `api-v2b` real só apareceria no create.
    vi.mocked(api.getSessions).mockResolvedValueOnce([{ name: 'api-v2b' }] as never);
    const { comp } = montarBastao({
      servidores: SERVIDORES,
      bastao: { name: 'api.v2', cwd: '/tmp/x', serverId: 'srv-a' },
    });
    await flush();
    expect(campoNome()).toBe('api-v2c');
    unmount(comp);
  });
});

describe('CreateSessionSheet — modelo e esforço do Codex', () => {
  // O catálogo do Codex vem do `model/list` (backend: app/codex_models.py) e os níveis são POR
  // MODELO — medido em 30/08/2026, codex-cli 0.151.0: `gpt-5.6-sol` aceita `ultra`, `gpt-5.5` não,
  // e `gpt-5.5` também não aceita `max`. Uma lista fechada na tela esconderia metade do catálogo.
  const CODEX = {
    kind: 'codex', reduced: false,
    models: [
      { id: 'gpt-5.6-sol', name: 'GPT-5.6-Sol', efforts: ['low', 'medium', 'high', 'xhigh', 'max', 'ultra'], default_effort: 'low' },
      { id: 'gpt-5.5', name: 'GPT-5.5', efforts: ['low', 'medium', 'high', 'xhigh'], default_effort: 'medium' },
    ],
  };

  async function abrirNoCodex(bastao?: { name: string; cwd: string; serverId: string }) {
    const server = { id: 'B', label: 'B', baseUrl: 'https://b.test', token: 'b' };
    vi.mocked(api.modelOptionsForServer).mockResolvedValue(CODEX as never);
    vi.mocked(api.modelOptions).mockImplementation(async (p) =>
      p === 'codex' ? (CODEX as never)
                    : ({ kind: 'claude', reduced: true, models: [{ id: 'opus' }] } as never));
    const el = document.body.appendChild(document.createElement('div'));
    const onOpenSession = vi.fn();
    const comp = mount(Harness, { target: el, props: { onCreate, onOpenSession, servidores: [server], bastao } });
    const montado = { el, comp, onOpenSession };
    await flush();
    if (!bastao) await escolherPasta();
    [...(document.querySelectorAll('.provider-tile') as unknown as HTMLElement[])]
      .find((b) => b.textContent!.trim().endsWith('Codex'))!.click();
    await flush();
    return montado;
  }

  it('mostra os limites da conta Codex selecionada como no seletor Claude', async () => {
    vi.mocked(api.getCodexAccountsForServer).mockResolvedValueOnce([
      { id: 'default', credential_id: 'codex:/test/default', home: '/test/default', name: 'Default',
        is_default: true, auth: { status: 'connected', method: 'oauth', email: 'default@example.test', plan: 'pro' },
        sync: { status: 'ready', trust_pending: false, issues: [] } },
      { id: 'google', credential_id: 'codex:/test/google', home: '/test/google', name: 'google',
        is_default: false, auth: { status: 'connected', method: 'oauth', email: 'google@example.test', plan: 'plus' },
        sync: { status: 'ready', trust_pending: false, issues: [
          { code: 'codex_account_mcp_runtime_excluded', params: { server: 'node_repl', variable: 'CODEX_HOME' } },
        ] } },
    ] as api.CodexAccount[]);
    vi.mocked(contaEstado.listarCotas).mockResolvedValue([
      { id: 'codex:/test/default', label: 'Codex', provedor: 'codex', ativa: false, estado: 'lida',
        janelas: [{ rotulo: '7d', pct: 26, reset_ts: 2_000_000_000 }] },
      { id: 'codex:/test/google', label: 'google', provedor: 'codex', ativa: false, estado: 'lida',
        janelas: [{ rotulo: '5h', pct: 12, reset_ts: 2_000_000_000 },
                  { rotulo: '7d', pct: 41, reset_ts: 2_000_000_000 }] },
    ]);

    const { comp } = await abrirNoCodex();
    await flush();
    expect(document.querySelector('[data-testid="codex-conta-cota"]')?.textContent).toContain('7d 26%');
    await escolherNoCombo('#codex-account', 'google');
    await flush();
    const text = document.querySelector('[data-testid="codex-conta-cota"]')?.textContent ?? '';
    expect(text).toContain('5h 12%');
    expect(text).toContain('7d 41%');
    const info = [...document.querySelectorAll<HTMLElement>('p')]
      .find((p) => p.textContent?.includes(m.codex_account_mcp_runtime_excluded()));
    expect(info?.getAttribute('role')).toBe('status');
    expect(info?.classList.contains('error-msg')).toBe(false);
    unmount(comp);
  });

  it('mostra a abertura enquanto o terminal está sendo criado', async () => {
    let finish!: (value: api.SessionInfo) => void;
    vi.mocked(api.createSessionForServer).mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }));
    const { comp } = await abrirNoCodex();
    try {
      (document.querySelector('.primary-btn') as HTMLElement).click();
      await flush();
      expect(document.body.textContent).toContain(m.codex_ui_abrindo_sessao());
      finish({ name: 'x', state: 'idle' });
      await flush();
    } finally {
      await unmount(comp);
    }
  });

  it('abre a sessão sem esperar a sincronização da conta no modal', async () => {
    let finish!: (value: api.CodexAccount['sync']) => void;
    vi.mocked(api.prepareCodexAccountForServer).mockReturnValueOnce(new Promise((resolve) => { finish = resolve; }));
    const { comp } = await abrirNoCodex();
    location.hash = '#/original';
    try {
      (document.querySelector('.primary-btn') as HTMLElement).click();
      await flush();
      expect(location.hash).toBe('#/chat/B/x');
    } finally {
      finish({ status: 'ready', trust_pending: false, issues: [] });
      await flush();
      await unmount(comp);
      location.hash = '';
    }
  });

  it.each([false, true])('bastão Codex captura B e descarta resposta após reabertura=%s', async (reopen) => {
    const { comp, onOpenSession } = await abrirNoCodex({ name: 'origin', cwd: '/tmp/x', serverId: 'B' });
    let resolve!: (value: api.BastaoResult) => void;
    vi.mocked(api.passarBastao).mockReturnValueOnce(new Promise((r) => resolve = r));
    location.hash = '#/original';
    try {
      (document.querySelector('.primary-btn') as HTMLElement).click(); await flush();
      expect(api.passarBastao).toHaveBeenCalledWith('origin', expect.objectContaining({ provider: 'codex', codex_account: 'default' }), expect.objectContaining({ id: 'B' }));
      if (reopen) {
        (document.querySelector('[data-testid="sheet-toggle"]') as HTMLElement).click(); await flush();
        (document.querySelector('[data-testid="sheet-toggle"]') as HTMLElement).click(); await flush();
      }
      resolve({ name: 'successor', texto: '', kickoff: '' } as api.BastaoResult); await flush();
      expect(onOpenSession).not.toHaveBeenCalled();
      expect(location.hash).toBe(reopen ? '#/original' : '#/chat/B/successor');
      if (reopen) expect(document.querySelector('.primary-btn')).not.toBeNull();
    } finally { await unmount(comp); location.hash = ''; }
  });

  it('bastão para Codex sem terminal leva a permissão escolhida', async () => {
    const { comp } = await abrirNoCodex({ name: 'origin', cwd: '/tmp/x', serverId: 'B' });
    vi.mocked(api.passarBastao).mockResolvedValueOnce({ name: 'successor', texto: '', kickoff: '' } as api.BastaoResult);
    try {
      [...document.querySelectorAll<HTMLElement>('.modo')]
        .find((b) => b.textContent?.includes(m.criar_modo_exec_headless()))!.click();
      await flush();
      await escolherNoCombo('#perm-pick', 'Ask for approval');
      (document.querySelector('.primary-btn') as HTMLElement).click(); await flush();
      expect(api.passarBastao).toHaveBeenLastCalledWith('origin',
        expect.objectContaining({ provider: 'codex', headless: true, permission_mode: 'Ask for approval' }), expect.objectContaining({ id: 'B' }));
    } finally { await unmount(comp); location.hash = ''; }
  });

  it('oferece a lista do catálogo do Codex', async () => {
    const { comp } = await abrirNoCodex();
    expect(vi.mocked(api.modelOptionsForServer).mock.calls.at(-1)?.slice(0, 5)).toEqual([
      { id: 'B', label: 'B', baseUrl: 'https://b.test', token: 'b' }, 'codex', '', null, 'default']);
    (document.querySelector('#model-pick') as HTMLElement).click();
    await tick();
    const itens = [...document.querySelectorAll('.sel-item')].map((b) => b.textContent);
    expect(itens.some((t) => t?.includes('GPT-5.6-Sol'))).toBe(true);
    unmount(comp);
  });

  it('os níveis de esforço saem do modelo escolhido, não de uma lista fixa', async () => {
    const { comp } = await abrirNoCodex();
    // Sem modelo escolhido não há níveis conhecidos: o padrão do Codex é o do config.toml dele, e
    // inventar uma lista aqui ofereceria nível que aquele modelo pode não aceitar.
    expect(document.querySelector('#effort-pick')).toBeNull();

    const niveisAbertos = async () => {
      (document.querySelector('#effort-pick') as HTMLElement).click();
      await tick();
      return [...document.querySelectorAll('.sel-item')].map((b) => b.textContent!.trim());
    };
    await escolherNoCombo('#model-pick', 'GPT-5.6-Sol');
    expect(await niveisAbertos()).toContain('ultra');
    (document.body.querySelector('.sel-fora') as HTMLElement)?.click();
    await tick();

    await escolherNoCombo('#model-pick', 'GPT-5.5');
    const niveis = await niveisAbertos();
    expect(niveis).toContain('xhigh');
    expect(niveis).not.toContain('ultra');
    expect(niveis).not.toContain('max');
    unmount(comp);
  });

  it('trocar pra um modelo sem aquele nível limpa o esforço escolhido', async () => {
    // Senão a sessão nasceria pedindo `ultra` num modelo que não o lista, e o combo mostraria um
    // valor que não está mais entre as opções.
    const { comp } = await abrirNoCodex();
    await escolherNoCombo('#model-pick', 'GPT-5.6-Sol');
    await escolherNoCombo('#effort-pick', 'ultra');
    expect(document.querySelector('#effort-pick')!.textContent).toContain('ultra');
    await escolherNoCombo('#model-pick', 'GPT-5.5');
    expect(document.querySelector('#effort-pick')!.textContent).toContain(m.criar_padrao());
    unmount(comp);
  });

  it('a escolha chega ao create', async () => {
    const { comp } = await abrirNoCodex();
    await escolherNoCombo('#model-pick', 'GPT-5.6-Sol');
    await escolherNoCombo('#effort-pick', 'xhigh');
    (document.querySelector('.primary-btn') as HTMLElement).click();
    await flush();
    // (nome, cwd, configDir, provider, engine, model, effort, permissao)
    expect(api.createSessionForServer).toHaveBeenCalledWith(expect.objectContaining({ id: 'B' }), {
      name: 'x', cwd: '/tmp/x', provider: 'codex', codex_account: 'default', headless: false, model: 'gpt-5.6-sol', effort: 'xhigh',
      remember_provider: true,
    });
    expect(window.location.hash).toBe('#/chat/B/x');
    expect(onCreate).not.toHaveBeenCalled();
    unmount(comp);
  });

  it('envia a permissão escolhida ao criar Codex sem terminal', async () => {
    const { comp } = await abrirNoCodex();
    const headless = [...document.querySelectorAll<HTMLElement>('.modo')]
      .find((b) => b.textContent?.includes(m.criar_modo_exec_headless()));
    headless!.click();
    await flush();
    const trio = document.querySelector('.trio')!;
    expect(trio.querySelector('#perm-pick')).not.toBeNull();
    expect(trio.querySelector('.context-control')).toBeNull();
    await escolherNoCombo('#perm-pick', 'Full Access');
    (document.querySelector('.primary-btn') as HTMLElement).click();
    await flush();
    expect(api.createSessionForServer).toHaveBeenCalledWith(expect.objectContaining({ id: 'B' }),
      expect.objectContaining({ provider: 'codex', headless: true, permission_mode: 'Full Access' }));
    unmount(comp);
  });

  it('Codex sem terminal sem escolha de permissão não manda o modo (o servidor usa o padrão)', async () => {
    const { comp } = await abrirNoCodex();
    const headless = [...document.querySelectorAll<HTMLElement>('.modo')]
      .find((b) => b.textContent?.includes(m.criar_modo_exec_headless()));
    headless!.click();
    await flush();
    expect(document.querySelector('#perm-pick')!.textContent).toContain(m.criar_permissao_padrao());
    (document.querySelector('.primary-btn') as HTMLElement).click();
    await flush();
    const body = vi.mocked(api.createSessionForServer).mock.calls.at(-1)![1];
    expect(body).toEqual(expect.objectContaining({ provider: 'codex', headless: true }));
    expect(body).not.toHaveProperty('permission_mode');
    unmount(comp);
  });

  it('Codex sem terminal não apaga a escolha manual durante a abertura', async () => {
    const { comp } = await abrirNoCodex();
    const headless = [...document.querySelectorAll<HTMLElement>('.modo')]
      .find((b) => b.textContent?.includes(m.criar_modo_exec_headless()));
    headless!.click();
    await flush();
    await escolherNoCombo('#perm-pick', 'Ask for approval');
    headless!.click();
    await flush();
    headless!.click();
    await flush();
    expect(document.querySelector('#perm-pick')!.textContent).toContain('Ask for approval');
    unmount(comp);
  });

  it('fechar durante a criação não navega quando a resposta chega', async () => {
    const { comp } = await abrirNoCodex();
    let resolve!: (value: api.SessionInfo) => void;
    vi.mocked(api.createSessionForServer).mockReturnValueOnce(new Promise((r) => resolve = r));
    location.hash = '#/original';
    (document.querySelector('.primary-btn') as HTMLElement).click(); await flush();
    (document.querySelector('[data-testid="sheet-toggle"]') as HTMLElement).click(); await flush();
    resolve({ name: 'x', state: 'idle' }); await flush();
    expect(location.hash).toBe('#/original');
    unmount(comp);
    location.hash = '';
  });

  it('trocar conta limpa modelo/esforço e consulta catálogo com a identidade nova', async () => {
    vi.mocked(api.getCodexAccountsForServer).mockResolvedValueOnce([
      { id: 'default', credential_id: 'codex:/test/default', home: '/test/default', name: 'Default', is_default: true, auth: { status: 'connected', method: 'oauth', email: null, plan: null }, sync: { status: 'ready', trust_pending: false, issues: [] } },
      { id: 'work', credential_id: 'codex:/test/work', home: '/test/work', name: 'Work', is_default: false, auth: { status: 'connected', method: 'oauth', email: null, plan: null }, sync: { status: 'ready', trust_pending: false, issues: [] } },
    ] as api.CodexAccount[]);
    const { comp } = await abrirNoCodex();
    await escolherNoCombo('#model-pick', 'GPT-5.6-Sol');
    await escolherNoCombo('#effort-pick', 'ultra');
    await escolherNoCombo('#codex-account', 'Work'); await flush();
    expect(document.querySelector('#model-pick')?.textContent).toContain(m.criar_padrao());
    expect(document.querySelector('#effort-pick')).toBeNull();
    expect(vi.mocked(api.modelOptionsForServer).mock.calls.at(-1)?.[4]).toBe('work');
    expect(document.body.textContent).toContain(m.codex_contexto_titulo());
    unmount(comp);
  });
});


describe('padrão compartilhado do modo de sessão', () => {
  it.each([
    ['claude', undefined], ['claude', false], ['claude', true],
    ['codex', undefined], ['codex', false], ['codex', true],
  ] as const)('convidado %s: modo %s sem consultar ou gravar configuração', async (provider, requested) => {
    vi.mocked(papelDo).mockReturnValue('guest');
    vi.mocked(api.modelOptionsForServer).mockResolvedValue({ kind: 'codex', reduced: false, models: [] } as never);
    const { comp } = montar();
    await flush(); await escolherPasta();
    if (provider === 'codex') {
      [...document.querySelectorAll<HTMLButtonElement>('.provider-tile')]
        .find((b) => b.textContent?.trim().endsWith('Codex'))!.click();
      await flush();
    }
    const modes = [...document.querySelectorAll<HTMLButtonElement>('.modo')];
    expect(modes.map((b) => b.getAttribute('aria-pressed'))).toEqual(['false', 'false']);
    expect(document.body.textContent).toContain(m.session_mode_server_default());
    if (requested !== undefined) { modes[requested ? 1 : 0].click(); await flush(); }
    (document.querySelector('.primary-btn') as HTMLButtonElement).click();
    await flush();
    if (provider === 'claude') expect(onCreate.mock.calls.at(-1)?.[9]).toBe(requested);
    else {
      const body = vi.mocked(api.createSessionForServer).mock.calls.at(-1)?.[1];
      expect(body).toBeDefined();
      if (requested === undefined) expect(body).not.toHaveProperty('headless');
      else expect(body?.headless).toBe(requested);
    }
    expect(api.getConfig).not.toHaveBeenCalled();
    expect(api.getConfigForServer).not.toHaveBeenCalled();
    expect(api.patchConfig).not.toHaveBeenCalled();
    expect(api.patchConfigForServer).not.toHaveBeenCalled();
    await unmount(comp);
  });

  it('leitura tardia não substitui a escolha humana e grava só o clique', async () => {
    let finish!: (value: api.ConfigServidor) => void;
    vi.mocked(api.getConfigForServer).mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    const { comp } = montar();
    await flush(); await escolherPasta();
    const terminal = [...document.querySelectorAll<HTMLButtonElement>('.modo')]
      .find((b) => b.textContent?.includes(m.criar_modo_exec_tmux()))!;
    terminal.click(); await flush();
    expect(api.patchConfigForServer).toHaveBeenCalledWith(expect.anything(), { headless_default: false });
    finish({ campos: { headless_default: { valor: true, definido: true, origem: 'app' } }, somente_leitura: {} });
    await flush();
    expect(terminal.getAttribute('aria-pressed')).toBe('true');
    await unmount(comp);
  });

  it('expõe erro ao falhar a gravação do padrão', async () => {
    vi.mocked(api.patchConfigForServer).mockRejectedValueOnce(new Error('offline'));
    const { comp } = montar();
    await flush(); await escolherPasta();
    const headless = [...document.querySelectorAll<HTMLButtonElement>('.modo')]
      .find((b) => b.textContent?.includes(m.criar_modo_exec_headless()))!;
    headless.click(); await flush();
    expect(document.body.textContent).toContain(m.session_mode_save_failed());
    await unmount(comp);
  });
});

it('resposta do servidor anterior não troca o modo do destino atual', async () => {
  let finish!: (value: api.ConfigServidor) => void;
  vi.mocked(api.getConfigForServer).mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
  const el = document.body.appendChild(document.createElement('div'));
  const comp = mount(Harness, { target: el, props: { onCreate, onOpenSession: vi.fn(), servidores: [
    { id: 'mode-a', label: 'mode-a', baseUrl: 'http://a', token: 'a' },
    { id: 'mode-b', label: 'mode-b', baseUrl: 'http://b', token: 'b' },
  ] } });
  await flush();
  [...document.querySelectorAll<HTMLButtonElement>('.server-chip')].find((b) => b.textContent?.includes('mode-b'))!.click();
  await flush(); await escolherPasta();
  finish({ campos: { headless_default: { valor: true, definido: true, origem: 'app' } }, somente_leitura: {} });
  await flush();
  const terminal = [...document.querySelectorAll<HTMLButtonElement>('.modo')]
    .find((b) => b.textContent?.includes(m.criar_modo_exec_tmux()))!;
  expect(terminal.getAttribute('aria-pressed')).toBe('true');
  expect(api.patchConfigForServer).not.toHaveBeenCalled();
  await unmount(comp);
});


it('mantém a folha aberta até a gravação do modo responder', async () => {
  let fail!: (error: Error) => void;
  vi.mocked(api.patchConfigForServer).mockImplementationOnce(() => new Promise((_resolve, reject) => { fail = reject; }));
  const { comp } = montar();
  try {
    await flush(); await escolherPasta();
    [...document.querySelectorAll<HTMLButtonElement>('.modo')].find((b) => b.textContent?.includes(m.criar_modo_exec_headless()))!.click();
    await flush();
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
    await flush();
    expect(document.querySelector('[role="dialog"]')).not.toBeNull();
    fail(new Error('offline'));
    await flush();
    expect(document.body.textContent).toContain(m.session_mode_save_failed());
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
    await flush();
    expect(document.querySelector('[role="dialog"]')).toBeNull();
  } finally { await unmount(comp); }
});

describe('CreateSessionSheet — motor GPT do CLIProxyAPI local', () => {
  const motor = {
    label: 'GPT proxy', base_url: 'http://127.0.0.1:8317/v1', model: 'gpt-5.5', api_key: '', api_key_definida: true,
    cliproxy_accounts: [
      { account: 'a1', credential_id: 'codex:a1', email: 'a1@example.test', label: 'conta-um' },
      { account: 'a2', credential_id: 'codex:a2', email: 'a2@example.test', label: 'conta-dois' },
    ],
  };

  it('a conta ChatGPT e o Fast escolhidos vão no create', async () => {
    vi.mocked(api.listClaudeConfigs).mockRejectedValue(new Error('fora do ar'));
    vi.mocked(api.getEngines).mockResolvedValue({ motores: { gpt: motor }, arquivo_corrompido: false, arquivo_caminho: '' });
    vi.mocked(api.modelOptions).mockImplementation(async (_p, engine) => engine
      ? { kind: 'engine', reduced: false, models: [{ id: 'gpt-5.5', supports_fast: true }] }
      : { kind: 'claude', reduced: true, models: [{ id: 'opus' }] });
    const { comp } = montar();
    try {
      await flush();
      await escolherPasta();
      (document.querySelector('.mais-cab') as HTMLElement).click();
      await flush();
      await escolherNoCombo('#engine-pick', 'GPT proxy');
      await flush();
      await escolherNoCombo('#engine-account-pick', 'conta-dois');
      await flush();
      expect(api.modelOptions).toHaveBeenLastCalledWith('claude', 'gpt', null, undefined, 'a2');
      const fast = document.querySelector('.fast-check input') as HTMLInputElement;
      expect(fast.disabled).toBe(true);
      await escolherNoCombo('#model-pick', 'gpt-5.5');
      expect(fast.disabled).toBe(false);
      fast.click();
      await flush();
      (document.querySelector('.primary-btn') as HTMLElement).click();
      await flush();
      expect(onCreate.mock.calls.at(-1)?.[13]).toEqual({ engine_account: 'a2', service_tier: 'priority' });
    } finally {
      unmount(comp);
      vi.mocked(api.getEngines).mockResolvedValue({ motores: {}, arquivo_corrompido: false, arquivo_caminho: '' });
    }
  });

  it('conta do proxy que não se leu vira aviso e não trava o create', async () => {
    vi.mocked(api.listClaudeConfigs).mockRejectedValue(new Error('fora do ar'));
    vi.mocked(api.getEngines).mockResolvedValue({ motores: { gpt: { ...motor, cliproxy_warning: 'credential-unread' } },
      arquivo_corrompido: false, arquivo_caminho: '' });
    vi.mocked(api.modelOptions).mockImplementation(async (_p, engine) => engine
      ? { kind: 'engine', reduced: false, models: [{ id: 'gpt-5.5' }] }
      : { kind: 'claude', reduced: true, models: [{ id: 'opus' }] });
    const { comp } = montar();
    try {
      await flush();
      await escolherPasta();
      (document.querySelector('.mais-cab') as HTMLElement).click();
      await flush();
      await escolherNoCombo('#engine-pick', 'GPT proxy');
      await flush();
      expect(document.body.textContent).toContain('credential-unread');
      expect((document.querySelector('.primary-btn') as HTMLButtonElement).disabled).toBe(false);
    } finally {
      unmount(comp);
      vi.mocked(api.getEngines).mockResolvedValue({ motores: {}, arquivo_corrompido: false, arquivo_caminho: '' });
    }
  });

  it('erro do proxy aparece e trava o create', async () => {
    vi.mocked(api.listClaudeConfigs).mockRejectedValue(new Error('fora do ar'));
    vi.mocked(api.getEngines).mockResolvedValue({ motores: { gpt: { ...motor, cliproxy_accounts: [], cliproxy_error: 'sem-config' } },
      arquivo_corrompido: false, arquivo_caminho: '' });
    const { comp } = montar();
    try {
      await flush();
      await escolherPasta();
      (document.querySelector('.mais-cab') as HTMLElement).click();
      await flush();
      await escolherNoCombo('#engine-pick', 'GPT proxy');
      await flush();
      expect(document.body.textContent).toContain(m.native_create_proxy_error({ reason: 'sem-config' }));
      expect((document.querySelector('.primary-btn') as HTMLButtonElement).disabled).toBe(true);
    } finally {
      unmount(comp);
      vi.mocked(api.getEngines).mockResolvedValue({ motores: {}, arquivo_corrompido: false, arquivo_caminho: '' });
    }
  });
});
