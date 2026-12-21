import { useContext } from 'react';
import { Text, View } from 'react-native';
import { useReducedMotion } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import * as m from '@hangar/core/src/paraglide/messages';
import { Icon } from '../../ui/Icon';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { superficie } from '../../theme/superficie';
import { useScriptStep } from './scriptStep';

const CYCLE = 7;
const OPEN_AT = 2.4;
const CLOSE_AT = 5.8;
const STEPS = [OPEN_AT, CLOSE_AT];
const STILL = OPEN_AT + 0.1;

export function NewCoordinationAnimation({ width }: { width: number }) {
  const { theme } = useUnistyles();
  const reduced = useReducedMotion();
  const paused = useContext(WorkingMarkPaused);
  const t = useScriptStep(STEPS, CYCLE, STILL, reduced || paused);
  const open = t >= OPEN_AT && t < CLOSE_AT;
  const childName = m.news_coord_sample_child_name();

  return (
    <View
      style={[styles.stage, { width }]}
      pointerEvents="none"
      accessibilityElementsHidden
      importantForAccessibility="no-hide-descendants"
    >
      <View style={styles.reply}>
        <Text style={styles.replyText} numberOfLines={2}>{m.news_coord_sample_final()}</Text>
      </View>
      {open ? (
        <View style={styles.sheet}>
          <View style={styles.head}>
            <Icon name="Users" size={14} color={theme.tokens.text.secondary} />
            <Text style={styles.title}>{m.coord_panel_title()}</Text>
          </View>
          <View style={styles.card}>
            <Text style={[styles.dir, { color: theme.tokens.accent.base }]}>
              {m.coord_panel_dir_from_child({ name: childName })}
            </Text>
            <Text style={styles.body} numberOfLines={1}>{m.news_coord_sample_child()}</Text>
          </View>
          <View style={styles.card}>
            <Text style={[styles.dir, { color: theme.tokens.text.muted }]}>{m.coord_panel_dir_internal()}</Text>
            <Text style={styles.body} numberOfLines={1}>{m.news_coord_sample_internal()}</Text>
          </View>
        </View>
      ) : (
        <View style={styles.pillWrap}>
          <View style={styles.pill}>
            <Icon name="Users" size={13} color={theme.tokens.text.secondary} />
            <View style={[styles.dot, { backgroundColor: theme.tokens.accent.base }]} />
            <Text style={styles.pillText}>
              {`${m.coord_pill_children_many({ n: '2' })} · ${m.coord_pill_messages_many({ n: '3' })}`}
            </Text>
          </View>
        </View>
      )}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  stage: {
    height: 220,
    padding: theme.base.space[3],
    borderRadius: theme.base.radius.md,
    borderWidth: 1,
    borderColor: theme.tokens.border.default,
    backgroundColor: superficie(theme, 0.6),
    overflow: 'hidden',
  },
  reply: {
    padding: theme.base.space[2],
    borderRadius: theme.base.radius.md,
    borderWidth: 1,
    borderColor: theme.tokens.border.subtle,
    backgroundColor: theme.tokens.bg.elevated,
  },
  replyText: {
    ...theme.type.label,
    color: theme.tokens.text.primary,
  },
  pillWrap: {
    position: 'absolute',
    left: theme.base.space[3],
    bottom: theme.base.space[3],
  },
  pill: {
    height: 32,
    borderRadius: theme.base.radius.full,
    borderWidth: 1,
    borderColor: theme.tokens.border.default,
    backgroundColor: theme.tokens.bg.elevated,
    paddingHorizontal: theme.base.space[3],
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[1.5],
  },
  dot: {
    width: 7,
    height: 7,
    borderRadius: theme.base.radius.full,
  },
  pillText: {
    ...theme.type.caption,
    color: theme.tokens.text.primary,
    fontWeight: theme.base.weight.medium,
  },
  sheet: {
    position: 'absolute',
    left: 0,
    right: 0,
    bottom: 0,
    padding: theme.base.space[3],
    gap: theme.base.space[2],
    borderTopLeftRadius: theme.base.radius.lg,
    borderTopRightRadius: theme.base.radius.lg,
    borderWidth: 1,
    borderColor: theme.tokens.border.default,
    backgroundColor: theme.tokens.bg.elevated,
  },
  head: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[1.5],
  },
  title: {
    ...theme.type.label,
    color: theme.tokens.text.primary,
    fontWeight: theme.base.weight.semibold,
  },
  card: {
    padding: theme.base.space[2],
    borderRadius: theme.base.radius.sm,
    borderWidth: 1,
    borderColor: theme.tokens.border.subtle,
    backgroundColor: superficie(theme, 0.7),
    gap: theme.base.space[0.5],
  },
  dir: {
    ...theme.type.badge,
    fontWeight: theme.base.weight.semibold,
  },
  body: {
    ...theme.type.caption,
    color: theme.tokens.text.primary,
  },
}));
