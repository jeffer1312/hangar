import { useMemo, useState } from 'react';
import { Pressable, ScrollView, Text, View } from 'react-native';
import { EnrichedMarkdownText } from 'react-native-enriched-markdown';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { intlLocale, taskCardFrequency, type TaskCard } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { misturar } from '../theme/paleta';
import { superficie } from '../theme/superficie';
import { Icon } from '../ui/Icon';
import { mkMutedMarkdownStyle } from './AssistantBubble';
import { BubbleActions } from './BubbleActions';
import { onMarkdownLinkPress } from './openTextLink';

const DETAILS_MAX = 318;

/** O pedido de uma tarefa agendada: cartão no lugar da bolha. `text` já vem do servidor sem as chaves. */
export function TaskCardBubble({ card, text }: { card: TaskCard; text: string }) {
  const { theme } = useUnistyles();
  const [open, setOpen] = useState(false);
  const [actions, setActions] = useState(false);
  const toggleActions = () => setActions((value) => !value);
  const time = new Date(card.sent_at * 1000).toLocaleTimeString(intlLocale(), { hour: '2-digit', minute: '2-digit' });
  const frequency = card.step ? null : taskCardFrequency(card);
  // O destaque puro não tem contraste em letra miúda sobre o próprio tom.
  const accent = misturar(theme.tokens.accent.base, theme.tokens.text.primary, 0.4);
  const md = useMemo(() => {
    const base = mkMutedMarkdownStyle(theme);
    const size = { fontSize: theme.base.text.xs * theme.conversa.texto, lineHeight: Math.round(18 * theme.conversa.texto * theme.conversa.linha) };
    return { ...base, paragraph: { ...base.paragraph, ...size }, list: { ...base.list, ...size, color: theme.tokens.text.secondary },
      code: { ...base.code, fontSize: theme.base.text.xxs } };
  }, [theme]);
  return (
    <View style={styles.wrap}>
      <View style={styles.card}>
        <Pressable onPress={() => setOpen((value) => !value)} onLongPress={toggleActions} delayLongPress={350} style={styles.head}
          accessibilityRole="button" accessibilityState={{ expanded: open }}
          accessibilityLabel={[m.task_card_details_aria({ name: card.name, title: card.title }), card.step ?? frequency, time].filter(Boolean).join('. ')}
          accessibilityHint={open ? m.session_problem_hide_details() : m.session_problem_show_details()}
          accessibilityActions={[{ name: 'longpress', label: m.navbar_mais_acoes() }]}
          onAccessibilityAction={(event) => { if (event.nativeEvent.actionName === 'longpress') toggleActions(); }}>
          <View style={styles.line}>
            <View style={styles.tile}><Icon name={card.source === 'webhook' ? 'Link' : 'Clock'} size={16} color={accent} /></View>
            <Text style={styles.name} numberOfLines={1}>{card.name}</Text>
            {card.step ? <View style={styles.step}><Text style={[styles.stepText, { color: accent }]} numberOfLines={1}>{card.step}</Text></View>
              : frequency ? <Text style={styles.frequency} numberOfLines={1}>{frequency}</Text> : null}
            <View style={styles.fill} />
            <Text style={styles.time}>{time}</Text>
            <Icon name={open ? 'ChevronUp' : 'ChevronDown'} size={16} color={theme.tokens.text.muted} />
          </View>
          <Text style={styles.title}>{card.title}</Text>
        </Pressable>
        {open ? (
          <ScrollView style={styles.details} contentContainerStyle={styles.detailsBody} nestedScrollEnabled>
            <EnrichedMarkdownText markdown={text} markdownStyle={md} flavor="github" onLinkPress={onMarkdownLinkPress} />
          </ScrollView>
        ) : null}
      </View>
      {actions ? <BubbleActions text={text} ouvir={false} defaultOpen align="end" /> : null}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  wrap: { alignSelf: 'stretch', gap: theme.base.space[1] },
  card: { backgroundColor: superficie(theme, 0.8), borderRadius: theme.base.radius.md, paddingHorizontal: theme.base.space[3] },
  head: { minHeight: 44, paddingVertical: theme.base.space[2], gap: theme.base.space[1.5] },
  line: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  tile: { width: 28, height: 28, borderRadius: theme.base.radius.sm, backgroundColor: theme.tokens.accent.dim, alignItems: 'center', justifyContent: 'center' },
  name: { flexShrink: 1, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  step: { flexShrink: 1, borderRadius: theme.base.radius.full, backgroundColor: theme.tokens.accent.dim, paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[0.5] },
  stepText: { fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.medium },
  frequency: { flexShrink: 1, fontSize: theme.base.text.xxs, color: theme.tokens.text.muted },
  fill: { flexGrow: 1 },
  time: { fontSize: theme.base.text.xxs, color: theme.tokens.text.muted },
  title: { fontSize: theme.base.text.base * theme.conversa.texto, lineHeight: Math.round(23 * theme.conversa.texto * theme.conversa.linha), color: theme.tokens.text.primary },
  details: { maxHeight: DETAILS_MAX, marginBottom: theme.base.space[3], borderRadius: theme.base.radius.sm, backgroundColor: superficie(theme) },
  detailsBody: { padding: theme.base.space[3] },
}));
