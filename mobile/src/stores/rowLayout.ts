import { create } from 'zustand';
import { defaultRowLayout, parseRowLayout, registrarDiag, type RowLayout, type RowPiece, type RowView, type RowViewLayout } from '@hangar/core';
import * as m from '../paraglide/messages';

const KEY = 'rowLayout';

/** A peça que acabou de mudar no editor; a geração refaz o brilho a cada troca, mesmo da mesma peça. */
export interface RowFlash { piece: RowPiece; generation: number }

interface RowLayoutState {
  /** Guardado com as abas no Completo; quem desenha alinha ao Completo/Compacto do tablet (`alignTabs`). */
  layout: RowLayout;
  /** O guardado existe e não se leu: gravar agora apagaria a escolha que a pessoa tinha. */
  unreadable: boolean;
  flash: RowFlash | null;
  /** Aplica e grava; `piece` pisca na prévia. */
  setLayout: (next: RowLayout, piece: RowPiece | null) => void;
}

type Disk = { getString(key: string): string | undefined; set(key: string, value: string): void; remove(key: string): void };

// O disco é aberto no primeiro uso, não ao importar: a linha da lista importa este arquivo, e o teste dela roda sem MMKV.
let disk: Disk | null = null;
const prefs = (): Disk => (disk ??= (require('./prefs') as { prefs: Disk }).prefs);

function read(): { layout: RowLayout; unreadable: boolean } {
  let raw: string | undefined;
  try {
    raw = prefs().getString(KEY);
  } catch (e) {
    registrarDiag({ evento: 'row_layout.read_failed', nivel: 'erro', codigo: 'row_layout_unreadable', detalhe: e instanceof Error ? e.message : String(e) });
    return { layout: defaultRowLayout(true), unreadable: true };
  }
  const { layout, bad } = parseRowLayout(raw, true);
  if (bad && raw) {
    // Fica ao lado, com a hora na chave: a próxima gravação não apaga o que a pessoa tinha.
    try {
      prefs().set(`${KEY}.bad-${Date.now()}`, raw);
      prefs().remove(KEY);
    } catch (e) {
      // Sem conseguir pôr de lado, gravar por cima apagaria a escolha: segue no padrão sem gravar.
      registrarDiag({ evento: 'row_layout.set_aside_failed', nivel: 'erro', codigo: 'row_layout_unreadable', detalhe: e instanceof Error ? e.message : String(e) });
      return { layout, unreadable: true };
    }
    registrarDiag({ evento: 'row_layout.bad_json', nivel: 'aviso', codigo: 'row_layout_bad_json' });
  }
  return { layout, unreadable: false };
}

let generation = 0;
let loaded = false;

export const useRowLayout = create<RowLayoutState>((set, get) => {
  const apply = (layout: RowLayout, piece: RowPiece | null) => {
    set({ layout, flash: piece ? { piece, generation: ++generation } : null });
    if (get().unreadable) {
      registrarDiag({ evento: 'row_layout.save_skipped', nivel: 'aviso', codigo: 'row_layout_unreadable' });
      return;
    }
    try {
      prefs().set(KEY, JSON.stringify(layout));
    } catch (e) {
      registrarDiag({ evento: 'row_layout.save_failed', nivel: 'erro', codigo: 'row_layout_save_failed', detalhe: e instanceof Error ? e.message : String(e) });
      // Importado só na falha: a linha da lista importa este arquivo, e o teste dela roda sem o Toast.
      (require('../ui/Toast') as typeof import('../ui/Toast')).toast.erro(m.mobile_row_layout_save_failed());
    }
  };
  return {
    layout: defaultRowLayout(true),
    unreadable: false,
    flash: null,
    setLayout: apply,
  };
});

/** Lê o guardado uma vez, antes do primeiro desenho que o usa. */
export function loadRowLayout(): RowLayout {
  if (!loaded) {
    loaded = true;
    useRowLayout.setState(read());
  }
  return useRowLayout.getState().layout;
}

/** O layout inteiro para desenhar; o objeto só muda quando a escolha muda, e a linha que não mudou não redesenha. */
export function useRowLayoutNow(): RowLayout {
  loadRowLayout();
  return useRowLayout((s) => s.layout);
}

/** Uma vista; a lista lê só a dela. */
export function useRowView(view: RowView): RowViewLayout {
  loadRowLayout();
  return useRowLayout((s) => s.layout[view]);
}
