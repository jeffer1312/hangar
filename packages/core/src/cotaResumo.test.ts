import { describe, it, expect, beforeEach } from 'vitest';
import { accountUsedPct, accountWeekPct, contaComFolga, cotaDaConta, cotaDoModeloAgy, motivoCotaAntiga, resumoCota, type CotaContaResumo } from './cotaResumo';
import { overwriteGetLocale } from './paraglide/runtime';
import * as m from './paraglide/messages';

describe('cota antiga com a falha nova', () => {
  beforeEach(() => overwriteGetLocale(() => 'pt'));
  const lida = (motivo: string | null): CotaContaResumo =>
    ({ id: 'chave:a', estado: 'lida', janelas: [{ rotulo: '5h', pct: 40 }], motivo });
  const aviso = (causa: string) => m.cota_nao_atualizou({ causa });
  it('diz por que os números não atualizaram', () => {
    expect(motivoCotaAntiga(lida('sem-resposta'))).toBe(aviso(m.cota_causa_sem_resposta()));
    expect(motivoCotaAntiga(lida('http-429'))).toBe(aviso(m.cota_causa_limite()));
    expect(motivoCotaAntiga(lida('http-401'))).toBe(aviso(m.cota_causa_recusou()));
    expect(motivoCotaAntiga(lida('http-403'))).toBe(aviso(m.cota_causa_recusou()));
    expect(motivoCotaAntiga(lida('http-502'))).toBe(aviso(m.cota_causa_http({ status: '502' })));
    // 2xx com corpo que não serve não é erro da fonte: é formato.
    expect(motivoCotaAntiga(lida('http-200'))).toBe(aviso(m.cota_causa_formato()));
    expect(motivoCotaAntiga(lida('formato-desconhecido'))).toBe(aviso(m.cota_causa_formato()));
    expect(motivoCotaAntiga(lida('painel-sem-numeros'))).toBe(aviso(m.cota_causa_formato()));
    expect(motivoCotaAntiga(lida('erro-leitor'))).toBe(aviso(m.cota_causa_formato()));
    expect(motivoCotaAntiga(lida('resposta-grande'))).toBe(aviso(m.cota_causa_grande()));
    expect(motivoCotaAntiga(lida('credencial-invalida'))).toBe(aviso(m.cota_causa_credencial()));
    expect(motivoCotaAntiga(lida('credencial-ilegivel'))).toBe(aviso(m.cota_causa_credencial()));
    expect(motivoCotaAntiga(lida('causa-nova'))).toBe(aviso(m.cota_causa_outra()));
  });
  it('sem falha nova, ou fora da leitura boa, não há aviso', () => {
    expect(motivoCotaAntiga(lida(null))).toBeNull();
    // Conta ocupada (login, renovação, redefinição em curso) não é leitura que falhou.
    expect(motivoCotaAntiga(lida('sessao-viva'))).toBeNull();
    // A web manda a cota da linha sem `id`.
    expect(motivoCotaAntiga({ estado: 'lida', motivo: 'sem-resposta' })).toBe(aviso(m.cota_causa_sem_resposta()));
    expect(motivoCotaAntiga({ ...lida('sem-resposta'), estado: 'indisponivel' })).toBeNull();
    expect(motivoCotaAntiga(undefined)).toBeNull();
  });
});

describe('contaComFolga', () => {
  const cota = (path: string, janelas: CotaContaResumo['janelas'], estado: CotaContaResumo['estado'] = 'lida'): CotaContaResumo =>
    ({ id: `claude:${path}`, estado, janelas });
  const cheia = [{ rotulo: '5h', pct: 100, reset_ts: 9_999_999_999 }];
  const usada = (path: string, pct: number) => cota(path, [{ rotulo: '7d', pct }]);
  const contas = (...paths: string[]) => paths.map((path) => ({ path }));
  it('a 95% ou mais vai para a de mais folga, contando todas as janelas; sem leitura não entra', () => {
    const cotas = [cota('/a', cheia), cota('/b', [{ rotulo: '5h', pct: 70 }, { rotulo: '7d', pct: 80 }]),
      cota('/c', [{ rotulo: '5h', pct: 20 }, { rotulo: '7d opus', pct: 40, por_modelo: true }])];
    expect(contaComFolga('/a', [{ path: '/a', active: true }, { path: '/b' }, { path: '/c' }, { path: '/d' }], cotas)).toBe('/c');
    expect(contaComFolga('/a', contas('/a', '/b'), [usada('/a', 97), usada('/b', 40)])).toBe('/b');
    // Janela por modelo conta, como no servidor.
    expect(contaComFolga('/a', contas('/a', '/c'), [cota('/a', [{ rotulo: '7d opus', pct: 100, por_modelo: true }]), usada('/c', 20)])).toBe('/c');
    // A última leitura guardada de conta expirada conta, como no servidor.
    expect(contaComFolga('/a', contas('/a', '/b'), [cota('/a', cheia, 'expirada'), usada('/b', 10)])).toBe('/b');
    // Mas não serve de destino.
    expect(contaComFolga('/a', contas('/a', '/b'), [usada('/a', 97), cota('/b', [{ rotulo: '7d', pct: 10 }], 'expirada')])).toBeNull();
  });
  it('a Pro só vence sem outra abaixo de 95%, como no servidor', () => {
    const pro = { ...cota('/p', [{ rotulo: '5h', pct: 0 }, { rotulo: '7d', pct: 10 }]), plano: 'pro' };
    expect(contaComFolga('/a', contas('/a', '/p', '/b'), [cota('/a', cheia), pro, usada('/b', 80)])).toBe('/b');
    expect(contaComFolga('/a', contas('/a', '/p', '/b'), [cota('/a', cheia), pro, usada('/b', 96)])).toBe('/p');
  });
  it('a ordem do dono vence folga e plano, menos na conta a 95% ou mais', () => {
    const [b, c] = [{ ...usada('/b', 80), pin: 1 }, usada('/c', 10)];
    expect(contaComFolga('/a', contas('/a', '/c', '/b'), [cota('/a', cheia), c, b])).toBe('/b');
    expect(contaComFolga('/a', contas('/a', '/c', '/b'), [cota('/a', cheia), { ...c, pin: 2 }, b])).toBe('/b');
    expect(contaComFolga('/a', contas('/a', '/c', '/b'), [cota('/a', cheia), c, { ...usada('/b', 96), pin: 1 }])).toBe('/c');
    expect(contaComFolga('/a', contas('/a', '/b', '/c'), [usada('/a', 99.5), { ...usada('/b', 98), pin: 1 }, usada('/c', 96)])).toBe('/c');
  });
  it('todas a 95% ou mais: a de mais folga, se tiver mais que a atual', () => {
    expect(contaComFolga('/a', contas('/a', '/b', '/c'), [usada('/a', 99), usada('/b', 98), usada('/c', 96)])).toBe('/c');
  });
  it('fica onde está: abaixo de 95%, nenhuma melhor ou sem conta', () => {
    expect(contaComFolga('/a', contas('/a', '/c'), [usada('/a', 94), usada('/c', 10)])).toBeNull();
    expect(contaComFolga('/a', contas('/a', '/b', '/c'), [usada('/a', 96), usada('/b', 100), cota('/c', cheia)])).toBeNull();
    expect(contaComFolga('/a', contas('/a', '/b'), [cota('/a', cheia), cota('/b', cheia)])).toBeNull();
    expect(contaComFolga(null, contas('/a', '/c'), [cota('/a', cheia), usada('/c', 20)])).toBeNull();
    // Janela que já virou não conta: os 100% guardados são de antes do reset.
    expect(contaComFolga('/a', contas('/a', '/c'), [cota('/a', [{ rotulo: '5h', pct: 100, reset_ts: 500 }]), usada('/c', 20)], 1000)).toBeNull();
  });
  it('empate fica com a ativa, em qualquer ordem', () => {
    const cotas = [cota('/a', cheia), cota('/c', [{ rotulo: '5h', pct: 20 }]), cota('/e', [{ rotulo: '5h', pct: 20 }])];
    expect(contaComFolga('/a', [{ path: '/a' }, { path: '/c', active: true }, { path: '/e' }], cotas)).toBe('/c');
    expect(contaComFolga('/a', [{ path: '/a' }, { path: '/e' }, { path: '/c', active: true }], cotas)).toBe('/c');
  });
  it('a desligada da troca automática não é destino; janela de um modelo não tira o destino', () => {
    expect(contaComFolga('/a', contas('/a', '/b', '/c'), [usada('/a', 97), { ...usada('/b', 10), limit_switch_off: true }, usada('/c', 50)])).toBe('/c');
    expect(contaComFolga('/a', contas('/a', '/b'), [usada('/a', 97), cota('/b', [{ rotulo: '7d', pct: 40 }, { rotulo: '7d opus', pct: 100, por_modelo: true }])])).toBe('/b');
  });
  it('entre as de destino, vence a de mais folga por hora até o reset semanal', () => {
    const semana = (path: string, pct: number, horas: number) => cota(path, [{ rotulo: '7d', pct, reset_ts: horas * 3600 }]);
    expect(contaComFolga('/a', contas('/a', '/b', '/c'), [usada('/a', 97), semana('/b', 40, 72), semana('/c', 70, 9)], 0)).toBe('/c');
  });
});

const lida: CotaContaResumo = {
  id: 'claude:/home/x/.claude',
  estado: 'lida',
  janelas: [{ rotulo: '5h', pct: 42.4 }, { rotulo: '7d', pct: 17.6 }, { rotulo: 'Fable', pct: 100, por_modelo: true }],
};

describe('cotaDaConta', () => {
  it('casa pelo config dir com o prefixo claude:', () => {
    expect(cotaDaConta([lida], '/home/x/.claude')).toBe(lida);
    expect(cotaDaConta([lida], '/home/x/.claude-b')).toBeUndefined();
  });
});

describe('resumoCota', () => {
  it('uma janela por trecho, arredondada', () => {
    expect(resumoCota(lida)).toBe('5h 42% · 7d 18% · Fable 100%');
  });
  it('com a hora, só a semana leva os dias até a renovação', () => {
    const summary = (reset_ts: number | null) => resumoCota({ ...lida, janelas: [
      { rotulo: '5h', pct: 3, reset_ts: 9000 }, { rotulo: '7d', pct: 2, reset_ts }] }, 1000);
    const week = (when: string) => `5h 3% · 7d 2%, ${m.ctx_renova_em({ tempo: when })}`;
    expect(summary(1000 + 5.5 * 86400)).toBe(week(m.native_accounts_summary_days({ n: 5 })));
    expect(summary(1000 + 86400)).toBe(week(m.native_accounts_reset_one_day()));
    expect(summary(1000 + 3600)).toBe(week(m.native_accounts_reset_less_day()));
    expect(summary(900)).toBe('5h 3% · 7d 2%');
    expect(summary(null)).toBe('5h 3% · 7d 2%');
  });
  it('vazio sem leitura, sem conta ou sem janela', () => {
    expect(resumoCota(undefined)).toBe('');
    expect(resumoCota({ ...lida, estado: 'expirada' })).toBe('');
    expect(resumoCota({ ...lida, janelas: [] })).toBe('');
    expect(resumoCota({ ...lida, janelas: [{ rotulo: '5h', pct: NaN }] })).toBe('');
  });
});

describe('cotaDoModeloAgy', () => {
  const cota = { janelas: [{ rotulo: '7d', pct: 3 }, { rotulo: '5h', pct: 4 },
    { rotulo: 'Claude/GPT 7d', pct: 50, por_modelo: true }, { rotulo: 'Claude/GPT 5h', pct: 60, por_modelo: true }] };
  it('mostra o grupo do Gemini para modelo Gemini e o outro para Claude ou GPT', () => {
    expect(cotaDoModeloAgy(cota, 'gemini-4-neon-high').janelas.map((j) => [j.rotulo, j.pct])).toEqual([['7d', 3], ['5h', 4]]);
    expect(cotaDoModeloAgy(cota, 'claude-opus-5-5').janelas.map((j) => [j.rotulo, j.pct, j.por_modelo])).toEqual([['7d', 50, false], ['5h', 60, false]]);
    expect(cotaDoModeloAgy(cota, 'gpt-oss-120b').janelas).toHaveLength(2);
  });
});

describe('% usado da conta', () => {
  const agora = 1_000_000;
  it('é a janela geral mais cheia; a que já virou conta 0 e a de um modelo fica de fora', () => {
    const cota = { id: 'claude:/a', estado: 'lida', janelas: [
      { rotulo: '5h', pct: 80, reset_ts: agora - 1 }, { rotulo: '7d', pct: 35, reset_ts: agora + 3600 },
      { rotulo: 'Opus 7d', pct: 99, por_modelo: true },
    ] };
    expect(accountUsedPct(cota, agora)).toBe(35);
    expect(accountUsedPct({ ...cota, janelas: [cota.janelas[0]] }, agora)).toBe(0);
  });
  it('a semana que já renovou vale 0, e a de um modelo só não é a da conta', () => {
    const week = (reset_ts: number): CotaContaResumo => ({ id: 'claude:/a', estado: 'lida', janelas: [{ rotulo: '5h', pct: 90 }, { rotulo: '7d', pct: 97, reset_ts }] });
    expect(accountWeekPct(week(agora + 60), agora)).toBe(97);
    expect(accountWeekPct(week(agora - 60), agora)).toBe(0);
    expect(accountWeekPct({ id: 'claude:/a', estado: 'lida', janelas: [{ rotulo: '7d', pct: 50, por_modelo: true }] }, agora)).toBeNull();
  });
  it('sem janela geral ou sem leitura é null', () => {
    expect(accountUsedPct(undefined, agora)).toBeNull();
    expect(accountUsedPct({ id: 'claude:/a', estado: 'lida', janelas: [{ rotulo: 'Opus 7d', pct: 50, por_modelo: true }] }, agora)).toBeNull();
  });
});
