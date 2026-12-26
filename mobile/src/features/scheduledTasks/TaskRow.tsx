import { memo } from 'react';
import { MenuView } from '@react-native-menu/menu';
import { Pressable, Switch, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { basename, providerName, intlLocale, unreadableTaskDetail, type ScheduledTask, type TaskSchedule, type UnreadableTask } from '@hangar/core';
import { Icon, type IconName } from '../../ui/Icon';
import { useSettingsColors } from '../config/colors';
import { problemText, promptText, webhookScheduleText } from './webhookText';
import * as m from '@hangar/core/src/paraglide/messages';

export const taskWeekdays = () => [m.scheduled_weekday_sun(), m.scheduled_weekday_mon(), m.scheduled_weekday_tue(), m.scheduled_weekday_wed(), m.scheduled_weekday_thu(), m.scheduled_weekday_fri(), m.scheduled_weekday_sat()];
export const taskTime = (at: string, timezone: string) => new Intl.DateTimeFormat(intlLocale(), { dateStyle: 'short', timeStyle: 'short', timeZone: timezone }).format(new Date(at));
export function scheduleText(schedule: TaskSchedule, timezone: string): string {
  if (schedule.kind === 'once') return m.scheduled_schedule_once({ time: taskTime(schedule.at, timezone) });
  if (schedule.kind === 'webhook') return webhookScheduleText(schedule);
  if (schedule.kind === 'interval') return m.scheduled_schedule_interval({ minutes: schedule.minutes });
  const days = taskWeekdays();
  return m.scheduled_schedule_weekly({ days: schedule.weekdays.length === 7 ? m.scheduled_every_day() : schedule.weekdays.map((d) => days[d]).join(', '), time: schedule.time });
}
const STATUS: Record<ScheduledTask['last_status'], () => string> = { never: m.scheduled_status_never, dispatching: m.scheduled_status_dispatching,
  sent: m.scheduled_status_sent, failed: m.scheduled_status_failed, uncertain: m.scheduled_status_uncertain, skipped: m.scheduled_status_skipped };
// Estado de um servidor mais novo aparece cru em vez de derrubar a tela.
export const taskStatus = (task: ScheduledTask) => STATUS[task.last_status]?.() ?? String(task.last_status);

/** Máquina da tarefa, com a etiqueta dela quando houver. */
export type TaskMachine = { id: string; label: string; color: string; icon: IconName };
type TaskAction = (task: ScheduledTask, machine: string) => void;
/** A lista e a novidade usam a mesma linha, inclusive os estados de envio. A ação recebe a tarefa para a lista passar callbacks estáveis. */
export const TaskRow = memo(function TaskRow({ task, timezone, machine, disabled, onEdit, onToggle, onRun, onDelete, onOpen, onDeliveries, onRotate }: {
  task: ScheduledTask; timezone: string; machine?: TaskMachine; disabled?: boolean; onEdit?: TaskAction; onToggle?: TaskAction; onRun?: TaskAction; onDelete?: TaskAction; onOpen?: TaskAction;
  onDeliveries?: TaskAction; onRotate?: TaskAction;
}) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const at = machine?.id ?? '';
  const failed = task.last_status === 'failed' || task.last_status === 'uncertain';
  const webhook = task.schedule.kind === 'webhook';
  const last = webhook ? task.webhook?.last_at && m.scheduled_webhook_last({ time: taskTime(task.webhook.last_at, timezone) })
    : task.last_run_at && m.scheduled_last({ time: taskTime(task.last_run_at, timezone) });
  return <View style={styles.row}>
    <View style={styles.heading}>
      <Pressable accessibilityRole="button" accessibilityLabel={`${m.scheduled_edit()}: ${task.name}`} disabled={disabled || !onEdit} onPress={() => onEdit?.(task, at)} style={styles.nameButton}>
        <Text style={[styles.name, { color: c.text }]}>{task.name}</Text>
      </Pressable>
      <Switch accessibilityLabel={task.enabled ? m.scheduled_pause() : m.scheduled_activate()} value={task.enabled} disabled={disabled || !onToggle} onValueChange={() => onToggle?.(task, at)} />
      <MenuView title={task.name} actions={[
        { id: 'edit', title: m.scheduled_edit(), attributes: { disabled: !!disabled || !onEdit } },
        { id: 'run', title: m.scheduled_run_now(), attributes: { disabled: !!disabled || !onRun } },
        ...(webhook ? [
          { id: 'deliveries', title: m.scheduled_webhook_deliveries(), attributes: { disabled: !!disabled || !onDeliveries } },
          { id: 'rotate', title: m.scheduled_webhook_rotate(), attributes: { disabled: !!disabled || !onRotate } },
        ] : []),
        { id: 'delete', title: m.scheduled_delete(), attributes: { disabled: !!disabled || !onDelete, destructive: true } },
      ]} onPressAction={({ nativeEvent }) => {
        if (disabled) return;
        if (nativeEvent.event === 'edit') onEdit?.(task, at);
        else if (nativeEvent.event === 'run') onRun?.(task, at);
        else if (nativeEvent.event === 'deliveries') onDeliveries?.(task, at);
        else if (nativeEvent.event === 'rotate') onRotate?.(task, at);
        else if (nativeEvent.event === 'delete') onDelete?.(task, at);
      }}>
        <Pressable accessibilityRole="button" accessibilityLabel={`${m.scheduled_actions()}: ${task.name}`} disabled={disabled} style={styles.action}>
          <Icon name="Ellipsis" size={21} color={c.muted} />
        </Pressable>
      </MenuView>
    </View>
    {machine ? <View style={styles.meta}><Icon name={machine.icon} size={14} color={machine.color} /><Text style={[styles.detail, { color: c.muted }]} numberOfLines={1}>{machine.label}</Text></View> : null}
    <Text style={[styles.prompt, { color: c.muted }]} numberOfLines={2}>{webhook ? promptText(task.prompt) : task.prompt}</Text>
    <View style={styles.meta}><Icon name={webhook ? 'Link' : 'Clock'} size={14} color={c.faint} /><Text style={[styles.detail, { color: c.muted }]}>{scheduleText(task.schedule, timezone)}</Text></View>
    {task.visibility === 'hidden' || task.visibility === 'hidden_notify' ? <View style={styles.meta}><Icon name="EyeOff" size={14} color={task.visibility === 'hidden_notify' ? c.accentText : c.faint} /><Text style={[styles.detail, { color: task.visibility === 'hidden_notify' ? c.accentText : c.muted }]}>{task.visibility === 'hidden' ? m.scheduled_badge_hidden() : m.scheduled_badge_hidden_notify()}</Text></View> : null}
    <Text style={[styles.detail, { color: c.faint }]}>{task.target.kind === 'session' ? task.target.name : [task.target.launch.cwd ? basename(task.target.launch.cwd) : m.scheduled_target_new(), task.target.launch.provider ? providerName(task.target.launch.provider) : ''].filter(Boolean).join(' · ')}</Text>
    <Text style={[styles.detail, { color: task.enabled ? c.accentText : c.faint }]}>{!task.enabled ? m.scheduled_status_paused() : task.next_run_at ? m.scheduled_next({ time: taskTime(task.next_run_at, timezone) }) : webhook ? m.scheduled_webhook_waiting() : m.scheduled_not_scheduled()}</Text>
    <Text style={[styles.detail, { color: failed ? theme.tokens.status.error : c.muted }]}>{taskStatus(task)}{last ? ` · ${last}` : ''}</Text>
    {task.webhook?.problem ? <Text style={[styles.detail, { color: theme.tokens.status.error }]}>{problemText(task.webhook.problem)}</Text> : null}
    {task.last_error ? <Text selectable style={[styles.detail, { color: failed ? theme.tokens.status.error : c.muted }]}>{task.last_error}</Text> : null}
    {task.last_session ? <Pressable disabled={!onOpen || disabled} onPress={() => onOpen?.(task, at)} accessibilityRole="button" style={styles.open}>
      <Text style={[styles.detail, { color: c.accentText }]}>{m.scheduled_last_session()}</Text><Icon name="ExternalLink" size={14} color={c.accentText} />
    </Pressable> : null}
  </View>;
});
/** Tarefa que o servidor não consegue ler: diz qual é e por quê, e só oferece apagar. */
export const UnreadableTaskRow = memo(function UnreadableTaskRow({ row, machine, disabled, onDelete }: {
  row: UnreadableTask; machine?: TaskMachine; disabled?: boolean; onDelete: (row: UnreadableTask, machine: string) => void;
}) {
  const c = useSettingsColors();
  return <View style={styles.row}>
    <View style={styles.heading}>
      <View style={styles.nameButton}><Text style={[styles.name, { color: c.text }]}>{m.scheduled_unreadable()}</Text></View>
      <Pressable accessibilityRole="button" accessibilityLabel={`${m.scheduled_delete()}: ${row.name ?? row.id}`} disabled={disabled} onPress={() => onDelete(row, machine?.id ?? '')} style={styles.action}>
        <Icon name="Trash2" size={21} color={c.muted} />
      </Pressable>
    </View>
    {machine ? <View style={styles.meta}><Icon name={machine.icon} size={14} color={machine.color} /><Text style={[styles.detail, { color: c.muted }]} numberOfLines={1}>{machine.label}</Text></View> : null}
    <Text selectable style={[styles.detail, { color: c.muted }]}>{unreadableTaskDetail(row)}</Text>
  </View>;
});
const styles = StyleSheet.create((theme) => ({
  row: { paddingHorizontal: theme.base.space[3], paddingVertical: theme.base.space[3], gap: theme.base.space[1.5], borderTopWidth: 1, borderColor: theme.tokens.border.default },
  heading: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  nameButton: { flex: 1, minHeight: 44, justifyContent: 'center' },
  name: { fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
  action: { minWidth: 44, minHeight: 44, alignItems: 'center', justifyContent: 'center' },
  prompt: { fontSize: theme.base.text.sm }, detail: { fontSize: theme.base.text.xs, flexShrink: 1 },
  meta: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5] },
  open: { minHeight: 44, flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5], alignSelf: 'flex-start' },
}));
