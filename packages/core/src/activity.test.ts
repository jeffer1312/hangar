import { describe, it, expect } from 'vitest';
import { createActivityFolder, hasAgentIdentity, rotuloDeComando, matchAgentSubagent, projectSubagentActivity, subagentEnded } from './activity';
import type { ChatEvent, SubagentRun } from './types';

let seq = 0;
// Agent (launch bloqueante em background) -> vira uma linha no painel.
const launch = (tuid: string): ChatEvent =>
  ({ kind: 'tool_use', id: `e${seq++}`, tool_name: 'Agent', tool_use_id: tuid, tool_input: { description: 'Assessment A — design review' } });
// tool_result imediato do launch: traz o agentId no texto "Async agent launched...".
const launched = (tuid: string, agentId: string): ChatEvent =>
  ({ kind: 'tool_result', id: `e${seq++}`, tool_use_id: tuid, result: `Async agent launched successfully. agentId: ${agentId} (internal ID)` });
// fim real: <task-notification> numa user_msg com o <task-id> = agentId.
const done = (agentId: string): ChatEvent =>
  ({ kind: 'user_msg', id: `e${seq++}`, text: `<task-notification>\n<task-id>${agentId}</task-id>\n<status>completed</status>\n</task-notification>` });

function run(events: ChatEvent[]) {
  const f = createActivityFolder();
  f.reset(events);
  return f.snapshot();
}

describe('Agent lançado de dentro de um script do Code Mode', () => {
  it('o resultado do script que cita o lançamento não toma o lugar da chamada Agent', () => {
    const resultado: ChatEvent = { kind: 'tool_result', id: 'r-agent', tool_use_id: 'toolu_cc_a', result: '', bg_agent_id: 'ag-9' };
    const script: ChatEvent = { kind: 'tool_result', id: 'r-repl', tool_use_id: 'toolu_repl',
      result: '{"status":"async_launched","note":"Async agent launched successfully.\nagentId: ag-9 (internal ID)"}' };
    const fim: ChatEvent = { kind: 'tool_result', id: 'queued-task:ag-9:1', tool_use_id: 'task:ag-9', result: 'task-notification' };
    expect(run([launch('toolu_cc_a'), resultado, script, fim]).agents.map(a => a.running)).toEqual([false]);
  });
});

it('pelo prompt, o subagente que já existia na hora da chamada é de outra execução', () => {
  const at = Date.parse('2026-12-01T10:00:00Z') / 1000;
  const subs = [{ agentId: 'a', prompt: 'mesma tarefa', startedAt: '2026-12-01T10:00:00Z' } as SubagentRun];
  const match = (ts?: number, id = 'c') => matchAgentSubagent(subs, { id, prompt: 'mesma tarefa', ts })?.agentId;
  expect([match(at - 1), match(at + 600), match()]).toEqual(['a', undefined, 'a']);
  // A chamada de script leva a hora do fim do script.
  expect(match(at + 600, 'toolu_cc_1')).toBe('a');
});

describe('subagentes nativos do Codex', () => {
  const spawn = (name = 'spawn_agent'): ChatEvent => ({ id: 'spawn', kind: 'tool_use', tool_name: name, tool_use_id: 'launch',
    tool_input: { task_name: 'review', agent_type: 'worker', message: `gAAAA${'x'.repeat(80)}` } });
  const started: ChatEvent = { id: 'started', kind: 'tool_result', tool_use_id: 'launch', result: '{"task_name":"/root/review"}' };
  const sub = { agentId: 'thread-uuid', agentPath: '/root/review', prompt: null, state: 'finished' } as SubagentRun;

  it('lançamento e fala do pai não encerram o filho nem expõem mensagem cifrada', () => {
    for (const name of ['spawn_agent', 'collaboration.spawn_agent', 'multi_agent.spawn_agent', 'functions.spawn_agent']) {
      const activity = run([spawn(name), started, { id: 'parent', kind: 'assistant_msg', text: 'Continuo aqui.' }]);
      expect(activity.runningAgents).toBe(1);
      expect(activity.agents[0]).toMatchObject({ description: 'review', subagentType: 'worker', agentPath: '/root/review' });
      expect(activity.agents[0].agentId).toBeUndefined();
      expect(activity.agents[0].prompt).toBeUndefined();
    }
    expect(run([spawn('unrelated.spawn_agent'), started]).agents).toHaveLength(0);
  });

  it('estado nativo conclui e retoma o mesmo lançamento sem outro tool_result', () => {
    const raw = run([spawn(), started]);
    const finished = projectSubagentActivity(raw, [sub]);
    expect(finished.runningAgents).toBe(0);
    expect(raw.runningAgents).toBe(1);
    expect(projectSubagentActivity(finished, [{ ...sub, state: 'running' }]).runningAgents).toBe(1);
    expect(matchAgentSubagent([{ ...sub, agentId: 'wrong', agentPath: '/root/other' }, sub], raw.agents[0])?.agentId).toBe('thread-uuid');
  });

  it('UUID de lançamento e caminho são identidades diferentes; recusa não deixa agente rodando', () => {
    const uuid = run([spawn(), { ...started, result: '{"agent_id":"thread-uuid"}' }]);
    expect(uuid.agents[0].agentId).toBe('thread-uuid');
    expect(uuid.agents[0].agentPath).toBeUndefined();
    expect(run([spawn(), { ...started, is_error: true }]).runningAgents).toBe(0);
    expect(run([spawn(), { ...started, result: 'collab spawn failed: agent thread limit reached', is_error: false }]).runningAgents).toBe(0);
    const notice: ChatEvent = { id: 'done', kind: 'user_msg', text: '<subagent_notification>{"agent_path":"/root/review","status":{"completed":"ok"}}</subagent_notification>' };
    expect(run([spawn(), started, notice]).runningAgents).toBe(0);
  });

  it.each([false, true])('fecha pelo caminho quando o lançamento também traz UUID (aviso antes: %s)', before => {
    const both: ChatEvent = { ...started, result: '{"agent_id":"thread-uuid","task_name":"/root/review"}' };
    const notice: ChatEvent = { id: 'done', kind: 'user_msg', text: '<subagent_notification>{"agent_path":"/root/review","status":{"completed":"ok"}}</subagent_notification>' };
    const events = before ? [spawn(), notice, both] : [spawn(), both, notice];
    const folder = createActivityFolder();
    for (const event of events) folder.push(event);
    expect(folder.snapshot().runningAgents).toBe(0);
    folder.reset(events);
    expect(folder.snapshot().runningAgents).toBe(0);
    folder.push({ id: 'send', kind: 'tool_use', tool_use_id: 'send', tool_name: 'followup_task', tool_input: { target: 'thread-uuid', message: 'Continue' } });
    folder.push({ id: 'sent', kind: 'tool_result', tool_use_id: 'send', result: 'ok' });
    expect(folder.snapshot().runningAgents).toBe(1);
    folder.push({ ...notice, id: 'done-again' });
    expect(folder.snapshot().runningAgents).toBe(0);
  });
});

describe('activity — pareamento de agente background', () => {
  it('projeção usa o ID explícito antes do prompt de um registro antigo', () => {
    const activity = run([{ ...launch('launch'), tool_input: { description: 'Conferir atividade', prompt: 'mesmo roteiro' } },
      { id: 'created', kind: 'tool_result', tool_use_id: 'launch', bg_agent_id: 'right' }]);
    const wrong = { agentId: 'old', prompt: 'mesmo roteiro', state: 'finished' } as SubagentRun;
    const right = { agentId: 'right', prompt: 'outro texto registrado', state: 'running' } as SubagentRun;
    const ids = new Map([['launch', 'right']]);
    expect(projectSubagentActivity(activity, [wrong, right], ids).runningAgents).toBe(1);
    expect(projectSubagentActivity(activity, [{ ...wrong, state: 'running' }, { ...right, state: 'finished' }], ids).runningAgents).toBe(0);
  });

  it('marca terminado quando o fim vem DEPOIS do launch (ordem normal)', () => {
    const s = run([launch('tu1'), launched('tu1', 'aa0777'), done('aa0777')]);
    expect(s.runningAgents).toBe(0);
    expect(s.agents[0].running).toBe(false);
  });

  it('marca terminado quando o fim vem ANTES do launch (regressao: troca de transcript no /clear)', () => {
    // o <task-notification> do fim e processado no fold ANTES do tool_result do launch. Antes do fix
    // (pareamento dependente de ordem) o par nunca fechava e o agente ficava "rodando" pra sempre.
    const s = run([launch('tu1'), done('aa0777'), launched('tu1', 'aa0777')]);
    expect(s.runningAgents).toBe(0);
  });

  it('reconhece o launch pelo bg_agent_id mesmo sem o texto "Async agent launched"', () => {
    const semTexto: ChatEvent = { kind: 'tool_result', id: `e${seq++}`, tool_use_id: 'tu1', result: 'Agente iniciado', bg_agent_id: 'aa0777' };
    expect(run([launch('tu1'), semTexto]).runningAgents).toBe(1);
    expect(run([launch('tu1'), semTexto, done('aa0777')]).runningAgents).toBe(0);
  });

  it('colega de equipe roda do spawn até o aviso de ocioso', () => {
    const spawn: ChatEvent = { kind: 'tool_result', id: `e${seq++}`, tool_use_id: 'tu1', result: 'Spawned successfully.\nagent_id: ax-b72\nname: x', bg_agent_id: 'teammate:x' };
    const ocioso: ChatEvent = { kind: 'tool_result', id: `e${seq++}`, tool_use_id: 'task:teammate:x', result: 'task-notification' };
    expect(run([launch('tu1'), spawn]).runningAgents).toBe(1);
    expect(run([launch('tu1'), spawn, ocioso]).runningAgents).toBe(0);
  });

  it('colega reacordado por SendMessage volta a rodar; aviso atrasado da rodada anterior não fecha', () => {
    const spawn: ChatEvent = { kind: 'tool_result', id: `e${seq++}`, tool_use_id: 'tu1', result: 'Spawned successfully.', bg_agent_id: 'teammate:ana' };
    const ocioso = (ts: number): ChatEvent => ({ kind: 'tool_result', id: `e${seq++}`, tool_use_id: 'task:teammate:ana', result: 'task-notification', ts });
    const envia: ChatEvent = { kind: 'tool_use', id: `e${seq++}`, tool_use_id: 'tu2', tool_name: 'SendMessage', tool_input: { to: 'ana', message: 'mais' }, ts: 10 };
    expect(run([launch('tu1'), spawn, ocioso(5), envia]).runningAgents).toBe(1);
    expect(run([launch('tu1'), spawn, envia, ocioso(5)]).runningAgents).toBe(1);
    expect(run([launch('tu1'), spawn, envia, ocioso(5), ocioso(20)]).runningAgents).toBe(0);
    const todos: ChatEvent = { ...envia, id: `e${seq++}`, tool_input: { to: '*', message: 'mais' } };
    expect(run([launch('tu1'), spawn, ocioso(5), todos]).runningAgents).toBe(1);
    const encerra: ChatEvent = { ...envia, id: `e${seq++}`, tool_input: { to: 'ana', message: { type: 'shutdown_request' } } };
    expect(run([launch('tu1'), spawn, ocioso(5), encerra]).runningAgents).toBe(0);
  });

  it('aviso de quem só parou para esperar o próprio trabalho de fundo não termina o agente', () => {
    const esperando: ChatEvent = { kind: 'user_msg', id: `e${seq++}`, text: '<task-notification>\n<task-id>aa0777</task-id>\n'
      + '<status>completed</status>\n<summary>Agent "R1" is waiting on its own background work</summary>\n</task-notification>' };
    expect(run([launch('tu1'), launched('tu1', 'aa0777'), esperando]).runningAgents).toBe(1);
    expect(run([launch('tu1'), launched('tu1', 'aa0777'), esperando, done('aa0777')]).runningAgents).toBe(0);
    // O fim de verdade que cita a frase no resultado continua sendo fim.
    const citando: ChatEvent = { kind: 'user_msg', id: `e${seq++}`, text: '<task-notification>\n<task-id>aa0777</task-id>\n'
      + '<status>completed</status>\n<summary>Agent "R1" completed</summary>\n'
      + '<result>o aviso "is waiting on its own background work" virava fim</result>\n</task-notification>' };
    expect(run([launch('tu1'), launched('tu1', 'aa0777'), citando]).runningAgents).toBe(0);
  });

  it('task:waiting marca o agente como esperando até o fim ou a retomada', () => {
    const espera = (ts: number): ChatEvent => ({ kind: 'tool_result', id: `e${seq++}`, tool_use_id: 'task:waiting:aa0777', result: 'task-notification', ts });
    const retoma: ChatEvent = { kind: 'tool_use', id: `e${seq++}`, tool_use_id: 'tu2', tool_name: 'SendMessage', tool_input: { to: 'aa0777', message: 'continua' }, ts: 10 };
    const aceito: ChatEvent = { kind: 'tool_result', id: `e${seq++}`, tool_use_id: 'tu2', result: '{"success":true}', ts: 11 };
    const base = [launch('tu1'), launched('tu1', 'aa0777'), espera(5)];
    const a = run(base);
    expect([a.runningAgents, a.agents[0].waiting]).toEqual([1, true]);
    expect(run([...base, done('aa0777')]).runningAgents).toBe(0);
    expect(run([...base, retoma, aceito]).agents[0].waiting).toBeUndefined();
    // Aviso atrasado, anterior à retomada, não volta a marcar espera.
    expect(run([launch('tu1'), launched('tu1', 'aa0777'), retoma, aceito, espera(9)]).agents[0].waiting).toBeUndefined();
  });

  it('agente de fundo comum retomado por SendMessage ao agentId volta a rodar', () => {
    const fim = (ts: number): ChatEvent => ({ kind: 'tool_result', id: `e${seq++}`, tool_use_id: 'task:aa0777', result: 'task-notification', ts });
    const retoma: ChatEvent = { kind: 'tool_use', id: `e${seq++}`, tool_use_id: 'tu2', tool_name: 'SendMessage', tool_input: { to: 'aa0777', message: 'continua' }, ts: 10 };
    const aceito: ChatEvent = { kind: 'tool_result', id: `e${seq++}`, tool_use_id: 'tu2', result: '{"success":true}', ts: 11 };
    const recusado: ChatEvent = { ...aceito, id: `e${seq++}`, is_error: true };
    const base = [launch('tu1'), launched('tu1', 'aa0777'), fim(5), retoma];
    expect(run([...base, aceito]).runningAgents).toBe(1);
    expect(run([...base, recusado]).runningAgents).toBe(0);
    expect(run([...base, aceito, fim(20)]).runningAgents).toBe(0);
  });

  it('segue rodando enquanto nao chega o evento de fim', () => {
    const s = run([launch('tu1'), launched('tu1', 'aa0777')]);
    expect(s.runningAgents).toBe(1);
    expect(s.agents[0].running).toBe(true);
  });
});

// Agente em primeiro plano bloqueia o turno do pai: se a conversa do pai andou, ele acabou —
// mesmo sem o tool_result gravado no transcript (visto em sessão headless).
const asst = (text: string): ChatEvent => ({ kind: 'assistant_msg', id: `e${seq++}`, text });
const user = (id: string, text: string): ChatEvent => ({ kind: 'user_msg', id, text });

describe('activity — agente em primeiro plano sem tool_result', () => {
  it('termina quando o pai volta a falar', () => {
    const s = run([launch('tf1'), asst('Pronto, o subagente respondeu.')]);
    expect(s.runningAgents).toBe(0);
    expect(s.agents[0].running).toBe(false);
  });

  it('sem nada depois, segue rodando', () => {
    const s = run([launch('tf2')]);
    expect(s.agents[0].running).toBe(true);
  });

  it('guarda a hora do lançamento para o relógio dos subagentes', () => {
    expect(run([{ ...launch('tf3'), ts: 1_700 }]).agents[0].ts).toBe(1_700);
  });

  it('agente em background NAO fecha pela fala do pai, só pela notificação', () => {
    const f = createActivityFolder();
    f.reset([launch('tf3'), launched('tf3', 'ab33'), asst('Lancei, sigo aqui.')]);
    expect(f.snapshot().runningAgents).toBe(1);
    f.push(done('ab33'));
    expect(f.snapshot().runningAgents).toBe(0);
  });

  it('mensagem que não chegou ao agente nao é continuação: segue rodando', () => {
    for (const id of ['queued-abc', 'local-notice-abc']) {
      expect(run([launch('tf4'), user(id, 'e aí?')]).agents[0].running, id).toBe(true);
    }
  });

  it('fim de OUTRO trabalho de fundo nao é continuação: segue rodando', () => {
    const s = run([launch('tf5'), done('outro99')]);
    expect(s.agents[0].running).toBe(true);
  });
});

describe('activity — AgentSwarm (Kimi)', () => {
  // Lote: N subagentes de uma vez, um por item. Antes disto o AgentSwarm nao caia em nenhum case e
  // o painel de Atividade dizia "nada rolando agora" com quatro agentes trabalhando.
  const swarm = (tuid: string, itens: string[]): ChatEvent =>
    ({ kind: 'tool_use', id: `e${seq++}`, tool_name: 'AgentSwarm', tool_use_id: tuid,
       tool_input: { description: 'Assistir os 4 vídeos da PM', subagent_type: 'explore', items: itens } });

  it('vira uma linha, com a contagem de itens do lote', () => {
    const s = run([swarm('tu9', ['a.mp4', 'b.mp4', 'c.mp4', 'd.mp4'])]);
    expect(s.agents).toHaveLength(1);
    expect(s.agents[0].description).toContain('Assistir os 4 vídeos da PM');
    expect(s.agents[0].description).toContain('4');
    expect(s.agents[0].subagentType).toBe('explore');
  });

  it('sem items, nao inventa contagem', () => {
    const s = run([swarm('tu9', [])]);
    expect(s.agents[0].description).toBe('Assistir os 4 vídeos da PM');
  });
});

// ── shells de fundo (`Bash` com run_in_background) ──────────────────────────────────────────
// Mesma mecânica do agente em background: o tool_result chega NA HORA com o id, e o fim real vem
// como <task-notification>. O que muda é a armadilha: o texto do lançamento pode aparecer na SAÍDA
// de um comando qualquer, e um resultado desses não pode virar um shell que nunca fecha.
const bash = (tuid: string, cmd: string, fundo = true): ChatEvent =>
  ({ kind: 'tool_use', id: `e${seq++}`, tool_name: 'Bash', tool_use_id: tuid,
     tool_input: { command: cmd, run_in_background: fundo } });
const bashOk = (tuid: string, bgId: string): ChatEvent =>
  ({ kind: 'tool_result', id: `e${seq++}`, tool_use_id: tuid,
     result: `Command running in background with ID: ${bgId}. Output is being written to /tmp/x.output` });
const resultado = (tuid: string, texto: string): ChatEvent =>
  ({ kind: 'tool_result', id: `e${seq++}`, tool_use_id: tuid, result: texto });

describe('activity — shells de fundo', () => {
  it('conta como rodando até a notificação de fim chegar', () => {
    const f = createActivityFolder();
    f.reset([bash('tb1', 'uv run pytest -q'), bashOk('tb1', 'bxyz')]);
    expect(f.snapshot().runningShells).toBe(1);
    expect(f.snapshot().shells[0].command).toBe('uv run pytest -q');
    expect(f.snapshot().shells[0].taskId).toBe('bxyz');
    f.push(done('bxyz'));
    expect(f.snapshot().runningShells).toBe(0);
    expect(f.snapshot().shells[0].running).toBe(false);
  });

  it('o fim que chega ANTES do lançamento fecha o par igual', () => {
    // Mesmo reordenamento que o reseed do /clear já causava nos agentes.
    const s = run([done('bzzz'), bash('tb2', 'npm run build'), bashOk('tb2', 'bzzz')]);
    expect(s.runningShells).toBe(0);
  });

  it('Bash comum nao vira shell de fundo', () => {
    const s = run([bash('tb3', 'ls', false), resultado('tb3', 'a\nb')]);
    expect(s.shells).toHaveLength(0);
  });

  it('resultado de primeiro plano que CITA o id de um shell real nao rouba o par dele', () => {
    // É este o cenário que o `bgPendente` protege, e ele é estreito: um comando comum (um `grep`
    // neste repo devolve a frase do lançamento) cujo texto cita o MESMO id de um shell de verdade.
    // Sem o guard, esse resultado sequestraria o mapa `bgAgent` — o fim de `B1` fecharia o tool_use
    // do grep, e o shell verdadeiro ficaria "rodando" pra sempre, sem nada na tela dizendo isso.
    const s = run([
      bash('tb4', 'uv run pytest -q'), bashOk('tb4', 'B1'),
      bash('tb5', 'grep -rn "background with ID" .', false),
      resultado('tb5', 'activity.test.ts: Command running in background with ID: B1'),
      done('B1'),
    ]);
    expect(s.runningShells).toBe(0);
    expect(s.shells.find((x) => x.id === 'tb4')?.running).toBe(false);
  });

  it('pediu fundo e o harness RECUSOU: termina ali, nao fica rodando', () => {
    const s = run([bash('tb5', 'sleep 60'),
                   resultado('tb5', 'Blocked: sleep 60 followed by...')]);
    expect(s.shells).toHaveLength(1);
    expect(s.runningShells).toBe(0);
  });

  it('rodando primeiro na lista', () => {
    const s = run([bash('tb6', 'primeiro'), bashOk('tb6', 'b1'), done('b1'),
                   bash('tb7', 'segundo'), bashOk('tb7', 'b2')]);
    expect(s.shells.map((x) => x.command)).toEqual(['segundo', 'primeiro']);
  });
});

// Casos REAIS desta máquina (os que apareceram no painel), não inventados: a lista é estreita e o
// encanamento comia a linha inteira antes do comando aparecer.
describe('rotuloDeComando', () => {
  it('tira o cd da frente, a redirecao e o tail do fim', () => {
    expect(rotuloDeComando('cd /home/jefferson/Projetos/hangar/backend && uv run pytest -q 2>&1 | tail -4'))
      .toBe('uv run pytest -q');
  });

  it('tira >/dev/null e 2>&1 do meio', () => {
    expect(rotuloDeComando('npm --prefix frontend run build >/dev/null 2>&1'))
      .toBe('npm --prefix frontend run build');
  });

  it('cd com caminho entre aspas tambem sai', () => {
    expect(rotuloDeComando('cd "/home/u/Área de trabalho" && ls')).toBe('ls');
  });

  it('comando sem encanamento fica igual', () => {
    expect(rotuloDeComando('sleep 240; echo pronto-a')).toBe('sleep 240; echo pronto-a');
  });

  it('nao come o que da SENTIDO ao comando', () => {
    // A poda é só de encanamento. Um `2>` pra ARQUIVO, um `| grep` e o `-q` continuam ali: sem
    // eles a linha diria que o comando faz outra coisa.
    expect(rotuloDeComando('pytest 2> erros.log | grep FAIL'))
      .toBe('pytest 2> erros.log | grep FAIL');
  });

  it('podar tudo devolve o cru em vez de linha vazia', () => {
    expect(rotuloDeComando('>/dev/null')).toBe('>/dev/null');
  });
});

// O plano do Codex (`update_plan`). Mesma natureza do TodoWrite: a lista INTEIRA a cada chamada,
// a última vence. Campos copiados de rollouts reais desta máquina: `plan[].step` + `status`.
describe('activity — plano do Codex', () => {
  const plano = (itens: { step: string; status: string }[]): ChatEvent =>
    ({ kind: 'tool_use', id: `p${seq++}`, tool_name: 'update_plan', tool_use_id: `c${seq}`,
       tool_input: { plan: itens } });

  it('vira lista de tarefas com os mesmos status das outras listas', () => {
    const s = run([plano([
      { step: 'Ler regras do repositório', status: 'completed' },
      { step: 'Validar app-server', status: 'in_progress' },
      { step: 'Implementar', status: 'pending' },
    ])]);
    expect(s.tasks.map((t) => [t.title, t.status])).toEqual([
      ['Ler regras do repositório', 'completed'],
      ['Validar app-server', 'in_progress'],
      ['Implementar', 'pending'],
    ]);
  });

  it('a última chamada vence, como no TodoWrite', () => {
    const s = run([
      plano([{ step: 'A', status: 'in_progress' }]),
      plano([{ step: 'A', status: 'completed' }, { step: 'B', status: 'in_progress' }]),
    ]);
    expect(s.tasks.map((t) => [t.title, t.status])).toEqual([['A', 'completed'], ['B', 'in_progress']]);
  });

  it('item sem `step` é descartado em vez de virar linha sem título', () => {
    const s = run([plano([{ step: 'A', status: 'pending' }, { status: 'pending' } as never])]);
    expect(s.tasks.map((t) => t.title)).toEqual(['A']);
  });
});

describe('subagentEnded', () => {
  it('encerra para failed, finished (fora de waiting) e flag finished; running, null ou waiting ficam vivos', () => {
    const base = { agentId: 'a1' } as SubagentRun;
    expect(subagentEnded({ ...base, state: 'failed' })).toBe(true);
    expect(subagentEnded({ ...base, state: 'failed' }, true)).toBe(true);
    expect(subagentEnded({ ...base, state: 'finished' })).toBe(true);
    expect(subagentEnded({ ...base, state: 'finished' }, false)).toBe(true);
    // Plugin antigo grava finished no aviso "is waiting on its own background work": com waiting ativo segue vivo.
    expect(subagentEnded({ ...base, state: 'finished' }, true)).toBe(false);
    // Sem identidade explícita, finished casado só pelo prompt pode ser de execução anterior.
    expect(subagentEnded({ ...base, state: 'finished' }, false, false)).toBe(false);
    expect(subagentEnded({ ...base, state: null, finished: true }, false, false)).toBe(false);
    expect(hasAgentIdentity({ id: 't1' })).toBe(false);
    expect(hasAgentIdentity({ id: 't1', agentId: 'a1' })).toBe(true);
    expect(hasAgentIdentity({ id: 't1' }, new Map([['t1', 'a1']]))).toBe(true);
    expect(subagentEnded({ ...base, state: null, finished: true })).toBe(true);
    expect(subagentEnded({ ...base, state: 'running' })).toBe(false);
    expect(subagentEnded({ ...base, state: null })).toBe(false);
    expect(subagentEnded(undefined)).toBe(false);
  });

  it('notice interrupted ou turn_aborted fecha agente de primeiro plano sem tool_result', () => {
    const folder = createActivityFolder();
    folder.push({ kind: 'tool_use', id: 'u1', tool_use_id: 'tu1', tool_name: 'Agent', tool_input: { description: 'explorar' } });
    expect(folder.snapshot().runningAgents).toBe(1);
    folder.push({ kind: 'notice', id: 'n1', text: 'interrupted' });
    expect(folder.snapshot().runningAgents).toBe(0);

    const folder2 = createActivityFolder();
    folder2.push({ kind: 'tool_use', id: 'u2', tool_use_id: 'tu2', tool_name: 'Agent', tool_input: { description: 'revisar' } });
    folder2.push({ kind: 'notice', id: 'n2', text: 'turn_aborted' });
    expect(folder2.snapshot().runningAgents).toBe(0);
  });
});
