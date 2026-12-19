import { useEffect, useState } from 'react';
import { Text, TextInput, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import type { AssistantCard } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { superficie } from '../../theme/superficie';
import { Icon } from '../../ui/Icon';
import { useSettingsColors, withAlpha } from '../config/colors';
import { Button } from './AssistantPageParts';
import type { CardHandlers } from './AssistantMessage';

/** O cartão de ação do Hangar que cria PM pelo `ppc help-pm` do servidor. */
export const isHelpCreate = (card: AssistantCard) => card.type === 'action' && card.integration === 'Hangar' && card.tool === 'help_create';

/** O responsável como a pessoa lê: "eu" é ela; sem nenhum (ou "triagem") a PM cai na Triagem. */
export function helpAssignee(value: string): string {
  const v = value.trim().toLowerCase();
  return v === 'eu' ? m.assistant_help_me() : !v || v === 'triagem' ? m.assistant_help_triage() : value.trim();
}

/** "Criar PM no Help": projeto, tipo e responsável em cima; título e descrição em citação, com Editar (os dois viram campo),
 * Dispensar e Criar PM. Tudo o que vai para o Help está à vista. Enviado, sai da conversa: o registro "PM criada" fica no lugar. */
export function HelpCard({ card, busy, handlers, status, statusColor }: {
  card: AssistantCard; busy: boolean; handlers: CardHandlers; status?: string; statusColor: string;
}) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const [draft, setEdit] = useState<{ title: string; body: string } | null>(null);
  // O cartão que deixou de estar aberto (aprovado, oculto, enviado noutra tela) larga o rascunho.
  useEffect(() => { if (card.state !== 'open') setEdit(null); }, [card.state]);
  if (card.type !== 'action' || card.state === 'sent') return null;
  const edit = card.state === 'open' ? draft : null;
  const args = (card.arguments ?? {}) as Record<string, unknown>;
  const str = (k: string) => (typeof args[k] === 'string' ? (args[k] as string).trim() : '');
  const onEdit = handlers.pending?.onEditCard;
  const save = async () => {
    if (edit && onEdit && await onEdit(card, edit.body.trim(), edit.title.trim())) setEdit(null);
  };
  const field = (label: string, value: string) => <View style={[styles.field, { borderColor: c.border }]}>
    <Text style={styles.fieldLabel}>{label}</Text>
    <Text style={styles.fieldValue} numberOfLines={1}>{value}</Text>
  </View>;
  return <View style={[styles.card, { borderColor: c.border, backgroundColor: superficie(theme) }]}>
    <View style={styles.head}>
      <View style={[styles.tile, { borderColor: c.borderStrong, backgroundColor: withAlpha(theme.tokens.text.primary, 0.04) }]}>
        <Icon name="Ticket" size={16} color={theme.tokens.accent.base} />
      </View>
      <Text style={styles.title} accessibilityRole="header">{m.assistant_help_title()}</Text>
    </View>
    <View style={styles.fields}>
      {field(m.assistant_help_project(), 'PM')}
      {field(m.assistant_help_kind(), str('tipo'))}
      {field(m.assistant_help_assignee(), helpAssignee(str('responsavel')))}
      {/* Versão e equipe só quando vão no pedido: o cartão mostra tudo o que sai para o Help. */}
      {str('versoes') || args.sem_versao === true ? field(m.assistant_help_version(), str('versoes') || m.assistant_help_no_version()) : null}
      {str('equipe') ? field(m.assistant_help_team(), str('equipe')) : null}
    </View>
    <View style={[styles.quote, { borderLeftColor: c.borderStrong }]}>
      {edit ? <>
        <TextInput value={edit.title} onChangeText={(title) => setEdit((e) => e && { ...e, title })} accessibilityLabel={m.assistant_help_title_field()}
          style={[styles.input, { borderColor: c.borderStrong }]} />
        <TextInput multiline value={edit.body} onChangeText={(body) => setEdit((e) => e && { ...e, body })} accessibilityLabel={m.assistant_help_body()}
          style={[styles.input, styles.bodyInput, { borderColor: c.borderStrong }]} />
      </> : <>
        <Text selectable style={styles.pmTitle}>{str('titulo')}</Text>
        <Text selectable style={styles.body}>{str('body')}</Text>
      </>}
    </View>
    {card.state === 'open' ? <View style={styles.actions}>
      {edit ? <>
        <Button kind="ghost" label={m.comum_cancelar()} onPress={() => setEdit(null)} disabled={busy} />
        <Button kind="primary" label={m.assistant_help_save()} busy={busy} disabled={!edit.title.trim() || !edit.body.trim()} onPress={() => void save()} />
      </> : <>
        {onEdit ? <Button kind="ghost" label={m.assistant_help_edit()} disabled={busy}
          onPress={() => setEdit({ title: str('titulo'), body: str('body') })} /> : null}
        <Button kind="ghost" label={m.assistant_help_dismiss()} disabled={busy} onPress={() => handlers.onHide(card)} />
        <Button kind="primary" label={m.assistant_help_create()} busy={busy}
          onPress={() => handlers.onApprove(card)} />
      </>}
    </View> : status ? <Text selectable accessibilityLiveRegion="polite" style={[styles.status, { color: statusColor }]}>{status}</Text> : null}
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  card: { alignSelf: 'stretch', borderWidth: 1, borderRadius: theme.base.radius.lg, padding: theme.base.space[3], gap: theme.base.space[2] },
  head: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  tile: { width: 30, height: 30, borderRadius: theme.base.radius.sm, borderWidth: 1, alignItems: 'center', justifyContent: 'center' },
  title: { flex: 1, fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  fields: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[2] },
  field: { flexGrow: 1, flexBasis: 90, borderWidth: 1, borderRadius: theme.base.radius.md, paddingHorizontal: theme.base.space[2], paddingVertical: theme.base.space[1.5] },
  fieldLabel: { fontSize: theme.base.text.xxs, color: theme.tokens.text.muted },
  fieldValue: { fontSize: theme.base.text.sm, color: theme.tokens.text.primary },
  quote: { borderLeftWidth: 2, paddingLeft: theme.base.space[2], gap: theme.base.space[1] },
  pmTitle: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  body: { fontSize: theme.base.text.sm, color: theme.tokens.text.secondary },
  input: { fontSize: theme.base.text.sm, color: theme.tokens.text.primary, borderWidth: 1, borderRadius: theme.base.radius.sm, padding: theme.base.space[2] },
  bodyInput: { minHeight: 88, textAlignVertical: 'top' },
  actions: { flexDirection: 'row', justifyContent: 'flex-end', flexWrap: 'wrap', gap: theme.base.space[2] },
  status: { fontSize: theme.base.text.xxs },
}));
