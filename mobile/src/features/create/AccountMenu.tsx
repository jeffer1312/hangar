import type { ReactNode } from 'react';
import { Text, View } from 'react-native';
import Animated, { useAnimatedStyle } from 'react-native-reanimated';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { resumoCota, type CotaContaResumo } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { haptic } from '../../ui/haptics';
import { ProviderGlyph } from '../../ui/ProviderGlyph';
import { IN_OUT, useTo } from '../mainMachine/Stage';
import { WEEK_ALERT_PCT } from '../usage/weekAlert';
import { ChoiceCard, ChoiceCards, ChoiceScroll, ChoiceTitle, choiceText } from './ChoiceParts';
import { AccountStage, FILL_MS, fillDelay } from './ChoiceStage';

export interface AccountEntry {
  id: string;
  title: string;
  on: boolean;
  disabled?: boolean;
  /** Etiqueta da conta, como na lista de sessões. */
  leading?: ReactNode;
  /** A ativa no servidor: leva a marca "atual". */
  current?: boolean;
  /** E-mail ou situação do login. */
  detail?: string;
  /** Todas as janelas, com a renovação; vazio sem leitura. */
  quota: string;
  /** Quanto da semana já foi usado; `null` sem leitura. */
  week: number | null;
}

/** O que a linha mostra da leitura de uso da conta. A janela de um modelo só não é a semana da conta. */
export function accountQuota(quota: CotaContaResumo | undefined, now: number): Pick<AccountEntry, 'quota' | 'week'> {
  const week = quota?.estado === 'lida' ? quota.janelas.find((one) => one.rotulo === '7d' && !one.por_modelo)?.pct : undefined;
  return { quota: resumoCota(quota, now), week: typeof week === 'number' && Number.isFinite(week) ? week : null };
}

/** O menu de contas da conversa nova, igual para todo agente que tem conta a escolher. `note`: cota esgotada ou troca automática. */
export function AccountMenu({ provider, accounts, note, onPick }: { provider: string; accounts: AccountEntry[]; note?: string; onPick: (id: string) => void }) {
  const { theme } = useUnistyles();
  const tone = (week: number | null) => (week ?? 0) >= WEEK_ALERT_PCT ? theme.tokens.status.warning : theme.tokens.status.success;
  const glyph = (lit: boolean) => <ProviderGlyph provider={provider} size={23} inline color={lit ? theme.ink.onAction : undefined} />;
  return <ChoiceScroll>
    <AccountStage active={accounts.find(({ on }) => on)?.id ?? ''} accounts={accounts.map(({ id, week }) => ({ id, glyph, week, color: tone(week) }))} />
    <ChoiceTitle title={m.new_chat_account_title()} body={m.new_chat_account_body()} />
    <ChoiceCards>
      {note ? <Text accessibilityRole="alert" style={[choiceText.warn, styles.note]}>{note}</Text> : null}
      {accounts.map(({ id, title, on, disabled, leading, current, detail, quota, week }, index) => {
        const usage = quota || m.new_chat_account_unread();
        return <ChoiceCard key={id} on={on} disabled={disabled} label={title} hint={[current ? m.switcher_atual() : '', detail, usage].filter(Boolean).join(' · ')} leading={leading}
          title={<>{title}{current ? <Text style={choiceText.note}>{` ${m.switcher_atual()}`}</Text> : null}</>} onPress={() => { haptic.selection(); onPick(id); }}>
          {detail ? <Text numberOfLines={1} style={choiceText.detail}>{detail}</Text> : null}
          <View style={styles.usage}>
            {week !== null ? <WeekBar week={week} color={tone(week)} order={index} /> : null}
            <Text style={[choiceText.detail, styles.usageText]}>{usage}</Text>
          </View>
        </ChoiceCard>;
      })}
    </ChoiceCards>
  </ChoiceScroll>;
}

const BAR = 44;

function WeekBar({ week, color, order }: { week: number; color: string; order: number }) {
  const fill = useTo(1, FILL_MS, fillDelay(order), IN_OUT);
  const width = BAR * Math.min(100, Math.max(0, week)) / 100;
  const grown = useAnimatedStyle(() => ({ transform: [{ scaleX: fill.value }] }));
  return <View style={styles.barLine}><View style={styles.bar}><Animated.View style={[styles.barFill, { width, backgroundColor: color }, grown]} /></View></View>;
}

const styles = StyleSheet.create((theme) => ({
  note: { textAlign: 'center', marginBottom: theme.base.space[3] },
  usage: { flexDirection: 'row', alignItems: 'flex-start', gap: theme.base.space[2] },
  usageText: { flex: 1, minWidth: 0 },
  // A altura da primeira linha do texto: a barra fica no meio dela quando ele quebra.
  barLine: { height: 18, justifyContent: 'center' },
  bar: { width: BAR, height: 5, borderRadius: theme.base.radius.full, overflow: 'hidden', backgroundColor: theme.tokens.border.strong },
  barFill: { height: '100%', borderRadius: theme.base.radius.full, transformOrigin: 'left' },
}));
