import { describe, expect, it } from 'vitest';
import type { ChatEvent } from './types';
import { discardsHeld, fillCut, hasSeam, holdsQueue, mergeHistoryWithLiveRetiring, prependOlder, prependPage, queuedMessages, waitsInQueue } from './history';

const ev = (id: string): ChatEvent => ({ kind: 'user_msg', id, text: id });
const ids = (evs: ChatEvent[] | null) => (evs ?? []).map((e) => e.id);

it('entrega sem prova segura a fila; com texto no campo o Descartar some', () => {
  const sent = { ...ev('queued-a'), queued_delivered: true };
  expect([holdsQueue(sent, 'terminal_input_delivery_unproved'), discardsHeld(sent, 'terminal_input_delivery_unproved')]).toEqual([true, true]);
  expect([holdsQueue(sent, 'terminal_input_delivery_composer_busy'), discardsHeld(sent, 'terminal_input_delivery_composer_busy')]).toEqual([true, false]);
  expect(holdsQueue({ ...sent, queued_consumed: true }, 'terminal_input_delivery_unproved'), 'já consumida').toBe(false);
  expect(holdsQueue({ ...sent, queued_confirmed: true }, 'terminal_input_delivery_unproved'), 'já confirmada').toBe(false);
  expect(holdsQueue({ ...sent, desistiu: true }, 'terminal_input_delivery_unproved')).toBe(false);
  expect(holdsQueue(ev('queued-b'), 'terminal_input_delivery_unproved'), 'ainda não entregue').toBe(false);
  expect(holdsQueue(sent, null)).toBe(false);
});

it('Codex conta só mensagens ainda não encaminhadas, preservando Kimi e o legado', () => {
  const events: ChatEvent[] = [ev('queued-legado'), { ...ev('queued-enviada'), queued_delivered: true },
    { ...ev('queued-pendente'), queued_delivered: false }, { ...ev('queued-perdida'), desistiu: true },
    ev('real'), { ...ev('queued-task'), kind: 'tool_result' }];
  expect(ids(queuedMessages(events, 'codex'))).toEqual(['queued-legado', 'queued-pendente']);
  expect(ids(queuedMessages(events, 'kimi'))).toEqual(['queued-legado', 'queued-enviada', 'queued-pendente']);
  expect(ids(queuedMessages(events, 'claude', true))).toEqual(['queued-legado', 'queued-pendente']);
  expect(events).toHaveLength(6);
});

it('sem terminal, a bolha já entregue ao processo não espera na fila; com terminal ainda espera o turno', () => {
  const entregue: ChatEvent = { ...ev('queued-x'), queued_delivered: true };
  expect(waitsInQueue(entregue, 'claude', true)).toBe(false);
  expect(waitsInQueue(entregue, 'codex')).toBe(false);
  expect(waitsInQueue(entregue, 'opencode')).toBe(false);
  expect(waitsInQueue(entregue, 'claude')).toBe(true);
  expect(waitsInQueue({ ...ev('queued-y'), queued_delivered: false }, 'claude', true)).toBe(true);
  expect(waitsInQueue(ev('real'), 'claude')).toBe(false);
});

describe('evento cortado', () => {
  const whole: ChatEvent = { id: 'r', kind: 'tool_result', tool_use_id: 't', result: 'saída' };
  const cut: ChatEvent = { id: 'r', kind: 'tool_result', tool_use_id: 't', result: null, lite: { result_lines: 1 } };
  const merge = (history: ChatEvent[], current: ChatEvent[], dropStaleQueued: boolean) =>
    mergeHistoryWithLiveRetiring(history, current, { cachedEvents: new Set(current), dropStaleQueued }).events;

  it('nunca toma o lugar do inteiro que já está na tela, e o inteiro toma o dele', () => {
    const other = { ...cut, id: 'x', tool_use_id: 'y' };
    for (const stale of [true, false]) {
      const kept = merge([ev('a'), cut, { ...other }], [ev('a'), whole, other], stale);
      expect(kept[1]).toBe(whole);
      expect(kept[2], 'o que não mudou é o mesmo objeto').toBe(other);
      expect(merge([ev('a'), whole], [ev('a'), cut], stale)[1]).toBe(whole);
    }
  });

  it('a troca só mexe no que veio cortado, e sem troca a lista é a mesma', () => {
    const events = [ev('a'), cut];
    expect(fillCut(events, [{ ...ev('a'), text: 'outro' }, whole])).toEqual([events[0], whole]);
    expect(fillCut(events, [{ ...cut }])).toBe(events);
    expect(fillCut(events, [])).toBe(events);
  });
});

describe('prependPage', () => {
  it('põe a página antes da tela e ignora o que a tela já tem', () => {
    const cur = ['c', 'd'].map(ev);
    expect(ids(prependPage(['a', 'b'].map(ev), cur))).toEqual(['a', 'b', 'c', 'd']);
    expect(ids(prependPage(['b', 'c'].map(ev), cur))).toEqual(['b', 'c', 'd']);
    expect(prependPage([], cur)).toBe(cur);
    expect(prependPage(['c'].map(ev), cur)).toBe(cur);
  });
});

describe('prependOlder', () => {
  it('traz so o que e mais antigo que a cauda em tela', () => {
    const full = ['a', 'b', 'c', 'd'].map(ev);
    const cur = ['c', 'd'].map(ev);
    expect(ids(prependOlder(full, cur))).toEqual(['a', 'b', 'c', 'd']);
  });

  it('nao sobrescreve o que chegou pelo SSE no meio-tempo', () => {
    const full = ['a', 'b'].map(ev);          // foto tirada antes do SSE entregar 'c'
    const cur = [ev('b'), ev('c')];
    const out = prependOlder(full, cur)!;
    expect(ids(out)).toEqual(['a', 'b', 'c']);
    expect(out[1]).toBe(cur[0]);               // objeto da tela preservado, nao o do backend
  });

  it('nao ressuscita evento removido a mao (dedup queued-)', () => {
    const full = ['a', 'b', 'c'].map(ev);
    const cur = ['a', 'c'].map(ev);            // 'b' foi removido pelo dedup do Chat
    expect(prependOlder(full, cur)).toBeNull(); // ja temos desde o comeco -> nada a fazer
    expect(ids(prependOlder(['z', ...['a', 'b', 'c']].map(ev), cur))).toEqual(['z', 'a', 'c']);
  });

  it('devolve null sem ponto de costura (transcript trocado) e com cauda vazia devolve o full', () => {
    expect(prependOlder(['x', 'y'].map(ev), ['a'].map(ev))).toBeNull();
    expect(ids(prependOlder(['x'].map(ev), []))).toEqual(['x']);
    expect(prependOlder([], [])).toBeNull();
  });
});

describe('hasSeam', () => {
  // Separa os DOIS nulls do prependOlder: só o sem-costura vira aviso na tela.
  it('so acusa quando nao ha id em comum (transcript trocado)', () => {
    const cur = ['c', 'd'].map(ev);
    expect(hasSeam(['a', 'b', 'c', 'd'].map(ev), cur)).toBe(true);   // da pra costurar
    expect(hasSeam(['c', 'd'].map(ev), cur)).toBe(true);             // ja temos desde o comeco
    expect(hasSeam(['x', 'y'].map(ev), cur)).toBe(false);            // outro transcript
    expect(hasSeam([], cur)).toBe(true);                             // nada veio: nao e buraco
    expect(hasSeam(['a'].map(ev), [])).toBe(true);                   // tela vazia: prependOlder resolve
  });
});

describe('mergeHistoryWithLiveRetiring: costura', () => {
  const merge = (...args: Parameters<typeof mergeHistoryWithLiveRetiring>) => mergeHistoryWithLiveRetiring(...args).events;
  it('insere mensagens faltantes entre o cache e o SSE', () => {
    expect(ids(merge(['a', 'b', 'c'].map(ev), ['a', 'c', 'd'].map(ev))))
      .toEqual(['a', 'b', 'c', 'd']);
    expect(ids(merge(['a', 'b'].map(ev), ['a', 'c'].map(ev))))
      .toEqual(['a', 'b', 'c']);
  });

  it('mantém o histórico antigo antes da cauda REST quando só o fim é comum', () => {
    expect(ids(merge(['b', 'c'].map(ev), ['a', 'c'].map(ev))))
      .toEqual(['a', 'b', 'c']);
    expect(ids(merge(['c', 'd'].map(ev), ['a', 'b', 'd'].map(ev))))
      .toEqual(['a', 'b', 'c', 'd']);
  });

  it('eco recebido durante a carga fica depois do prefixo histórico', () => {
    expect(ids(merge(['a', 'b', 'c'].map(ev), ['queued-q', 'c'].map(ev), {
      cachedEvents: new Set(),
    }))).toEqual(['a', 'b', 'queued-q', 'c']);
  });

  it('retira ecos confirmados tanto do cache quanto do REST', () => {
    const removedIds = new Set(['queued-q']);
    expect(ids(merge(['a', 'queued-q', 'b'].map(ev), ['a', 'queued-q', 'c'].map(ev), { removedIds })))
      .toEqual(['a', 'b', 'c']);
  });

  it('retira eco confirmado do cache preservando a mensagem real', () => {
    const q = { ...ev('queued-q'), text: 'pode continuar agr' };
    const real = { ...ev('real'), text: q.text };
    const removedIds = new Set([q.id]);
    expect(ids(merge([ev('a'), real, ev('b')], [ev('a'), q], { removedIds })))
      .toEqual(['a', 'real', 'b']);
  });

  it('uma mensagem real não apaga duas entradas iguais da fila', () => {
    const q = { ...ev('queued-q'), text: 'ok' };
    const other = { ...q, id: 'queued-other' };
    const real = { ...ev('real'), text: 'ok' };
    expect(ids(merge([ev('a'), real], [ev('a'), q, other], { removedIds: new Set([q.id]) })))
      .toEqual(['a', 'real', 'queued-other']);
  });

  it('insere o prefixo antigo antes da cauda viva', () => {
    expect(ids(merge(['a', 'b', 'c'].map(ev), ['c'].map(ev))))
      .toEqual(['a', 'b', 'c']);
  });

  it('acrescenta o sufixo novo que veio no REST', () => {
    expect(ids(merge(['a', 'b', 'c'].map(ev), ['a', 'b'].map(ev))))
      .toEqual(['a', 'b', 'c']);
  });

  it('sem ponto comum descarta cache de outro transcript por padrão', () => {
    expect(ids(merge(['novo'].map(ev), ['antigo'].map(ev))))
      .toEqual(['novo']);
  });

  it('preserva a posição de fila já visível', () => {
    expect(ids(merge(['a', 'b'].map(ev), ['a', 'queued-q', 'b'].map(ev))))
      .toEqual(['a', 'queued-q', 'b']);
  });

  it('não ressuscita fila removida enquanto o REST estava em voo', () => {
    expect(ids(merge(
      ['a', 'queued-q'].map(ev), ['a'].map(ev), { removedIds: new Set(['queued-q']) },
    ))).toEqual(['a']);
  });

  it('descarta só o cache incompatível e preserva evento que chegou durante o REST', () => {
    const cached = ev('antigo');
    const live = ev('queued-atual');
    expect(ids(merge(
      ['novo'].map(ev), [cached, live], { cachedEvents: new Set([cached]) },
    ))).toEqual(['novo', 'queued-atual']);
  });
});
describe('mergeHistoryWithLiveRetiring: real que chega pelo /history', () => {
  const user = (id: string, text: string, ts?: number, queued_ts?: number, queued_delivered?: boolean) =>
    ({ kind: 'user_msg', id, text, ts, queued_ts, queued_delivered }) as ChatEvent;
  it('aposenta só a bolha da fila dona do texto', () => {
    const current = [user('a', 'oi'), user('queued-1', 'ok', undefined, 100), user('queued-2', 'ok', undefined, 101)];
    const r = mergeHistoryWithLiveRetiring([user('a', 'oi'), user('r1', 'ok', 102)], current);
    expect(r.events.filter((e) => e.id.startsWith('queued-')).map((e) => e.id)).toEqual(['queued-2']);
    expect(r.retired).toEqual(['queued-1']);
  });
  it('real mais antiga que a bolha não a aposenta', () => {
    // Com o evento `a` em comum: sem costura a cauda REST manda e a fila sai por outro motivo.
    const r = mergeHistoryWithLiveRetiring([user('a', 'oi'), user('r0', 'ok', 50)], [user('a', 'oi'), user('queued-1', 'ok', undefined, 100)]);
    expect(r.events.map((e) => e.id)).toContain('queued-1');
    expect(r.retired).toEqual([]);
  });
  it('aceita o carimbo inteiro do transcript (Antigravity) logo antes do queued_ts fracionário', () => {
    const r = mergeHistoryWithLiveRetiring(
      [user('a', 'oi'), user('r1', 'ok', 100)],
      [user('a', 'oi'), user('queued-1', 'ok', undefined, 100.7, true)],
    );
    expect(r.events.map((e) => e.id)).toEqual(['a', 'r1']);
    expect(r.retired).toEqual(['queued-1']);

    // A entrada ainda não entregue não tem eco: a real de antes dela é outra mensagem.
    const undelivered = mergeHistoryWithLiveRetiring(
      [user('a', 'oi'), user('r1', 'ok', 100)],
      [user('a', 'oi'), user('queued-1', 'ok', undefined, 101.5, false)],
    );
    expect(undelivered.events.map((e) => e.id)).toContain('queued-1');
    expect(undelivered.retired).toEqual([]);

    // Carimbo com fração, ou inteiro a mais de 1 s, é de outra mensagem.
    for (const ts of [100.25, 100]) {
      const earlier = mergeHistoryWithLiveRetiring(
        [user('a', 'oi'), user('r1', 'ok', ts)],
        [user('a', 'oi'), user('queued-1', 'ok', undefined, 101.5, true)],
      );
      expect(earlier.events.map((e) => e.id)).toContain('queued-1');
      expect(earlier.retired).toEqual([]);
    }

    // Fora da folga continua sem aposentar.
    const tooOld = mergeHistoryWithLiveRetiring(
      [user('a', 'oi'), user('r0', 'ok', 97)],
      [user('a', 'oi'), user('queued-1', 'ok', undefined, 100.7, true)],
    );
    expect(tooOld.events.map((e) => e.id)).toContain('queued-1');
    expect(tooOld.retired).toEqual([]);
  });
  it.each([{ current: [] }, { current: [{ id: 'live', kind: 'assistant_msg', text: 'Ao vivo' } as ChatEvent] }])(
    'conserva filas que só vieram no REST: $current', ({ current }) => {
      const history = [user('real', 'Vamos fazer hoje agora'), user('queued-specific', 'Vamos fazer hoje')];
      const r = mergeHistoryWithLiveRetiring(history, current, { cachedEvents: new Set(), retireQueuedFromCurrent: true });
      expect(r.events).toEqual([...history, ...current]);
      expect(r.retired).toEqual([]);
    },
  );
  it('reconcilia só as filas atuais sem consumir uma fila nova do REST', () => {
    const common = user('common', 'comum');
    const current = [common, user('queued-x', 'ok'), user('queued-y', 'ok')];
    const r = mergeHistoryWithLiveRetiring([common, user('real', 'ok'), user('queued-new', 'ok')], current,
      { retireQueuedFromCurrent: true });
    expect(r.events.map((e) => e.id)).toEqual(['common', 'real', 'queued-new', 'queued-y']);
    expect(r.retired).toEqual(['queued-x']);
  });
});

describe('mergeHistoryWithLiveRetiring: fila que mudou com a tela fora (dropStaleQueued)', () => {
  const said = (id: string) => ({ kind: 'assistant_msg', id, text: id }) as ChatEvent;
  it('tira a bolha que estava na tela e o servidor não devolve mais, e põe o que faltou no meio', () => {
    const current = [ev('a'), ev('queued-velha'), said('b')];
    const r = mergeHistoryWithLiveRetiring([ev('a'), said('m'), said('b')], current, { cachedEvents: new Set(current), dropStaleQueued: true });
    expect(ids(r.events)).toEqual(['a', 'm', 'b']);
    expect(r.retired, 'sem aposentar: se ainda estiver na fila, o SSE a traz de volta').toEqual([]);
  });
  it('a bolha que chegou ao vivo durante a leitura fica', () => {
    const before = [ev('a')];
    const r = mergeHistoryWithLiveRetiring([ev('a')], [...before, ev('queued-nova')], { cachedEvents: new Set(before), dropStaleQueued: true });
    expect(ids(r.events)).toEqual(['a', 'queued-nova']);
    expect(r.retired).toEqual([]);
  });
  it('antes da costura a bolha fica: a cauda do servidor não cobre ali', () => {
    const current = [ev('queued-antiga'), ev('a')];
    const r = mergeHistoryWithLiveRetiring([ev('a')], current, { cachedEvents: new Set(current), dropStaleQueued: true });
    expect(ids(r.events)).toEqual(['queued-antiga', 'a']);
  });
  it('evento que o servidor devolve diferente vem com o texto dele, salvo o que chegou ao vivo durante a leitura', () => {
    const current = [ev('a'), { ...ev('b'), text: 'aviso\nb' }];
    const merge = (cached: ChatEvent[]) =>
      mergeHistoryWithLiveRetiring([ev('a'), ev('b')], current, { cachedEvents: new Set(cached), dropStaleQueued: true }).events;
    expect(merge(current).map((e) => e.text)).toEqual(['a', 'b']);
    expect(merge(current)[0]).toBe(current[0]);
    expect(merge([current[0]])[1]).toBe(current[1]);
  });
  it('a bolha devolvida vem com os campos do servidor; sem mudança, fica a da tela', () => {
    const waiting = { ...ev('queued-q'), queued_delivered: false };
    const current = [ev('a'), waiting];
    const givenUp = { ...waiting, desistiu: true };
    expect(mergeHistoryWithLiveRetiring([ev('a'), givenUp], current, { cachedEvents: new Set(current), dropStaleQueued: true }).events[1]).toBe(givenUp);
    expect(mergeHistoryWithLiveRetiring([ev('a'), { ...waiting }], current, { cachedEvents: new Set(current), dropStaleQueued: true }).events[1]).toBe(waiting);
    // A que saiu da tela pode ser a dona da real de mesmo texto: a irmã da cauda fica até a confirmação do servidor.
    const real = { ...ev('r'), text: 'ok' };
    const delivered = [ev('a'), { ...ev('queued-1'), text: 'ok', queued_delivered: true }, { ...ev('queued-2'), text: 'ok' }];
    const owned = mergeHistoryWithLiveRetiring([ev('a'), delivered[2], real], delivered, { cachedEvents: new Set(delivered), dropStaleQueued: true, retireQueuedFromCurrent: true });
    expect(ids(owned.events)).toEqual(['a', 'queued-2', 'r']);
    expect(owned.retired).toEqual([]);
    // Nem a marca de entregue da irmã prova a dona sem horário: ela fica, sem adivinhação.
    const discarded = [ev('a'), { ...ev('queued-1'), text: 'ok' }, { ...ev('queued-2'), text: 'ok', queued_delivered: true }];
    const sister = mergeHistoryWithLiveRetiring([ev('a'), discarded[2], real], discarded, { cachedEvents: new Set(discarded), dropStaleQueued: true, retireQueuedFromCurrent: true });
    expect(ids(sister.events)).toEqual(['a', 'queued-2', 'r']);
    expect(sister.retired).toEqual([]);
    // A de antes da costura fica na tela e é aposentada pela real dela, sem mensagem em dobro.
    const before = [{ ...ev('queued-x'), text: 'ok', queued_delivered: true }, ev('a')];
    const own = mergeHistoryWithLiveRetiring([ev('a'), real], before, { cachedEvents: new Set(before), dropStaleQueued: true, retireQueuedFromCurrent: true });
    expect(ids(own.events)).toEqual(['a', 'r']);
    expect(own.retired).toEqual(['queued-x']);
    // A que chegou ao vivo durante a leitura é mais nova que a cauda: fica a da tela.
    expect(mergeHistoryWithLiveRetiring([ev('a'), givenUp], current, { cachedEvents: new Set([current[0]]), dropStaleQueued: true }).events[1]).toBe(waiting);
  });
});
