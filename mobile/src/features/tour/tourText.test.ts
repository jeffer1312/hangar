import { describe, expect, it, vi } from 'vitest';
import { MOBILE_TIPS } from '@hangar/core';

vi.mock('react-native-reanimated', async (original) => ({ ...await original<object>() }));
import { tourText } from './TourBalloon';
import * as m from '@hangar/core/src/paraglide/messages';

describe('texto da visão geral do celular', () => {
  it('as sessões e os tours têm texto próprio', () => {
    expect(tourText('sessions')).toEqual({ title: m.mobile_tour_sessions_title(), body: m.mobile_tour_sessions_body() });
    expect(tourText('tour-tours')).toEqual({ title: m.native_tour_tours_title(), body: m.mobile_tour_tours_body() });
  });
});

describe('texto das dicas do celular', () => {
  it('a da aparência do Assistente aponta a paleta e fala de segurar a peça', () => {
    expect(MOBILE_TIPS).toContainEqual({ id: 'assistant-look', anchor: 'assistant-look', need: 'none', screen: 'settings' });
    expect(tourText('assistant-look')).toEqual({ title: m.mobile_tour_tip_assistant_look_title(), body: m.mobile_tour_tip_assistant_look_body() });
  });

  it('a do toque longo no cabeçalho do grupo aponta o cabeçalho e fala da etiqueta', () => {
    expect(MOBILE_TIPS).toContainEqual({ id: 'group-tag', anchor: 'group-header', need: 'none', screen: 'home' });
    expect(tourText('group-tag')).toEqual({ title: m.mobile_tour_tip_group_tag_title(), body: m.mobile_tour_tip_group_tag_body() });
  });

  it('a dos chips de filtro aponta a faixa de chips e fala do filtro', () => {
    expect(MOBILE_TIPS).toContainEqual({ id: 'filter-chips', anchor: 'filter-chips', need: 'none', screen: 'home' });
    expect(tourText('filter-chips')).toEqual({ title: m.mobile_tour_tip_filter_chips_title(), body: m.mobile_tour_tip_filter_chips_body() });
  });

  it('a da descrição aponta a linha sob o nome na conversa e fala da descrição', () => {
    expect(MOBILE_TIPS).toContainEqual({ id: 'session-description', anchor: 'session-description', need: 'none', screen: 'chat' });
    expect(tourText('session-description')).toEqual({
      title: m.mobile_tour_tip_session_description_title(), body: m.mobile_tour_tip_session_description_body(),
    });
  });

  it('a da troca automática aponta o item das configurações e fala da troca entre agentes', () => {
    expect(MOBILE_TIPS).toContainEqual({ id: 'limit_switch', anchor: 'settings-limit-switch', need: 'none', screen: 'settings' });
    expect(tourText('limit_switch')).toEqual({
      title: m.mobile_tour_tip_limit_switch_title(), body: m.mobile_tour_tip_limit_switch_body(),
    });
  });

  it('a da ordem das contas aponta a conta e fala do toque longo', () => {
    expect(MOBILE_TIPS).toContainEqual({ id: 'account-order', anchor: 'account-order', need: 'none', screen: 'settings' });
    expect(tourText('account-order')).toEqual({ title: m.native_tour_tip_account_order_title(), body: m.mobile_tour_tip_account_order_body() });
  });

  it('a dos modelos da transcrição aponta o bloco Modelo e fala de Medir', () => {
    expect(MOBILE_TIPS).toContainEqual({ id: 'transcription-models', anchor: 'transcription-models', need: 'none', screen: 'settings' });
    expect(tourText('transcription-models')).toEqual({
      title: m.mobile_tour_tip_transcription_models_title(), body: m.mobile_tour_tip_transcription_models_body(),
    });
  });

  it('a do resumo das ferramentas aponta o ⋯, onde se esconde', () => {
    expect(MOBILE_TIPS).toContainEqual({ id: 'tool-summary', anchor: 'chat-more', need: 'none', screen: 'chat' });
    expect(tourText('tool-summary')).toEqual({ title: m.mobile_tour_tip_tool_summary_title(), body: m.mobile_tour_tip_tool_summary_body() });
  });

  it('a do limite aponta o botão do aviso de compactação e fala do slider', () => {
    expect(MOBILE_TIPS).toContainEqual({ id: 'compact-limit', anchor: 'compact-limit', need: 'none', screen: 'chat' });
    expect(tourText('compact-limit')).toEqual({ title: m.native_tour_tip_compact_limit_title(), body: m.mobile_tour_tip_compact_limit_body() });
  });

  it('a das letras aponta a primeira linha de letras da conversa e fala do toque que responde', () => {
    expect(MOBILE_TIPS).toContainEqual({ id: 'lettered-answers', anchor: 'lettered-answers', need: 'none', screen: 'chat' });
    expect(tourText('lettered-answers')).toEqual({
      title: m.mobile_tour_tip_lettered_answers_title(), body: m.mobile_tour_tip_lettered_answers_body(),
    });
  });

  it('a do antes e depois aponta o cartão do fim do turno e fala do toque que abre a comparação', () => {
    expect(MOBILE_TIPS).toContainEqual({ id: 'visual-card', anchor: 'visual-card', need: 'none', screen: 'chat' });
    expect(tourText('visual-card')).toEqual({ title: m.mobile_tour_tip_visual_title(), body: m.mobile_tour_tip_visual_body() });
  });

  it('a dos convites da empresa aponta o ícone do topo e fala do número vermelho', () => {
    expect(MOBILE_TIPS).toContainEqual({ id: 'company-invites', anchor: 'company-invites', need: 'none', screen: 'home' });
    expect(tourText('company-invites')).toEqual({
      title: m.native_tour_tip_company_invites_title(), body: m.mobile_tour_tip_company_invites_body(),
    });
  });

  it('a do acesso do par aponta o selo no cabeçalho da conversa e fala da troca de acesso', () => {
    expect(MOBILE_TIPS).toContainEqual({ id: 'pair-access', anchor: 'pair-access', need: 'none', screen: 'chat' });
    expect(tourText('pair-access')).toEqual({ title: m.native_tour_tip_pair_access_title(), body: m.mobile_tour_tip_pair_access_body() });
  });

  it('a dos webhooks aponta Configurações › Webhooks', () => {
    expect(MOBILE_TIPS).toContainEqual({ id: 'webhooks', anchor: 'settings-webhooks', need: 'none', screen: 'settings' });
    expect(tourText('webhooks')).toEqual({ title: m.mobile_tour_tip_webhooks_title(), body: m.mobile_tour_tip_webhooks_body() });
  });

  it('a da mudança de máquina aponta o ⋯ da conversa e fala de levar a sessão para outra máquina', () => {
    expect(MOBILE_TIPS).toContainEqual({ id: 'session-machine-move', anchor: 'chat-machine-move', need: 'none', screen: 'chat' });
    expect(tourText('session-machine-move')).toEqual({ title: m.machine_move_tip_title(), body: m.machine_move_tip_body() });
  });

  it('a das máquinas aponta as pílulas do Status', () => {
    expect(MOBILE_TIPS).toContainEqual({ id: 'status-machines', anchor: 'status-machines', need: 'none', screen: 'settings' });
    expect(tourText('status-machines')).toEqual({ title: m.mobile_tour_tip_status_machines_title(), body: m.mobile_tour_tip_status_machines_body() });
  });

  it('a das integrações achadas aponta a seção nas Integrações e fala de trazer os MCPs dos agentes', () => {
    expect(MOBILE_TIPS).toContainEqual({ id: 'integrations-found', anchor: 'settings-integrations-found', need: 'none', screen: 'settings' });
    expect(tourText('integrations-found')).toEqual({
      title: m.mobile_tour_tip_integrations_found_title(), body: m.mobile_tour_tip_integrations_found_body(),
    });
  });

  it('a do Slack aponta o cartão do Slack no catálogo das Integrações', () => {
    expect(MOBILE_TIPS).toContainEqual({ id: 'slack-app', anchor: 'settings-integrations-slack', need: 'none', screen: 'settings' });
    expect(tourText('slack-app')).toEqual({ title: m.mobile_tour_tip_slack_app_title(), body: m.mobile_tour_tip_slack_app_body() });
  });

  it('a do Google aponta o cartão do Gmail de um clique no catálogo das Integrações', () => {
    expect(MOBILE_TIPS).toContainEqual({ id: 'google-app', anchor: 'settings-integrations-google', need: 'none', screen: 'settings' });
    expect(tourText('google-app')).toEqual({ title: m.mobile_tour_tip_google_app_title(), body: m.mobile_tour_tip_google_app_body() });
  });

  it('a das outras máquinas aponta a primeira máquina de "Em outras máquinas" nas Integrações', () => {
    expect(MOBILE_TIPS).toContainEqual({ id: 'integrations-remote', anchor: 'settings-integrations-remote', need: 'none', screen: 'settings' });
    expect(tourText('integrations-remote')).toEqual({
      title: m.mobile_tour_tip_integrations_remote_title(), body: m.mobile_tour_tip_integrations_remote_body(),
    });
  });

  it('a da foto aponta o botão Enviar foto da Empresa e fala de quem vê a foto', () => {
    expect(MOBILE_TIPS).toContainEqual({ id: 'company-photo', anchor: 'settings-company-photo', need: 'none', screen: 'settings' });
    expect(tourText('company-photo')).toEqual({ title: m.mobile_tour_tip_company_photo_title(), body: m.mobile_tour_tip_company_photo_body() });
  });

  it('a da exclusão aponta a linha Excluir conta do Hangar Connect', () => {
    expect(MOBILE_TIPS).toContainEqual({ id: 'connect-delete-account', anchor: 'connect-delete-account', need: 'none', screen: 'settings' });
    expect(tourText('connect-delete-account')).toEqual({
      title: m.mobile_tour_tip_connect_delete_account_title(), body: m.mobile_tour_tip_connect_delete_account_body(),
    });
  });

  it('a da nova pasta aponta o botão Nova pasta do seletor de pasta e fala de criar e já escolher', () => {
    expect(MOBILE_TIPS).toContainEqual({ id: 'new-folder', anchor: 'create-folder', need: 'none', screen: 'home' });
    expect(tourText('new-folder')).toEqual({ title: m.native_tour_tip_new_folder_title(), body: m.mobile_tour_tip_new_folder_body() });
  });

  it('a do Assistente aponta a marca da barra da inicial e fala do que o número conta', () => {
    expect(MOBILE_TIPS).toContainEqual({ id: 'assistant', anchor: 'home-assistant', need: 'none', screen: 'home' });
    expect(tourText('assistant')).toEqual({ title: m.mobile_tour_tip_assistant_title(), body: m.mobile_tour_tip_assistant_body() });
  });

  it('a dos números aponta o seletor "Número" do WhatsApp e fala do número de agente', () => {
    expect(MOBILE_TIPS).toContainEqual({ id: 'whatsapp-numbers', anchor: 'settings-whatsapp-numbers', need: 'none', screen: 'settings' });
    expect(tourText('whatsapp-numbers')).toEqual({
      title: m.mobile_tour_tip_whatsapp_numbers_title(), body: m.mobile_tour_tip_whatsapp_numbers_body(),
    });
  });

  it('a da bancada aponta a linha da Bancada de agentes nas Configurações', () => {
    expect(MOBILE_TIPS).toContainEqual({ id: 'bench', anchor: 'settings-bench', need: 'none', screen: 'settings' });
    expect(tourText('bench')).toEqual({ title: m.native_tour_tip_bench_title(), body: m.mobile_tour_tip_bench_body() });
  });

  it('a dos outros apps aponta a linha dela em Integrações e extensões', () => {
    expect(MOBILE_TIPS).toContainEqual({ id: 'outside_apps', anchor: 'settings-outside-apps', need: 'none', screen: 'settings' });
    expect(tourText('outside_apps')).toEqual({ title: m.outside_apps_intro_title(), body: m.outside_apps_hint() });
  });

  it('a da máquina principal aponta a lista de Máquinas', () => {
    expect(MOBILE_TIPS).toContainEqual({ id: 'main-machine', anchor: 'settings-main-machine', need: 'none', screen: 'settings' });
    expect(tourText('main-machine')).toEqual({ title: m.mobile_tour_tip_main_machine_title(), body: m.mobile_tour_tip_main_machine_body() });
  });

  it('a do pedido livre aponta a caixa dele', () => {
    expect(MOBILE_TIPS).toContainEqual({ id: 'bench-request', anchor: 'bench-request', need: 'none', screen: 'settings' });
    expect(tourText('bench-request')).toEqual({ title: m.native_tour_tip_bench_request_title(), body: m.native_tour_tip_bench_request_body() });
  });

  it('a do duelo aponta a lista de duelos da Bancada', () => {
    expect(MOBILE_TIPS).toContainEqual({ id: 'bench-duel', anchor: 'bench-duel', need: 'none', screen: 'settings' });
    expect(tourText('bench-duel')).toEqual({ title: m.native_tour_tip_bench_duel_title(), body: m.mobile_tour_tip_bench_duel_body() });
  });

  it('a do modo noite aponta o menu ⋯ da inicial', () => {
    expect(MOBILE_TIPS).toContainEqual({ id: 'night', anchor: 'home-night', need: 'none', screen: 'home' });
    expect(tourText('night')).toEqual({ title: m.mobile_tour_tip_night_title(), body: m.mobile_tour_tip_night_body() });
  });

  it('a do limite das contas aponta o seletor do Comparar em Custos', () => {
    expect(MOBILE_TIPS).toContainEqual({ id: 'costs-limit-compare', anchor: 'costs-limit-compare', need: 'none', screen: 'settings' });
    expect(tourText('costs-limit-compare')).toEqual({ title: m.native_tour_tip_costs_limit_title(), body: m.mobile_tour_tip_costs_limit_body() });
  });

  it('a de quem fala aponta o botão da voz na inicial', () => {
    expect(MOBILE_TIPS).toContainEqual({ id: 'voice-providers', anchor: 'home-voice', need: 'none', screen: 'home' });
    expect(tourText('voice-providers')).toEqual({ title: m.mobile_tour_tip_voice_providers_title(), body: m.mobile_tour_tip_voice_providers_body() });
  });

  it('a da orbe aponta a orbe da voz e fala do toque que abre a conversa', () => {
    expect(MOBILE_TIPS).toContainEqual({ id: 'voice-orb', anchor: 'voice-orb', need: 'none', screen: 'settings' });
    expect(tourText('voice-orb')).toEqual({ title: m.mobile_tour_tip_voice_orb_title(), body: m.mobile_tour_tip_voice_orb_body() });
  });

  it('a do subagente aponta o cartão dele na conversa e fala do toque que abre a conversa', () => {
    expect(MOBILE_TIPS).toContainEqual({ id: 'subagent-group', anchor: 'subagent-group', need: 'none', screen: 'chat' });
    expect(tourText('subagent-group')).toEqual({ title: m.mobile_tour_tip_subagent_title(), body: m.mobile_tour_tip_subagent_body() });
  });

  it('nenhuma dica cai no texto de outra', () => {
    const bodies = MOBILE_TIPS.map((tip) => tourText(tip.id).body);
    expect(new Set(bodies).size).toBe(bodies.length);
  });
});
