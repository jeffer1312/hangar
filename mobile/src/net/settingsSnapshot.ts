import { rowLayoutTelemetry, type GroupBy, type PensamentoTools, type RowLayout, type RowOption } from '@hangar/core';
import type { AnswerButtons, Ferramentas, Fundo, HomeScreen, Idioma, Leitura, Organizar, Tema, DestaquePergunta } from '../stores/aparencia';
import type { SessionsBarPlacement } from '../stores/tabletPrefs';
import type { DeliveryMode } from '../chat/queueDelivery';

export interface SettingsInput {
  theme: Tema;
  background: Fundo;
  backgroundEffect: string;
  palette: string;
  reading: Leitura;
  /** Escala do texto da conversa e a de fábrica. */
  textScale: number;
  defaultTextScale: number;
  toolLook: Ferramentas;
  thinkingTools: PensamentoTools;
  taskList: boolean;
  tableChart: boolean;
  askHighlight: DestaquePergunta;
  answerButtons: AnswerButtons;
  listGroup: GroupBy;
  listOrganize: Organizar;
  sessionOrder: 'auto' | 'manual';
  homeScreen: HomeScreen;
  /** Só no tablet: no celular a barra não existe e o valor guardado seria o de fábrica. */
  tabletBar?: SessionsBarPlacement;
  delivery: DeliveryMode;
  handsFree: boolean;
  language: Idioma;
  /** Linhas das sessões; as abas só contam no tablet, onde a barra existe. */
  rows?: { layout: RowLayout; tabsFull: boolean; tablet: boolean };
  /** Melhorias da lista que o celular oferece; a que não está aqui não vai no retrato. */
  rowOptions?: Partial<Record<RowOption, boolean>>;
}

const THINKING = { nada: 'none', busca: 'search', tudo: 'all' } as const;

/** As preferências do aparelho no retrato (`POST /api/telemetry`), nos nomes de `SETTINGS` (hangar-telemetry), iguais aos do desktop. */
export function settingsValues(s: SettingsInput): Record<string, string> {
  const on = (value: boolean) => (value ? 'on' : 'off');
  const values: Record<string, string> = {
    theme: s.theme === 'system' ? 'auto' : s.theme,
    background: s.background === 'flat' ? 'plain' : s.background,
    background_effect: s.backgroundEffect,
    palette: s.palette,
    reading: s.reading,
    text_size: s.textScale < s.defaultTextScale ? 'small' : s.textScale > s.defaultTextScale ? 'large' : 'normal',
    tool_look: s.toolLook === 'claudeDesktop' ? 'claude_desktop' : s.toolLook,
    thinking_tools: THINKING[s.thinkingTools] ?? s.thinkingTools,
    task_list: on(s.taskList),
    table_chart: on(s.tableChart),
    ask_highlight: s.askHighlight,
    answer_buttons: s.answerButtons,
    list_group: s.listGroup,
    list_organize: s.listOrganize,
    session_order: s.sessionOrder,
    home_screen: s.homeScreen === 'newConversation' ? 'new_conversation' : s.homeScreen,
    delivery: s.delivery === 'queued' ? 'queue' : s.delivery,
    hands_free: on(s.handsFree),
    language: s.language,
  };
  if (s.tabletBar) values.tablet_bar = s.tabletBar;
  if (s.rows) Object.assign(values, rowLayoutTelemetry(s.rows.layout, s.rows.tabsFull, s.rows.tablet));
  for (const [option, value] of Object.entries(s.rowOptions ?? {})) if (value !== undefined) values[`list_${option}`] = on(value);
  return values;
}
