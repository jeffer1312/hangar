import { describe, expect, it } from 'vitest';
import { fileLinkUrl, linkCodeReferences, parseCodePaths, parseFileLink } from './arquivosCitados';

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
