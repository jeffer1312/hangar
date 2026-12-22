import { describe, expect, it } from 'vitest';
import { acumularCitados, caminhosCitadosPorNome, estadoVazio, fileLinkUrl, linkCodeReferences, parseCodePaths, parseFileLink } from './arquivosCitados';
import type { ChatEvent } from './types';

const CWD = '/home/jefferson/Projetos/hangar';
const ev = (kind: ChatEvent['kind'], extra: Partial<ChatEvent>, ts: number): ChatEvent =>
  ({ kind, id: `${kind}-${ts}`, ts, ...extra });

it('recupera o caminho pelo nome em ferramentas, resultados e mensagens sem misturar homônimos', () => {
  const nome = 'ecc-review-reminder.sh';
  const path = `/home/usuario/.codex/hooks/${nome}`;
  const eventos = [
    ev('tool_use', { tool_input: { args: [{ file: path }] } }, 1),
    ev('tool_result', { result: `arquivo: ${path}\n/tmp/${nome}\n/tmp/outro-${nome}` }, 2),
    ev('assistant_msg', { text: `Confira ${path}:12` }, 3),
  ];
  expect(caminhosCitadosPorNome(eventos, nome)).toEqual([path, `/tmp/${nome}`]);
});

describe('parseCodePaths', () => {
  it('caminho absoluto aceita qualquer extensão; pasta com ponto e versão não viram arquivo', () => {
    // O caso relatado: `.auth` fora da lista fechada não virava link nem entrava nos citados.
    expect(parseCodePaths('criei /home/u/.config/acme/servidor-smb.auth.'))
      .toEqual(['/home/u/.config/acme/servidor-smb.auth']);
    expect(parseCodePaths('veja ~/x/log.qslog e /etc/foo.service:12'))
      .toEqual(['~/x/log.qslog', '/etc/foo.service']);
    expect(parseCodePaths('fica em /home/u/.hangar, ~/.claude e /usr/lib/python3.14')).toEqual([]);
    // No relativo a lista segue fechada: prosa com barra e ponto não pode virar arquivo.
    expect(parseCodePaths('mexi em pasta/arquivo.auth')).toEqual([]);
  });

  it('absoluto e ~ casam sem pasta; relativo exige dir/; prosa e URL não casam', () => {
    expect(parseCodePaths('leia /abs/x.py e ~/.claude/x.md')).toEqual(['/abs/x.py', '~/.claude/x.md']);
    expect(parseCodePaths('mexi em backend/app/api.py e no app.main; config.py solto')).toEqual(['backend/app/api.py']);
    expect(parseCodePaths('clone https://github.com/u/repo.git e veja https://x.io/a/b.ts')).toEqual([]);
    expect(parseCodePaths('cat src/a.ts && rm b.md; docker build -f docker/Dockerfile .')).toEqual(['src/a.ts', 'docker/Dockerfile']);
    expect(parseCodePaths('lixo em node_modules/x/y.js e .git/config.txt')).toEqual([]);
  });
});

describe('acumularCitados', () => {
  it('frase de andamento cita arquivo como a resposta', () => {
    const update: ChatEvent = { kind: 'thinking', id: 't', text: 'gravei src/a.ts', progress_update: true };
    expect([...acumularCitados(estadoVazio(), [update], 0, '/repo').porCru.values()].map((c) => c.origens)).toEqual([{ citado: 1 }]);
  });
  const eventos: ChatEvent[] = [
    ev('tool_use', { tool_name: 'Read', tool_input: { file_path: `${CWD}/backend/app/api.py` } }, 10),
    ev('tool_use', { tool_name: 'Edit', tool_input: { file_path: `${CWD}/backend/app/api.py`, old_string: 'a', new_string: 'b' } }, 20),
    ev('tool_use', { tool_name: 'Bash', tool_input: { command: 'cat src/a.ts && rm b.md' } }, 30),
    ev('tool_use', { tool_name: 'shell', tool_input: { command: ['bash', '-lc', 'sed -n 1p frontend/src/x.ts'] } }, 40),
    ev('user_msg', { text: 'olha ~/.claude/x.md' }, 50),
    ev('assistant_msg', { text: 'o app.main não casa, mas backend/app/api.py sim' }, 60),
  ];

  it('conta por origem, resolve relativo/fora do cwd e ordena por recência', () => {
    const st = acumularCitados(estadoVazio(), eventos, 0, CWD);
    expect(st.desde).toBe(6);
    const api = st.porCru.get(`${CWD}/backend/app/api.py`)!;
    expect(api.origens).toEqual({ Read: 1, Edit: 1 });
    expect(api.relativo).toBe('backend/app/api.py');
    expect(api.pasta).toBe('backend/app');
    expect(api.nome).toBe('api.py');
    // a citação em prosa é outra string crua (relativa) — chave separada, origem 'citado'
    expect(st.porCru.get('backend/app/api.py')!.origens).toEqual({ citado: 1 });
    expect(st.porCru.get('src/a.ts')!.origens).toEqual({ Bash: 1 });
    expect(st.porCru.get('frontend/src/x.ts')!.origens).toEqual({ tool: 1 });
    const fora = st.porCru.get('~/.claude/x.md')!;
    expect(fora.relativo).toBeNull();
    expect(fora.pasta).toBe('~/.claude');
    expect(fora.origens).toEqual({ voce: 1 });
    expect(st.porCru.has('b.md')).toBe(false); // sem pasta = prosa, não caminho
    expect(st.lista.map((c) => c.ultimoTs)).toEqual([60, 50, 40, 30, 20]);
  });

  it('é incremental: a segunda chamada só processa o que chegou depois', () => {
    const a = acumularCitados(estadoVazio(), eventos.slice(0, 2), 0, CWD);
    expect(a.desde).toBe(2);
    const b = acumularCitados(a, eventos, a.desde, CWD);
    expect(b.desde).toBe(6);
    expect(b.porCru.get(`${CWD}/backend/app/api.py`)!.origens).toEqual({ Read: 1, Edit: 1 });
    expect(a.porCru.size).toBe(1); // o estado antigo não foi mutado
    expect(b.porCru.size).toBe(5);
  });
});

describe('linkCodeReferences / parseFileLink', () => {
  it('citação na prosa e no código vira link de arquivo; mídia, URL e bloco de código ficam', () => {
    const md = linkCodeReferences([
      'veja src/app.ts:12 e `backend/app/api.py`',
      'foto /tmp/x.png, site https://a.dev/b/c.ts e `npm run x`',
      '```',
      'src/app.ts:3',
      '```',
    ].join('\n'));
    expect(md.split('\n')).toEqual([
      'veja [src/app.ts:12](hangar-file:src%2Fapp.ts#L12) e [`backend/app/api.py`](hangar-file:backend%2Fapp%2Fapi.py)',
      'foto /tmp/x.png, site https://a.dev/b/c.ts e `npm run x`',
      '```',
      'src/app.ts:3',
      '```',
    ]);
  });

  it('csv/txt solto segue link de código; com caminho vira anexo e fica de fora', () => {
    expect(linkCodeReferences('abre `dados.csv` e `/tmp/rel.csv`'))
      .toBe('abre [`dados.csv`](hangar-file:dados.csv) e `/tmp/rel.csv`');
    expect(linkCodeReferences('veja logs/app.txt:12')).toBe('veja [logs/app.txt:12](hangar-file:logs%2Fapp.txt#L12)');
  });

  it('lê o link gerado e o caminho cru de [x](a/b.ts:4); URL de verdade não é arquivo', () => {
    expect(parseFileLink(fileLinkUrl('src/a b.ts', 7))).toEqual({ path: 'src/a b.ts', line: 7 });
    expect(parseFileLink('docs/x.md:4')).toEqual({ path: 'docs/x.md', line: 4 });
    expect(parseFileLink('file:///etc/hosts')).toEqual({ path: '/etc/hosts', line: null });
    expect(parseFileLink('https://a.dev')).toBeNull();
    expect(parseFileLink('#topo')).toBeNull();
  });
});
