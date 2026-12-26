// Modelos do serviço de transcrição ativo: catálogo, escolha e medida de tempo.
import { apiFetchForServer } from './api';
import type { Server } from './servers';

export interface TranscriptionMeasure {
  ms: number;
  /** Segundos desde a época. */
  at: number;
}

export interface TranscriptionModel {
  id: string;
  name: string;
  suggested: boolean;
  /** US$; 0 = grátis, null = sem preço conhecido. */
  price_per_hour: number | null;
  measured: TranscriptionMeasure | null;
}

export interface TranscriptionModels {
  /** null = nenhum serviço configurado. */
  provider: { id: string; kind: string; name: string } | null;
  selected: string;
  /** false = o serviço não mostra a lista; `models` traz só o modelo em uso. */
  listed: boolean;
  /** true = a busca falhou agora e esta é a última lista que carregou. */
  stale: boolean;
  /** Só com `stale`: 'network' = sem conexão com o serviço; outro valor = ele respondeu com erro. */
  stale_code?: string;
  models: TranscriptionModel[];
}

export type TranscriptionModelOrder = 'fastest' | 'cheapest';

// O servidor busca o catálogo no provedor antes de responder.
const LIST_WAIT = 20_000;
const MEASURE_WAIT = 60_000;

export function getTranscriptionModels(server: Server, refresh = false): Promise<TranscriptionModels> {
  return apiFetchForServer(server, `/api/transcription/models${refresh ? '?refresh=1' : ''}`, undefined, LIST_WAIT);
}

/** `provider` = o serviço que a tela mostra: o servidor recusa se o ativo já é outro. */
export function selectTranscriptionModel(server: Server, model: string, provider: string): Promise<TranscriptionModels> {
  return apiFetchForServer(server, '/api/transcription/models/select', { method: 'POST', body: JSON.stringify({ model, provider }) }, LIST_WAIT);
}

export function measureTranscriptionModel(server: Server, model: string): Promise<TranscriptionMeasure & { model: string }> {
  return apiFetchForServer(server, '/api/transcription/models/measure', { method: 'POST', body: JSON.stringify({ model }) }, MEASURE_WAIT);
}

/** `main` = sugeridos + o em uso: os que ficam à vista e os que Medir mede. O em uso entra mesmo fora do catálogo. */
export function splitTranscriptionModels(
  models: readonly TranscriptionModel[], selected: string,
): { main: TranscriptionModel[]; others: TranscriptionModel[] } {
  const isMain = (x: TranscriptionModel) => x.suggested || x.id === selected;
  const main = models.filter(isMain);
  if (selected && !main.some((x) => x.id === selected)) {
    main.push({ id: selected, name: selected, suggested: false, price_per_hour: null, measured: null });
  }
  return { main, others: models.filter((x) => !isMain(x)) };
}

/** Sem o valor vai para o fim; empate fica na ordem do servidor. */
export function sortTranscriptionModels(models: readonly TranscriptionModel[], order: TranscriptionModelOrder): TranscriptionModel[] {
  const value = (x: TranscriptionModel) => (order === 'fastest' ? x.measured?.ms : x.price_per_hour) ?? null;
  return [...models].sort((a, b) => {
    const [x, y] = [value(a), value(b)];
    if (x === null || y === null) return Number(x === null) - Number(y === null);
    return x - y;
  });
}

/** Dias de calendário desde a medida, no fuso do aparelho. */
export function measuredDaysAgo(at: number, now = Date.now()): number {
  const day = (ms: number) => new Date(ms).setHours(0, 0, 0, 0);
  // Arredonda porque a virada do horário de verão tira ou põe uma hora no dia.
  return Math.max(0, Math.round((day(now) - day(at * 1000)) / 86_400_000));
}
