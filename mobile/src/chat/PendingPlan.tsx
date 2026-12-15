import { useMemo, useState } from 'react';
import { Pressable, ScrollView, Text, View, useWindowDimensions } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { EnrichedMarkdownText } from 'react-native-enriched-markdown';
import { planDisplayText } from '@hangar/core';
import type { StateEvent } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { mkMarkdownStyle } from './AssistantBubble';
import { OptionButtons } from './OptionButtons';
import { superficie } from '../theme/superficie';
import { Icon } from '../ui/Icon';
import { useAskColor } from '../ui/AskFill';

type Plan = NonNullable<StateEvent['claude_plan_pending']>;
interface Props extends Plan {
  /** Escolhas do diálogo da TUI. Ausentes = o cartão só mostra o plano. */
  options?: string[];
  interactionId?: string | null;
  question?: string;
  onSelect?: (n: number, interactionId: string | null | undefined, text?: string) => void | Promise<void>;
  onCancel?: () => void | Promise<void>;
}

// Mesmo desenho do cartão de revisão do nativo (plan_review.rs): cabeça, plano e rodapé com a decisão.
export function PendingPlan({ plan, path, options, interactionId, question, onSelect, onCancel }: Props) {
  const { theme } = useUnistyles();
  const { height } = useWindowDimensions();
  const highlight = useAskColor();
  const [expanded, setExpanded] = useState(false);
  const markdownStyle = useMemo(() => mkMarkdownStyle(theme), [theme]);
  const display = useMemo(() => planDisplayText(plan).trim(), [plan]);
  const choices = !!(options?.length && onSelect && onCancel);

  return (
    <View style={styles.wrap}>
      <View style={styles.head}>
        <Icon name="ClipboardCheck" size={17} color={highlight} />
        <Text style={styles.title} accessibilityRole="header">{m.native_plan_review_title()}</Text>
        {display ? (
          <Pressable
            onPress={() => setExpanded((v) => !v)}
            accessibilityRole="button"
            accessibilityLabel={expanded ? m.native_plan_review_back() : m.native_plan_review_expand()}
            accessibilityState={{ expanded }}
            style={styles.expand}
          >
            <Icon name={expanded ? 'Minimize2' : 'Maximize2'} size={18} color={theme.tokens.text.secondary} />
          </Pressable>
        ) : null}
      </View>
      {display ? (
        <ScrollView nestedScrollEnabled style={expanded ? null : { maxHeight: Math.min(440, Math.max(100, height * 0.42)) }}
                    contentContainerStyle={styles.body}>
          <EnrichedMarkdownText markdown={display} markdownStyle={markdownStyle} flavor="github" />
        </ScrollView>
      ) : (
        <Text style={[styles.muted, styles.body]}>{m.pending_plan_empty()}</Text>
      )}
      {choices || path ? (
        <View style={styles.footer}>
          {path ? <Text style={styles.path} selectable numberOfLines={1}>{path}</Text> : null}
          {choices ? (
            <OptionButtons embedded planReview question={question ?? ''} options={options!} interactionId={interactionId}
                           onSelect={onSelect!} onCancel={onCancel!} />
          ) : null}
        </View>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  wrap: {
    backgroundColor: superficie(theme, 0.8),
    borderRadius: theme.base.radius.lg,
    paddingHorizontal: theme.base.space[4],
    paddingTop: theme.base.space[1],
    paddingBottom: theme.base.space[1],
  },
  head: {
    minHeight: 44,
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[2],
  },
  title: { ...theme.type.label, color: theme.tokens.text.secondary, flex: 1 },
  muted: { ...theme.type.label, color: theme.tokens.text.secondary },
  expand: { width: 44, height: 44, alignItems: 'center', justifyContent: 'center', marginRight: -theme.base.space[3] },
  body: { paddingBottom: theme.base.space[4] },
  footer: { gap: theme.base.space[2], paddingTop: theme.base.space[1] },
  path: { ...theme.type.mono, color: theme.tokens.text.secondary, paddingBottom: theme.base.space[2] },
}));
