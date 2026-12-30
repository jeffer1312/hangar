import { useEffect, useRef, useState, type ReactNode } from 'react';
import { Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import type { VaultRequest } from '@hangar/core';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { useSettingsColors, withAlpha } from '../config/colors';
import { parseVaultOrigin, vaultSubIcon, vaultUseLabel } from './requestFormat';
import { VaultEmblem, VaultOriginPill, VaultPillButton } from './VaultPasskeyParts';
import * as m from '@hangar/core/src/paraglide/messages';

const COPY_HIT_SLOP = { top: 14, bottom: 14, left: 10, right: 10 };

/** Cartão de aprovação de uso no estilo iOS Passkey (A1). `allowPressed` e `compact`: usados na animação da novidade. */
export function VaultApprovalRows({
  request,
  busy,
  confirmed,
  ownerLabel,
  ownerMachineId,
  notice,
  allowPressed,
  compact = false,
  onCopyTarget,
  onAllow,
  onDeny,
}: {
  request: Pick<VaultRequest, 'entry_name' | 'origin' | 'use' | 'target' | 'reason' | 'whole_turn'>;
  busy?: boolean;
  confirmed?: boolean;
  /** Nome da máquina dona do cofre; só aparece no cartão quando difere da máquina da sessão. */
  ownerLabel?: string;
  /** Identificador canônico da máquina dona (comparado com o prefixo de `origin` antes do rótulo). */
  ownerMachineId?: string;
  notice?: ReactNode;
  allowPressed?: boolean;
  compact?: boolean;
  onCopyTarget?: (target: string) => Promise<unknown> | void;
  onAllow: () => void;
  onDeny: () => void;
}) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const [copied, setCopied] = useState(false);
  const copyTimer = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => () => { if (copyTimer.current) clearTimeout(copyTimer.current); }, []);

  const { machine, session } = parseVaultOrigin(request.origin);
  const subIcon = vaultSubIcon({ kind: 'approve', use: request.use });
  const useLabel = vaultUseLabel(request.use);
  const isExec = request.use === 'exec' || (!request.use && !!request.target);
  const isFill = request.use === 'fill';
  const sameMachine = !!machine && (machine === ownerLabel || (!!ownerMachineId && machine === ownerMachineId));
  const showDifferentOwner = !!ownerLabel && !!machine && !sameMachine;

  const copyCommand = async () => {
    if (!request.target || !onCopyTarget) return;
    try {
      const ok = await onCopyTarget(request.target);
      if (ok === false) {
        haptic.error();
        return;
      }
      haptic.selection();
      setCopied(true);
      if (copyTimer.current) clearTimeout(copyTimer.current);
      copyTimer.current = setTimeout(() => setCopied(false), 1500);
    } catch {
      haptic.error();
    }
  };

  return (
    <View style={styles.root}>
      <View style={[styles.hero, compact ? styles.heroCompact : null]}>
        <VaultEmblem size={compact ? 'md' : 'lg'} subIcon={subIcon} />
        <Text accessibilityRole="header" style={[styles.title, compact ? styles.titleCompact : null, { color: c.text }]}>
          {request.entry_name ?? '?'}
        </Text>
        <VaultOriginPill session={session} machine={machine} />
      </View>

      <View style={[styles.concentricCard, { backgroundColor: theme.tokens.fillSubtle, borderColor: c.border }]}>
        {useLabel ? (
          <View style={styles.cardHead}>
            <View style={styles.cardHeadLeft}>
              <Icon name={subIcon} size={13} color={c.muted} />
              <Text style={[styles.cardHeadLabel, { color: c.muted }]}>{useLabel}</Text>
            </View>
            {isExec && request.target && onCopyTarget && !compact ? (
              <Pressable
                accessibilityRole="button"
                accessibilityLabel={copied ? m.vault_app_copied_short() : m.vault_app_copy_command()}
                hitSlop={COPY_HIT_SLOP}
                onPress={() => void copyCommand()}
                style={[
                  styles.copyChip,
                  copied ? { backgroundColor: withAlpha(theme.tokens.status.success, 0.14) } : null,
                ]}
              >
                <Icon
                  name={copied ? 'Check' : 'Copy'}
                  size={12}
                  color={copied ? theme.tokens.status.success : c.accentText}
                />
                <Text style={[styles.copyLabel, { color: copied ? theme.tokens.status.success : c.accentText }]}>
                  {copied ? m.vault_app_copied_short() : m.vault_app_copy_command()}
                </Text>
              </Pressable>
            ) : null}
          </View>
        ) : null}

        {request.target ? (
          <View style={[styles.innerSurface, { backgroundColor: c.inset, borderColor: c.border }]}>
            {isFill ? (
              <View style={styles.domainRow}>
                <View style={[styles.domainIcon, { backgroundColor: withAlpha(theme.tokens.status.success, 0.14) }]}>
                  <Icon name="Lock" size={16} color={theme.tokens.status.success} />
                </View>
                <View style={styles.domainTexts}>
                  <Text selectable style={[styles.domainHost, { color: c.text }]}>{request.target}</Text>
                  <Text style={[styles.domainSub, { color: c.faint }]}>{m.vault_app_fill_subtitle()}</Text>
                </View>
              </View>
            ) : request.use === 'file' ? (
              <View style={styles.domainRow}>
                <View style={[styles.domainIcon, { backgroundColor: c.accentDim }]}>
                  <Icon name="FileText" size={16} color={c.accentText} />
                </View>
                <View style={styles.domainTexts}>
                  <Text selectable style={[styles.fileTarget, { color: c.text }]}>{request.target}</Text>
                  <Text style={[styles.domainSub, { color: c.faint }]}>{m.vault_app_file_subtitle()}</Text>
                </View>
              </View>
            ) : (
              <Text selectable style={[styles.commandText, { color: c.text }]}>
                <Text style={{ color: c.accentText }}>$ </Text>
                {request.target}
              </Text>
            )}
          </View>
        ) : null}

        {request.reason ? (
          <Text selectable style={[styles.reasonText, { color: c.muted }]}>{request.reason}</Text>
        ) : null}

        {request.whole_turn ? (
          <Text style={[styles.reasonText, { color: c.muted }]}>{m.vault_app_whole_turn()}</Text>
        ) : null}

        {showDifferentOwner ? (
          <View style={styles.ownerNote}>
            <Icon name="Server" size={12} color={c.faint} />
            <Text style={[styles.ownerNoteText, { color: c.faint }]}>
              {m.vault_app_owner_stored_in({ owner: ownerLabel })}
            </Text>
          </View>
        ) : null}
      </View>

      {notice}

      <View style={styles.actions}>
        <VaultPillButton
          label={m.vault_app_allow_action()}
          confirmedLabel={m.vault_app_allowed()}
          icon="Check"
          variant="primary"
          busy={busy}
          confirmed={confirmed}
          pressedVisual={allowPressed}
          onPress={onAllow}
        />
        <VaultPillButton
          label={m.vault_app_deny()}
          variant="tonalDanger"
          disabled={busy || confirmed}
          onPress={onDeny}
        />
      </View>
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  root: { gap: theme.base.space[3] },
  hero: { alignItems: 'center', gap: theme.base.space[2], paddingBottom: theme.base.space[1] },
  heroCompact: { gap: theme.base.space[1.5], paddingBottom: 0 },
  title: {
    fontSize: theme.base.text.xl,
    fontWeight: theme.base.weight.bold,
    textAlign: 'center',
  },
  titleCompact: { fontSize: theme.base.text.lg },
  concentricCard: {
    borderRadius: theme.base.radius.lg,
    borderCurve: 'continuous',
    borderWidth: 1,
    padding: theme.base.space[1.5],
    gap: theme.base.space[1.5],
  },
  cardHead: {
    flexDirection: 'row',
    alignItems: 'center',
    justifyContent: 'space-between',
    paddingHorizontal: theme.base.space[2],
    paddingTop: theme.base.space[1],
  },
  cardHeadLeft: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5], flexShrink: 1 },
  cardHeadLabel: { fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.semibold },
  copyChip: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[1],
    paddingVertical: theme.base.space[0.5],
    paddingHorizontal: theme.base.space[1.5],
    borderRadius: theme.base.radius.sm,
  },
  copyLabel: { fontSize: theme.base.text.xxs, fontWeight: theme.base.weight.semibold },
  innerSurface: {
    borderRadius: theme.base.radius.md,
    borderCurve: 'continuous',
    borderWidth: 1,
    paddingVertical: theme.base.space[3],
    paddingHorizontal: theme.base.space[3],
  },
  commandText: {
    fontFamily: theme.base.fontMono,
    fontSize: theme.base.text.xs,
    lineHeight: 20,
  },
  domainRow: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  domainIcon: {
    width: 32,
    height: 32,
    borderRadius: theme.base.radius.sm,
    alignItems: 'center',
    justifyContent: 'center',
    flexShrink: 0,
  },
  domainTexts: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  domainHost: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  fileTarget: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
  domainSub: { fontSize: theme.base.text.xxs },
  reasonText: {
    fontSize: theme.base.text.xs,
    lineHeight: 20,
    paddingHorizontal: theme.base.space[2],
    paddingVertical: theme.base.space[1],
  },
  ownerNote: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[1.5],
    paddingHorizontal: theme.base.space[2],
    paddingBottom: theme.base.space[1],
  },
  ownerNoteText: { fontSize: theme.base.text.xxs },
  actions: { gap: theme.base.space[2], paddingTop: theme.base.space[1] },
}));
