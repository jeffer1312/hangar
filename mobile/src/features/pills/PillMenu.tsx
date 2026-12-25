import { ActivityIndicator, Pressable, ScrollView, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import type { ModelOffer } from '@hangar/core';
import { Sheet } from '../../ui/Sheet';
import * as m from '@hangar/core/src/paraglide/messages';
import { superficie } from '../../theme/superficie';

export interface PillMenuItem {
  label: string;
  /** Valor que vai para a API quando o rótulo é traduzido; sem ele, o próprio rótulo. */
  id?: string;
  hint?: string;
  selected?: boolean;
  /** Níveis de raciocínio do modelo, quando o servidor os diz. */
  efforts?: string[];
  /** OpenCode: o provedor do modelo, que vira o grupo dele na lista, e se é de graça. */
  provider?: string;
  free?: boolean;
  offer?: ModelOffer | null;
  /** Motivo de não poder escolher (modo só da criação); a linha aparece apagada e sem toque. */
  unavailable?: string;
}

interface Props {
  open: boolean;
  onClose: () => void;
  items: PillMenuItem[];
  loading?: boolean;
  error?: string | null;
  onRetry?: () => void;
  onSelect: (item: PillMenuItem) => void;
  title?: string;
  /** Aviso que não impede escolher (troca recusada, leitura que mexeu no modo): fica acima da lista. */
  notice?: string | null;
  emptyText?: string;
}

export function PillMenu({ open, onClose, items, loading, error, onRetry, onSelect, title, notice, emptyText }: Props) {
  const { theme } = useUnistyles();

  return (
    <Sheet open={open} sizes={['auto']} onDismiss={onClose}>
      <View style={styles.sheet}>
        {title ? <Text style={[styles.title, { color: theme.tokens.text.primary }]}>{title}</Text> : null}
        {notice && !loading && !error ? (
          <Text style={[styles.err, { color: theme.tokens.status.error }]} accessibilityRole="alert">{notice}</Text>
        ) : null}
        {loading ? (
          <View style={styles.center}>
            <ActivityIndicator color={theme.tokens.text.secondary} />
            <Text style={[styles.muted, { color: theme.tokens.text.muted }]}>{m.comum_carregando()}</Text>
          </View>
        ) : error ? (
          <View style={styles.center}>
            <Text style={[styles.err, { color: theme.tokens.status.error }]}>{error}</Text>
            {onRetry ? (
              <Pressable onPress={onRetry} style={[styles.retryBtn, { borderColor: theme.tokens.border.subtle }]}>
                <Text style={[styles.retryText, { color: theme.tokens.accent.base }]}>{m.lista_tentar_novamente()}</Text>
              </Pressable>
            ) : null}
          </View>
        ) : items.length === 0 ? (
          <View style={styles.center}>
            <Text style={[styles.muted, { color: theme.tokens.text.muted }]}>{emptyText ?? m.comum_nenhum_modelo()}</Text>
          </View>
        ) : (
          <ScrollView style={styles.list} contentContainerStyle={styles.listContent}>
            {items.map((it, idx) => (
              <Pressable
                key={`${it.label}-${idx}-${it.hint ?? ''}`}
                onPress={() => onSelect(it)}
                disabled={!!it.unavailable}
                style={[styles.row, it.selected && { backgroundColor: superficie(theme, 0.8) }]}
                accessibilityRole="button"
                accessibilityState={{ selected: !!it.selected, disabled: !!it.unavailable }}
              >
                <View style={styles.rowText}>
                  <Text style={[styles.label, { color: it.unavailable ? theme.tokens.text.muted : theme.tokens.text.primary }]} numberOfLines={1}>
                    {it.label}
                  </Text>
                  {it.hint || it.unavailable ? (
                    <Text style={[styles.hint, { color: theme.tokens.text.muted }]} numberOfLines={2}>
                      {it.unavailable ?? it.hint}
                    </Text>
                  ) : null}
                </View>
                {it.selected ? (
                  <Text style={[styles.tick, { color: theme.tokens.accent.base }]}>✓</Text>
                ) : null}
              </Pressable>
            ))}
          </ScrollView>
        )}
        <Pressable onPress={onClose} style={[styles.closeBtn, { borderColor: theme.tokens.border.subtle }]}>
          <Text style={[styles.closeText, { color: theme.tokens.text.secondary }]}>{m.sessao_fechar()}</Text>
        </Pressable>
      </View>
    </Sheet>
  );
}

const styles = StyleSheet.create((theme) => ({
  sheet: {
    padding: theme.base.space[2],
    gap: theme.base.space[2],
  },
  title: {
    fontSize: theme.base.text.sm,
    fontWeight: theme.base.weight.semibold,
    textAlign: 'center',
  },
  center: {
    alignItems: 'center',
    gap: theme.base.space[2],
    paddingVertical: theme.base.space[4],
  },
  muted: {
    fontSize: theme.base.text.sm,
    textAlign: 'center',
  },
  err: {
    fontSize: theme.base.text.sm,
    textAlign: 'center',
  },
  retryBtn: {
    marginTop: theme.base.space[1],
    paddingHorizontal: theme.base.space[3],
    paddingVertical: theme.base.space[2],
    borderRadius: theme.base.radius.full,
    borderWidth: 1,
  },
  retryText: {
    fontSize: theme.base.text.sm,
    fontWeight: theme.base.weight.semibold,
  },
  list: {
    maxHeight: 320,
  },
  listContent: {
    gap: theme.base.space[0.5],
  },
  row: {
    minHeight: 44,
    flexDirection: 'row',
    alignItems: 'center',
    paddingHorizontal: theme.base.space[2],
    borderRadius: theme.base.radius.md,
    gap: theme.base.space[2],
  },
  rowText: {
    flex: 1,
    gap: theme.base.space[0.5],
  },
  label: {
    fontSize: theme.base.text.sm,
    fontWeight: theme.base.weight.medium,
  },
  hint: {
    fontSize: theme.base.text.xs,
  },
  tick: {
    fontSize: theme.base.text.sm,
    fontWeight: theme.base.weight.bold,
  },
  closeBtn: {
    marginTop: theme.base.space[1],
    alignSelf: 'center',
    paddingHorizontal: theme.base.space[4],
    paddingVertical: theme.base.space[2],
    borderRadius: theme.base.radius.full,
    borderWidth: 1,
  },
  closeText: {
    fontSize: theme.base.text.sm,
  },
}));
