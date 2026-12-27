import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { carregarPermitidas, escanearArquivo, escanearArvore } from '../scripts/i18nScan.mjs';

const CORE = join(import.meta.dirname, '..');
const RAIZ = join(CORE, '..', '..');
const mensagens = (lingua: string): Record<string, string> =>
  JSON.parse(readFileSync(join(RAIZ, 'messages', `${lingua}.json`), 'utf8'));

// Códigos que o servidor publica e o app do computador traduz por `problema_<código>`.
const PROBLEMAS = ['state_facts_unavailable', 'permission_observe_failed', 'interacao_indisponivel', 'limit_switch_no_room', 'limit_switch_failed',
  'limit_switch_no_target', 'terminal_out_of_memory', 'terminal_died', 'transfer_record_unreadable'];

describe('trava de string crua', () => {
  it.each(['packages/core/src', 'mobile/src', 'mobile/app'])('%s não tem texto de interface fora das mensagens', (pasta) => {
    const achados = Object.entries(escanearArvore(join(RAIZ, pasta), carregarPermitidas(CORE)))
      .map(([arquivo, strings]) => `${arquivo}: ${strings.length}\n    ${strings.slice(0, 8).join('\n    ')}`);
    expect(achados.join('\n\n')).toBe('');
  });

  // Com baseLocale = 'en', chave só no pt.json compila tipada e a tela em inglês mostra o ID dela.
  it('pt.json e en.json têm exatamente as mesmas chaves', () => {
    const en = Object.keys(mensagens('en')).sort();
    const pt = Object.keys(mensagens('pt')).sort();
    expect(pt.filter((k) => !en.includes(k)), 'chave só em pt: aparece como ID cru em inglês').toEqual([]);
    expect(en.filter((k) => !pt.includes(k)), 'chave só em en: aparece em inglês no meio do português').toEqual([]);
  });

  it('as frases dos problemas do servidor existem nas duas línguas', () => {
    for (const lingua of ['pt', 'en']) {
      const textos = mensagens(lingua);
      for (const codigo of PROBLEMAS) expect(textos[`problema_${codigo}`], `${lingua}: ${codigo}`).toBeTruthy();
    }
  });

  it('`<algo>` em comentário não vira string crua, e literal e texto de JSX viram', () => {
    const fonte = '// marcador "📎 imagem:/arquivo: <path>" + o "—" que liga. Mesma\nexport const X = 1;';
    expect(escanearArquivo('src/exemplo.ts', fonte)).toEqual([]);
    expect(escanearArquivo('src/exemplo.ts', 'const r = "Salvar alterações";')).toEqual(['Salvar alterações']);
    expect(escanearArquivo('src/X.tsx', '<Text>Salvar alterações</Text>')).toEqual(['Salvar alterações']);
  });

  it('stateLabels chama mensagem, não carrega literal', () => {
    const fonte = readFileSync(join(import.meta.dirname, 'format.ts'), 'utf8');
    const mapa = /stateLabels\s*:\s*Record<\s*State\s*,\s*string\s*>\s*=\s*\{([^}]*)\}/.exec(fonte);
    expect(mapa?.[1] ?? '').not.toMatch(/['"][^'"]{3,}['"]/);
  });
});
