import { expect, it } from 'vitest';
import { defaultRowLayout } from '@hangar/core';
import { settingsValues, type SettingsInput } from './settingsSnapshot';

const base: SettingsInput = {
  theme: 'system', background: 'flat', backgroundEffect: 'none', palette: 'classic', reading: 'auto', textScale: 1, defaultTextScale: 1,
  toolLook: 'claudeDesktop', thinkingTools: 'tudo', taskList: true, tableChart: false, askHighlight: 'amber', answerButtons: 'subtle',
  listGroup: 'server', listOrganize: 'conversations', sessionOrder: 'manual', homeScreen: 'newConversation', delivery: 'queued', handsFree: false, language: 'pt',
};

it('normaliza para os nomes do desktop e da lista do servidor', () => {
  expect(settingsValues(base)).toEqual({
    theme: 'auto', background: 'plain', background_effect: 'none', palette: 'classic', reading: 'auto', text_size: 'normal',
    tool_look: 'claude_desktop', thinking_tools: 'all', task_list: 'on', table_chart: 'off', ask_highlight: 'amber', answer_buttons: 'subtle',
    list_group: 'server', list_organize: 'conversations', session_order: 'manual', home_screen: 'new_conversation', delivery: 'queue',
    hands_free: 'off', language: 'pt',
  });
});

it('melhorias da lista vão como list_<opção>, só as oferecidas', () => {
  const values = settingsValues({ ...base, rowOptions: { group_colors: true, current_tool: false, waiting_on_top: true } });
  expect(values).toMatchObject({ list_group_colors: 'on', list_current_tool: 'off', list_waiting_on_top: 'on' });
  expect(values).not.toHaveProperty('list_row_compact');
  expect(settingsValues(base)).not.toHaveProperty('list_group_colors');
});

it('barra do tablet só no tablet, e o tamanho do texto em faixa', () => {
  const tablet = settingsValues({ ...base, tabletBar: 'left', textScale: 1.2, background: 'aurora', thinkingTools: 'nada' });
  expect(tablet).toMatchObject({ tablet_bar: 'left', text_size: 'large', background: 'aurora', thinking_tools: 'none' });
  expect(settingsValues({ ...base, textScale: 0.9 }).text_size).toBe('small');
  expect(settingsValues(base)).not.toHaveProperty('tablet_bar');
});

it('linhas das sessões: a lista no celular, as abas só no tablet', () => {
  const phone = settingsValues({ ...base, rows: { layout: defaultRowLayout(true), tabsFull: true, tablet: false } });
  expect(phone).toMatchObject({ row_layout: 'default', row_list_lines: 'four', row_list_folder: 'line3', row_list_cost: 'hidden', row_list_group_lines: 'tree' });
  expect(phone).not.toHaveProperty('row_tabs_folder');
  const tablet = settingsValues({ ...base, rows: { layout: defaultRowLayout(false), tabsFull: false, tablet: true } });
  expect(tablet).toMatchObject({ row_tabs_folder: 'hidden', row_tabs_machine: 'plate' });
});
