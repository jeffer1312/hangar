import { AppState, Platform } from 'react-native';
import { errorClass, registrarDiag, type EventoDiag } from '@hangar/core';
import AppMemory from '../../modules/app-memory';
import { trimMemoryOnWarning } from './memoryTrim';

const WARNING_GAP_MS = 60_000;
// Hora de parede: o relógio do `appStart` para com o aparelho dormindo, e aqui conta o dia inteiro com o app aberto.
const launched = Date.now();
let closed = 0;
let failed = false;
let warnedAt = 0;

export function countClosedChat(): void { closed += 1; }

type MemoryFields = Pick<EventoDiag, 'app_mem' | 'mem_free' | 'uptime_min' | 'chats_closed' | 'detalhe'>;

/** O retrato da memória agora. Binário sem o módulo nativo manda só o tempo aberto e as conversas fechadas. */
export async function memoryFields(): Promise<MemoryFields> {
  const uptime = Math.round((Date.now() - launched) / 60_000);
  const base = { uptime_min: uptime, chats_closed: closed, detalhe: `up=${uptime}min chats=${closed}` };
  if (!AppMemory) return base;
  try {
    const { used, swap, native, java, deviceFree, appLeft, total } = await AppMemory.read();
    return {
      ...base, app_mem: used, mem_free: deviceFree !== undefined && total > 0 ? Math.round((deviceFree / total) * 100) : undefined,
      detalhe: `mem=${used} ${deviceFree === undefined ? `left=${appLeft}` : `swap=${swap} native=${native} java=${java} free=${deviceFree}`} total=${total} ${base.detalhe}`,
    };
  } catch (error) {
    // Uma vez por abertura: a leitura se repete a cada volta para a lista.
    if (!failed) registrarDiag({ evento: 'app.memory_failed', nivel: 'erro', codigo: 'app_memory_failed', classe: errorClass(error) });
    failed = true;
    return base;
  }
}

/** Uma linha de memória no diário: no compasso do tempo de tela ou quando o sistema avisa que falta. */
export async function recordMemory(reason: 'visible' | 'warning'): Promise<void> {
  const fields = await memoryFields();
  if (fields.app_mem !== undefined) registrarDiag({ evento: 'app.memory', nivel: reason === 'warning' ? 'aviso' : 'ok', motivo: reason, ...fields });
}

export function watchMemoryWarnings(): void {
  const warned = () => {
    // O sistema repete o aviso enquanto falta memória.
    if (Date.now() - warnedAt < WARNING_GAP_MS) return;
    warnedAt = Date.now();
    void trimMemoryOnWarning();
    void recordMemory('warning');
  };
  // O React Native só emite o `memoryWarning` no iPhone; no Android quem avisa é o módulo.
  if (Platform.OS === 'android') AppMemory?.addListener('warning', warned);
  else AppState.addEventListener('memoryWarning', warned);
}
