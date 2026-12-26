import { create } from 'zustand';
import { ROW_OPTIONS, type RowOption } from '@hangar/core';
import { setKeptSummaryCurrentTool } from '../features/sessions/keptSummary';
import { prefs } from './prefs';

export type RowOptions = Record<RowOption, boolean>;

// Uma chave por opção, como o `row-layout.json` do nativo: opção nova nasce no padrão sem migrar nada.
const key = (option: RowOption) => `lista.rowOption.${option}`;

// Sem o fundo, a sessão que espera se perde na lista longa. Quem a desligou continua sem ela.
const ON_BY_DEFAULT: readonly RowOption[] = ['row_ask_fill'];

const allOptions = (on: boolean) => Object.fromEntries(ROW_OPTIONS.map((o) => [o, on])) as RowOptions;

function read(): RowOptions {
  const out = allOptions(false);
  for (const option of ON_BY_DEFAULT) out[option] = true;
  for (const option of ROW_OPTIONS) {
    try { out[option] = prefs.getBoolean(key(option)) ?? out[option]; } catch { /* sem armazenamento: vale o padrão */ }
  }
  return out;
}

function save(option: RowOption, on: boolean) {
  try { prefs.set(key(option), on); } catch { /* sem armazenamento: vale até fechar o app */ }
}

interface RowOptionsState {
  options: RowOptions;
  setOption: (option: RowOption, on: boolean) => void;
  /** O "Ligar tudo" da novidade e da Aparência. */
  enableAll: () => void;
}

const initialOptions = read();
setKeptSummaryCurrentTool(initialOptions.current_tool);

/** Melhorias opcionais da lista de sessões (as mesmas chaves do nativo); fora `ON_BY_DEFAULT`, nascem desligadas. */
export const useRowOptions = create<RowOptionsState>((set, get) => ({
  options: initialOptions,
  setOption: (option, on) => {
    save(option, on);
    if (option === 'current_tool') setKeptSummaryCurrentTool(on);
    set({ options: { ...get().options, [option]: on } });
  },
  enableAll: () => {
    for (const option of ROW_OPTIONS) save(option, true);
    setKeptSummaryCurrentTool(true);
    set({ options: allOptions(true) });
  },
}));
