import { expect, mock, test } from 'claude-code/testing'
import { chaveDe, contratoTarefas, PREFIXO_CONTRATO_TAREFAS } from './faixa'
import type { Workflow } from './gh'

const LONGO = 'build (ubuntu-latest, linux-x86_64, x86_64-unknown-linux-gnu, true, target/x86_64-unknown-linux-gnu/release)'

const PR = { number: 103, title: 'feat: instalador', url: 'pr', state: 'OPEN', isDraft: false, reviewDecision: 'REVIEW_REQUIRED',
  statusCheckRollup: [
    { __typename: 'CheckRun', status: 'COMPLETED', conclusion: 'FAILURE' },
    { __typename: 'CheckRun', status: 'IN_PROGRESS', conclusion: null },
  ] }
const run = (id: number, wf: string, sha: string, status: string, conclusion = '') =>
  ({ databaseId: id, workflowName: wf, status, conclusion, headSha: sha, url: `u${id}` })
const RUNS: Record<string, unknown[]> = {
  cccccccc: [run(3, 'CI', 'cccccccc', 'completed', 'failure'), run(1, 'Native', 'cccccccc', 'in_progress')],
  bbbbbbbb: [run(2, 'CI', 'bbbbbbbb', 'in_progress')],
}
const JOBS: Record<string, unknown[]> = {
  3: [{ name: 'backend', status: 'completed', conclusion: 'success' },
    { name: 'passos', status: 'completed', conclusion: 'failure', steps: [{ name: 'Run de=x', status: 'completed', conclusion: 'failure' }] }],
  2: [],
  1: [{ name: LONGO, status: 'completed', conclusion: 'success', steps: [{ name: 'Set up job', status: 'completed', conclusion: 'success' }] },
    { name: 'build (windows-latest, windows-x86_64, .exe, true)', status: 'in_progress', conclusion: '',
    steps: [{ name: 'Run cargo build --locked', status: 'in_progress', conclusion: '' }] }],
}

function gh(argv: readonly string[]): string | null {
  const a = argv.join(' ')
  if (a === 'git remote get-url origin') return 'https://github.com/a/b'
  if (a === 'git branch --show-current') return 'feat/x'
  if (a === 'git rev-parse HEAD') return 'cccccccc'
  if (a.startsWith('gh pr view')) return JSON.stringify(PR)
  if (a.startsWith('gh run list --branch')) return JSON.stringify(Object.values(RUNS).flat())
  if (a.startsWith('gh run list')) return JSON.stringify(RUNS[argv[4] ?? ''] ?? [])
  if (a.startsWith('gh run view')) return JSON.stringify({ jobs: JOBS[argv[3] ?? ''] ?? [] })
  return null
}

const ABOVE = { hasSurvey: false, isWorking: false, maxRows: 40, bodyColumns: 100 } as never

const textos = (n: unknown): string[] => {
  if (typeof n === 'string') return [n]
  if (!n || typeof n !== 'object') return []
  const o = n as { props?: { label?: string }; children?: unknown[] }
  return [...(o.props?.label ? [o.props.label] : []), ...(o.children ?? []).flatMap(textos)]
}

test('faixa aberta detalha o run mais novo de cada workflow; ▾ recolhe numa linha só', async ($, on) => {
  mock.clock(on, { now: 1_000 })
  mock.store(on, { 'commits:sid': { em: 1, commits: [{ sha: 'cccccccc', branch: 'feat/x' }, { sha: 'bbbbbbbb', branch: 'feat/x' }] } })
  on('session.start', (_, e) => ({ cwd: e.cwd }))
  on('session.id', () => ({ value: 'sid' }) as never)
  // A faixa do engine, sob a do mod: vazia.
  on('ui.render', () => ({ type: 'Box', props: {}, children: [] }) as never)
  on('process.run', (_, e) => {
    const out = gh(e.argv)
    return { value: { exitCode: out === null ? 1 : 0, stdout: out ?? '', stderr: '' } } as never
  })
  await $.session.start({ cwd: '/tmp', surface: 'terminal', isInteractive: true })
  const ui = await $.ui.mount({ plugin: 'github-actions', surface: 'desktop', component: 'AbovePrompt', props: ABOVE })
  for (let i = 0; i < 50 && !textos(await ui.drawn()).join('|').includes('passos'); i++) await ui.redraw()

  const aberta = textos(await ui.drawn()).join('|')
  expect(aberta).toContain('PR #103')
  expect(aberta).toContain('✕ passos')
  expect(aberta).toContain('● build windows')
  expect(aberta).toContain('○ CI bbbbbbb')
  expect(aberta).not.toContain('Run cargo build --locked|')

  // Clique no workflow lista os jobs; clique no job, os passos dele.
  await ui.press({ key: chaveDe('wf', 'Native') })
  const jobsAbertos = textos(await ui.drawn()).join('|')
  expect(jobsAbertos).toContain('▾ Native')
  expect(jobsAbertos).toContain('▸ build windows|0/1 passos')
  await ui.press({ key: chaveDe('job', 'Native\nbuild (windows-latest, windows-x86_64, .exe, true)\n0') })
  expect(textos(await ui.drawn()).join('|')).toContain('●|Run cargo build --locked')
  // Nome de matriz com mais de 64 caracteres: a chave curta não derruba a faixa.
  await ui.press({ key: chaveDe('job', `Native\n${LONGO}\n0`) })
  expect(textos(await ui.drawn()).join('|')).toContain('✓|Set up job')
  await ui.press({ key: chaveDe('wf', 'Native') })
  expect(textos(await ui.drawn()).join('|')).not.toContain('0/1 passos')

  await ui.press({ key: 'alternar' })
  const recolhida = textos(await ui.drawn())
  expect(recolhida).toContain('▸')
  expect(recolhida.join('|')).not.toContain('passos')
  expect(recolhida).toContain('✕1')
})

test('cada workflow vira uma lista do hangar:tasks:v1, com os jobs como passos', () => {
  const job = (nome: string, situacao: Workflow['situacao'], passo: string | null = null) =>
    ({ nome, situacao, passo, feitos: 0, total: 0, passos: [] })
  const ws: Workflow[] = [
    { id: 1, nome: 'Native macOS', sha: 'd33d9330aa', situacao: 'falhou', url: 'u1', inicio: 0, fim: 60_000, jobs: [
      job('build (macos-latest, aarch64)', 'cancelado'), job('lint', 'ok'), job('testes', 'falhou', 'Run cargo test')] },
    { id: 2, nome: 'Package', sha: 'd33d9330aa', situacao: 'rodando', url: 'u2', inicio: 0, fim: null, jobs: [
      job('pack', 'rodando', 'Run npm pack'), job('sign', 'esperando'), job('docs', 'pulado')] },
    { id: 3, nome: 'Novo', sha: 'd33d9330aa', situacao: 'esperando', url: 'u3', inicio: null, fim: null, jobs: [] },
  ]
  const { lists } = JSON.parse(contratoTarefas(ws, 30_000))
  expect(lists.map((l: { title: string; status: string }) => [l.title, l.status])).toEqual([
    ['Native macOS d33d933', 'error'], ['Package d33d933', 'in_progress'], ['Novo d33d933', 'waiting'],
  ])
  expect(lists[0].steps).toEqual([
    { id: '0', title: 'build macos', status: 'failed', description: 'cancelado' },
    { id: '1', title: 'lint', status: 'completed' },
    { id: '2', title: 'testes', status: 'failed', description: 'falhou em “cargo test”' },
  ])
  expect(lists[1].steps.map((s: { status: string }) => s.status)).toEqual(['in_progress', 'pending', 'skipped'])
  expect(lists[1].steps[0].description).toBe('npm pack')
  // Sem job ainda o app descartaria a lista: um passo de espera a mantém.
  expect(lists[2].steps).toEqual([{ id: '0', title: 'aguardando os jobs', status: 'pending' }])
  expect(lists[0].id).not.toBe(lists[1].id)
})

test('a faixa publica o marcador de tarefas num bloco só dos workflows, fora o cabeçalho', async ($, on) => {
  mock.clock(on, { now: 1_000 })
  mock.store(on, { 'commits:sid': { em: 1, commits: [{ sha: 'cccccccc', branch: 'feat/x' }] } })
  on('session.start', (_, e) => ({ cwd: e.cwd }))
  on('session.id', () => ({ value: 'sid' }) as never)
  on('ui.render', () => ({ type: 'Box', props: {}, children: [] }) as never)
  on('process.run', (_, e) => {
    const out = gh(e.argv)
    return { value: { exitCode: out === null ? 1 : 0, stdout: out ?? '', stderr: '' } } as never
  })
  await $.session.start({ cwd: '/tmp', surface: 'terminal', isInteractive: true })
  const ui = await $.ui.mount({ plugin: 'github-actions', surface: 'desktop', component: 'AbovePrompt', props: ABOVE })
  for (let i = 0; i < 50 && !textos(await ui.drawn()).join('|').includes('passos'); i++) await ui.redraw()

  type No = { props?: { key?: string; display?: string }; children?: unknown[] }
  const anfitrioes: No[] = []
  const visitar = (n: unknown) => {
    if (!n || typeof n !== 'object') return
    const no = n as No
    if ((no.children ?? []).some(f => (f as No)?.props?.key?.startsWith(PREFIXO_CONTRATO_TAREFAS))) anfitrioes.push(no)
    for (const f of no.children ?? []) visitar(f)
  }
  visitar(await ui.drawn())
  expect(anfitrioes).toHaveLength(1)
  const bloco = textos(anfitrioes[0]).join('|')
  // O app troca o bloco inteiro pelos cartões e só desenha cartão do que ainda roda: o PR, o workflow que já falhou
  // e o botão de abrir o run em andamento ficam de fora dele.
  expect(bloco).toContain('Native')
  expect(bloco).not.toContain('PR #103')
  expect(bloco).not.toContain('✕ passos')
  const fora = textos(await ui.drawn()).join('|').replace(bloco, '')
  expect(fora).toContain('✕ passos')
  expect(fora).toContain('abrir Native')
  const marcador = (anfitrioes[0]?.children ?? []).find(f => (f as No)?.props?.key?.startsWith(PREFIXO_CONTRATO_TAREFAS)) as No
  expect(marcador.props?.display).toBe('none')
  const { lists } = JSON.parse(marcador.props!.key!.slice(PREFIXO_CONTRATO_TAREFAS.length))
  expect(lists.map((l: { title: string }) => l.title)).toEqual(['Native ccccccc'])
})

test('gh pr merge feito pela sessão passa a mostrar o build do commit de merge na base', async ($, on) => {
  const clock = mock.clock(on, { now: 1_000 })
  mock.store(on, {})
  on('session.start', (_, e) => ({ cwd: e.cwd }))
  on('session.id', () => ({ value: 'sid' }) as never)
  on('ui.render', () => ({ type: 'Box', props: {}, children: [] }) as never)
  on('tool.call', () => ({ result: 'merged', isError: false }) as never)
  on('process.run', (_, e) => {
    const a = e.argv.join(' ')
    const out = a === 'git remote get-url origin' ? 'https://github.com/a/b'
      : a === 'git branch --show-current' ? 'main'
        : a === 'git rev-parse HEAD' ? 'aaaaaaaa'
          : a.startsWith('gh pr view 106') ? JSON.stringify({ state: 'MERGED', mergeCommit: { oid: 'dddddddd' }, baseRefName: 'main' })
            : a.startsWith('gh run list --branch main') ? JSON.stringify([run(9, 'Native', 'dddddddd', 'in_progress'), run(8, 'Native', 'eeeeeeee', 'in_progress')])
              : a.startsWith('gh run view 9') ? JSON.stringify({ jobs: [] })
                : null
    return { value: { exitCode: out === null ? 1 : 0, stdout: out ?? '', stderr: out === null ? 'no pull requests found' : '' } } as never
  })
  await $.session.start({ cwd: '/tmp', surface: 'terminal', isInteractive: true })
  await $.tool.call({ tool: 'Bash', command: 'gh pr merge 106 --merge' } as never)
  await clock.advance(5_000)
  const ui = await $.ui.mount({ plugin: 'github-actions', surface: 'desktop', component: 'AbovePrompt', props: ABOVE })
  for (let i = 0; i < 50 && !textos(await ui.drawn()).join('|').includes('Native'); i++) await ui.redraw()
  const t = textos(await ui.drawn()).join('|')
  expect(t).toContain('▸ Native')
  expect(t).toContain('ddddddd')
  // A base recebe commits de outros: só o do merge desta sessão entra.
  expect(t).not.toContain('eeeeeee')
})

test('uma consulta lista os runs da branch numa chamada só, por mais commits que a sessão tenha empurrado', async ($, on) => {
  mock.clock(on, { now: 1_000 })
  mock.store(on, { 'commits:sid': { em: 1, commits: [{ sha: 'cccccccc', branch: 'feat/x' }, { sha: 'bbbbbbbb', branch: 'feat/x' }] } })
  on('session.start', (_, e) => ({ cwd: e.cwd }))
  on('session.id', () => ({ value: 'sid' }) as never)
  on('ui.render', () => ({ type: 'Box', props: {}, children: [] }) as never)
  const listas: string[] = []
  on('process.run', (_, e) => {
    if (e.argv.join(' ').startsWith('gh run list')) listas.push(e.argv.join(' '))
    const out = gh(e.argv)
    return { value: { exitCode: out === null ? 1 : 0, stdout: out ?? '', stderr: '' } } as never
  })
  await $.session.start({ cwd: '/tmp', surface: 'terminal', isInteractive: true })
  const ui = await $.ui.mount({ plugin: 'github-actions', surface: 'desktop', component: 'AbovePrompt', props: ABOVE })
  for (let i = 0; i < 50 && !textos(await ui.drawn()).join('|').includes('passos'); i++) await ui.redraw()
  expect(textos(await ui.drawn()).join('|')).toContain('passos')
  expect(listas).toHaveLength(1)
  expect(listas[0]).toContain('--branch feat/x')
})

test('branch cheia sem o commit da sessão entre os runs listados: só esse commit é lido à parte', async ($, on) => {
  mock.clock(on, { now: 1_000 })
  mock.store(on, { 'commits:sid': { em: 1, commits: [{ sha: 'cccccccc', branch: 'feat/x' }] } })
  on('session.start', (_, e) => ({ cwd: e.cwd }))
  on('session.id', () => ({ value: 'sid' }) as never)
  on('ui.render', () => ({ type: 'Box', props: {}, children: [] }) as never)
  const outros = Array.from({ length: 100 }, (_, i) => run(1000 + i, `W${i}`, 'ffffffff', 'completed', 'success'))
  const listas: string[] = []
  on('process.run', (_, e) => {
    const a = e.argv.join(' ')
    if (a.startsWith('gh run list')) listas.push(a)
    const out = a.startsWith('gh run list --branch') ? JSON.stringify(outros) : gh(e.argv)
    return { value: { exitCode: out === null ? 1 : 0, stdout: out ?? '', stderr: '' } } as never
  })
  await $.session.start({ cwd: '/tmp', surface: 'terminal', isInteractive: true })
  const ui = await $.ui.mount({ plugin: 'github-actions', surface: 'desktop', component: 'AbovePrompt', props: ABOVE })
  for (let i = 0; i < 50 && !textos(await ui.drawn()).join('|').includes('passos'); i++) await ui.redraw()
  expect(textos(await ui.drawn()).join('|')).toContain('passos')
  expect(listas.filter(a => a.includes('--commit'))).toEqual([expect.stringContaining('--commit cccccccc')])
})
