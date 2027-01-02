import { useContext, useEffect } from 'react';
import { Pressable, Text, View, type StyleProp, type ViewStyle } from 'react-native';
import Animated, { cancelAnimation, useAnimatedStyle, useReducedMotion, useSharedValue, withRepeat, withTiming } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import * as m from '@hangar/core/src/paraglide/messages';
import { WorkingMarkPaused } from '../../ui/WorkingMark';

export type BalloonAction = { label: string; primary?: boolean; onPress: () => void };

/** Título e corpo de cada passo e dica do tour do celular. */
export function tourText(id: string): { title: string; body: string } {
  // Passo que virou dica ("tour-search") fala como o passo.
  switch (id.replace(/^tour-/, '')) {
    case 'settings-tutorials': return { title: m.mobile_tour_tip_settings_tutorials_title(), body: m.mobile_tour_tip_settings_tutorials_body() };
    case 'settings-groups': return { title: m.native_tour_tip_settings_groups_title(), body: m.mobile_tour_tip_settings_groups_body() };
    case 'api-keys': return { title: m.native_tour_tip_api_keys_title(), body: m.native_tour_tip_api_keys_body() };
    case 'resource-catalog': return { title: m.native_tour_tip_catalog_title(), body: m.native_tour_tip_catalog_body() };
    case 'new': return { title: m.native_tour_new_title(), body: m.mobile_tour_new_body() };
    case 'sessions': return { title: m.mobile_tour_sessions_title(), body: m.mobile_tour_sessions_body() };
    case 'tours': return { title: m.native_tour_tours_title(), body: m.mobile_tour_tours_body() };
    case 'menu': return { title: m.mobile_tour_menu_title(), body: m.mobile_tour_menu_body() };
    case 'search': return { title: m.native_tour_search_title(), body: m.mobile_tour_search_body() };
    case 'attach': return { title: m.native_tour_attach_title(), body: m.mobile_tour_attach_body() };
    case 'dictation': return { title: m.native_tour_dictation_title(), body: m.mobile_tour_dictation_body() };
    case 'model': return { title: m.mobile_tour_model_title(), body: m.mobile_tour_model_body() };
    case 'tool-summary': return { title: m.mobile_tour_tip_tool_summary_title(), body: m.mobile_tour_tip_tool_summary_body() };
    case 'connect-email': return { title: m.mobile_tour_tip_connect_email_title(), body: m.mobile_tour_tip_connect_email_body() };
    case 'connect-phones': return { title: m.mobile_tour_tip_connect_phones_title(), body: m.mobile_tour_tip_connect_phones_body() };
    case 'connect-delete-account': return { title: m.mobile_tour_tip_connect_delete_account_title(), body: m.mobile_tour_tip_connect_delete_account_body() };
    case 'row-layout': return { title: m.mobile_tour_tip_row_layout_title(), body: m.mobile_tour_tip_row_layout_body() };
    case 'group-tag': return { title: m.mobile_tour_tip_group_tag_title(), body: m.mobile_tour_tip_group_tag_body() };
    case 'filter-chips': return { title: m.mobile_tour_tip_filter_chips_title(), body: m.mobile_tour_tip_filter_chips_body() };
    case 'session-description': return { title: m.mobile_tour_tip_session_description_title(), body: m.mobile_tour_tip_session_description_body() };
    case 'codex-hooks': return { title: m.native_tour_tip_codex_hooks_title(), body: m.mobile_tour_tip_codex_hooks_body() };
    case 'limit_switch': return { title: m.mobile_tour_tip_limit_switch_title(), body: m.mobile_tour_tip_limit_switch_body() };
    case 'assistant-engines': return { title: m.mobile_tour_tip_assistant_engines_title(), body: m.mobile_tour_tip_assistant_engines_body() };
    case 'memory-team': return { title: m.mobile_tour_memory_team_title(), body: m.mobile_tour_memory_team_body() };
    case 'memory-first-prompt': return { title: m.mobile_tour_first_prompt_title(), body: m.mobile_tour_first_prompt_body() };
    case 'memory-each-message': return { title: m.native_tour_tip_each_message_title(), body: m.native_tour_tip_each_message_body() };
    case 'memory-habits': return { title: m.mobile_tour_memory_habits_title(), body: m.mobile_tour_memory_habits_body() };
    case 'memory-sync': return { title: m.mobile_tour_memory_sync_title(), body: m.mobile_tour_memory_sync_body() };
    case 'memory-semantic': return { title: m.mobile_tour_memory_semantic_title(), body: m.mobile_tour_memory_semantic_body() };
    case 'private-memory': return { title: m.memory_beta_title(), body: m.memory_beta_tip() };
    case 'week-limit': return { title: m.mobile_tour_tip_costs_week_title(), body: m.mobile_tour_tip_costs_week_body() };
    case 'costs-week-renewal': return { title: m.native_tour_tip_costs_renewal_title(), body: m.native_tour_tip_costs_renewal_body() };
    case 'costs-limit-compare': return { title: m.native_tour_tip_costs_limit_title(), body: m.mobile_tour_tip_costs_limit_body() };
    case 'account-order': return { title: m.native_tour_tip_account_order_title(), body: m.mobile_tour_tip_account_order_body() };
    case 'transcription-models': return { title: m.mobile_tour_tip_transcription_models_title(), body: m.mobile_tour_tip_transcription_models_body() };
    case 'compact-limit': return { title: m.native_tour_tip_compact_limit_title(), body: m.mobile_tour_tip_compact_limit_body() };
    case 'lettered-answers': return { title: m.mobile_tour_tip_lettered_answers_title(), body: m.mobile_tour_tip_lettered_answers_body() };
    case 'agy-account': return { title: m.mobile_tour_tip_agy_account_title(), body: m.mobile_tour_tip_agy_account_body() };
    case 'health-icon': return { title: m.status_tip_health_title(), body: m.status_tip_health_body() };
    case 'company': return { title: m.mobile_tour_tip_company_title(), body: m.mobile_tour_tip_company_body() };
    case 'presentation': return { title: m.native_tour_tip_presentation_title(), body: m.native_tour_tip_presentation_body() };
    case 'visual-card': return { title: m.mobile_tour_tip_visual_title(), body: m.mobile_tour_tip_visual_body() };    case 'company-invites': return { title: m.native_tour_tip_company_invites_title(), body: m.mobile_tour_tip_company_invites_body() };
    case 'pair-access': return { title: m.native_tour_tip_pair_access_title(), body: m.mobile_tour_tip_pair_access_body() };
    case 'heavy-commands': return { title: m.native_tour_tip_heavy_commands_title(), body: m.native_tour_tip_heavy_commands_body() };
    case 'project-folders': return { title: m.native_tour_tip_project_folders_title(), body: m.native_tour_tip_project_folders_body() };
    case 'webhooks': return { title: m.mobile_tour_tip_webhooks_title(), body: m.mobile_tour_tip_webhooks_body() };
    case 'outside_apps': return { title: m.outside_apps_intro_title(), body: m.outside_apps_hint() };
    case 'main-machine': return { title: m.mobile_tour_tip_main_machine_title(), body: m.mobile_tour_tip_main_machine_body() };
    case 'scheduled-badge': return { title: m.mobile_tour_tip_scheduled_badge_title(), body: m.mobile_tour_tip_scheduled_badge_body() };
    case 'scheduled-machines': return { title: m.mobile_tour_tip_scheduled_machines_title(), body: m.mobile_tour_tip_scheduled_machines_body() };
    case 'scheduled-webhook': return { title: m.mobile_tour_tip_scheduled_webhook_title(), body: m.mobile_tour_tip_scheduled_webhook_body() };
    case 'session-machine-move': return { title: m.machine_move_tip_title(), body: m.machine_move_tip_body() };
    case 'status-machines': return { title: m.mobile_tour_tip_status_machines_title(), body: m.mobile_tour_tip_status_machines_body() };
    case 'status-tabs': return { title: m.mobile_tour_tip_status_tabs_title(), body: m.mobile_tour_tip_status_tabs_body() };
    case 'integrations-found': return { title: m.mobile_tour_tip_integrations_found_title(), body: m.mobile_tour_tip_integrations_found_body() };
    case 'slack-app': return { title: m.mobile_tour_tip_slack_app_title(), body: m.mobile_tour_tip_slack_app_body() };
    case 'google-app': return { title: m.mobile_tour_tip_google_app_title(), body: m.mobile_tour_tip_google_app_body() };
    case 'integrations-remote': return { title: m.mobile_tour_tip_integrations_remote_title(), body: m.mobile_tour_tip_integrations_remote_body() };
    case 'company-photo': return { title: m.mobile_tour_tip_company_photo_title(), body: m.mobile_tour_tip_company_photo_body() };
    case 'new-folder': return { title: m.native_tour_tip_new_folder_title(), body: m.mobile_tour_tip_new_folder_body() };
    case 'assistant': return { title: m.mobile_tour_tip_assistant_title(), body: m.mobile_tour_tip_assistant_body() };
    case 'assistant-look': return { title: m.mobile_tour_tip_assistant_look_title(), body: m.mobile_tour_tip_assistant_look_body() };
    case 'whatsapp-numbers': return { title: m.mobile_tour_tip_whatsapp_numbers_title(), body: m.mobile_tour_tip_whatsapp_numbers_body() };
    case 'night': return { title: m.mobile_tour_tip_night_title(), body: m.mobile_tour_tip_night_body() };
    case 'bench': return { title: m.native_tour_tip_bench_title(), body: m.mobile_tour_tip_bench_body() };
    case 'bench-request': return { title: m.native_tour_tip_bench_request_title(), body: m.native_tour_tip_bench_request_body() };
    case 'bench-duel': return { title: m.native_tour_tip_bench_duel_title(), body: m.mobile_tour_tip_bench_duel_body() };
    case 'voice-providers': return { title: m.mobile_tour_tip_voice_providers_title(), body: m.mobile_tour_tip_voice_providers_body() };
    case 'voice-orb': return { title: m.mobile_tour_tip_voice_orb_title(), body: m.mobile_tour_tip_voice_orb_body() };
    case 'subagent-group': return { title: m.mobile_tour_tip_subagent_title(), body: m.mobile_tour_tip_subagent_body() };
    default: return { title: m.mobile_tour_tip_media_title(), body: m.mobile_tour_tip_media_body() };
  }
}

function WaitingDot() {
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  // Tela coberta (miniatura numa folha fechada, conversa por baixo) para a pulsação, como as outras animações.
  const paused = useContext(WorkingMarkPaused);
  const still = reduced || paused;
  const opacity = useSharedValue(1);
  useEffect(() => {
    if (still) { cancelAnimation(opacity); opacity.value = 1; return; }
    opacity.value = withRepeat(withTiming(0.25, { duration: 600 }), -1, true);
    return () => cancelAnimation(opacity);
  }, [still, opacity]);
  const style = useAnimatedStyle(() => ({ opacity: opacity.value }));
  return <Animated.View style={[styles.dot, { backgroundColor: theme.tokens.accent.base }, style]} />;
}

/** O balão do tour e das dicas: o mesmo na tela real e na animação da novidade. */
export function TourBalloon({ tag, tip, fresh, title, body, waiting, actions, arrow, arrowX, style }: {
  tag: string; tip?: boolean; fresh?: boolean; title: string; body: string; waiting?: boolean; actions: BalloonAction[];
  arrow?: 'up' | 'down' | null; arrowX?: number; style?: StyleProp<ViewStyle>;
}) {
  const { theme } = useUnistyles();
  const arrowStyle = arrow ? [styles.arrow, arrow === 'up' ? styles.arrowUp : styles.arrowDown,
    { left: arrowX ?? 24, backgroundColor: theme.tokens.bg.elevated, borderColor: theme.tokens.border.default }] : null;
  return <View style={[styles.balloon, { backgroundColor: theme.tokens.bg.elevated, borderColor: theme.tokens.border.default }, style]}
    accessibilityRole="alert" accessibilityLabel={`${title}. ${body}`}>
    {arrowStyle ? <View style={arrowStyle} /> : null}
    <View style={[styles.tag, { backgroundColor: fresh ? theme.tokens.accent.base : tip ? theme.tokens.accent.dim : theme.tokens.fillSubtle }]}>
      <Text style={[styles.tagText, { color: fresh ? theme.tokens.text.inverse : tip ? theme.tokens.accent.base : theme.tokens.text.secondary }]}>{tag}</Text>
    </View>
    <Text style={[styles.title, { color: theme.tokens.text.primary }]}>{title}</Text>
    <Text style={[styles.body, { color: theme.tokens.text.secondary }]}>{body}</Text>
    {waiting ? <View style={styles.waiting}>
      <WaitingDot />
      <Text style={[styles.waitingText, { color: theme.tokens.text.muted }]}>{m.native_tour_waiting()}</Text>
    </View> : null}
    <View style={styles.actions}>
      {actions.map((action) => <Pressable key={action.label} onPress={action.onPress} hitSlop={5} accessibilityRole="button"
        style={({ pressed }) => [styles.button, action.primary
          ? { backgroundColor: pressed ? theme.tokens.accent.press : theme.tokens.accent.base, borderColor: 'transparent' }
          : { borderColor: theme.tokens.border.default, backgroundColor: pressed ? theme.tokens.fillSubtle : 'transparent' }]}>
        <Text style={[styles.buttonText, { color: action.primary ? theme.tokens.text.inverse : theme.tokens.text.primary },
          action.primary && styles.buttonPrimary]}>{action.label}</Text>
      </Pressable>)}
    </View>
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  balloon: { borderWidth: 1, borderRadius: theme.base.radius.lg, borderCurve: 'continuous', paddingHorizontal: theme.base.space[4],
    paddingVertical: theme.base.space[3], gap: theme.base.space[1], shadowColor: '#000', shadowOpacity: 0.35, shadowRadius: 18,
    shadowOffset: { width: 0, height: 8 }, elevation: 12 },
  arrow: { position: 'absolute', width: 14, height: 14, borderLeftWidth: 1, borderTopWidth: 1 },
  arrowUp: { top: -8, transform: [{ rotate: '45deg' }] },
  arrowDown: { bottom: -8, transform: [{ rotate: '225deg' }] },
  tag: { alignSelf: 'flex-start', borderRadius: theme.base.radius.full, paddingHorizontal: theme.base.space[2], paddingVertical: 1, marginBottom: theme.base.space[1] },
  tagText: { fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.medium },
  title: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  body: { fontSize: theme.base.text.xs, lineHeight: 18 },
  waiting: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], marginTop: theme.base.space[1] },
  dot: { width: 6, height: 6, borderRadius: theme.base.radius.full },
  waitingText: { fontSize: theme.base.text.xxs },
  actions: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[2], marginTop: theme.base.space[2] },
  button: { minHeight: 34, justifyContent: 'center', paddingHorizontal: theme.base.space[3], borderRadius: theme.base.radius.md, borderWidth: 1 },
  buttonText: { fontSize: theme.base.text.xs },
  buttonPrimary: { fontWeight: theme.base.weight.semibold },
}));
