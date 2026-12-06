import { memo, useState } from 'react';
import { Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import Svg, { Circle } from 'react-native-svg';
import { contarTasks, type Task } from '@hangar/core';
import { Icon } from '../ui/Icon';
import { superficie } from '../theme/superficie';
import * as m from '@hangar/core/src/paraglide/messages';

const R = 6;
const CIRC = 2 * Math.PI * R;

// Lista de tarefas do agente no lugar das chamadas TaskCreate/TaskUpdate/TodoWrite (render_tasks do Rust):
// anel de progresso, quanto falta e os passos. O passo em andamento mostra o que o agente diz que
// está fazendo; tocar num passo com descrição abre o texto dele. A lista vem pronta do `foldTasks`.
export const TaskList = memo(function TaskList({ tasks, columns = 1 }: { tasks: Task[]; columns?: number }) {
  const { theme } = useUnistyles();
  const [minimizada, setMinimizada] = useState(false);
  const [abertas, setAbertas] = useState<Record<string, boolean>>({});
  const { feitas, total } = contarTasks(tasks);
  const faltam = total - feitas;
  const rotulo = faltam === 0 ? m.native_tasks_all_done() : faltam === 1 ? m.native_tasks_left_1() : m.native_tasks_left({ n: faltam });
  const cor = faltam === 0 ? theme.tokens.status.success : theme.tokens.accent.base;
  const cols = Math.max(1, Math.min(columns, tasks.length));

  const renderStep = (t: Task, i: number) => {
    // Identidade pela chave da tarefa, nunca só pela posição: uma que sai não passa o estado aberto para a vizinha.
    const k = t.id || `novo-${i}`;
    const ativa = t.status === 'in_progress';
    const completed = t.status === 'completed';
    const skipped = t.status === 'skipped';
    const failed = t.status === 'failed';
    const titulo = t.subject || m.native_tasks_untitled();
    const mostrado = ativa && t.activeForm ? t.activeForm : titulo;
    const estado = completed ? m.native_tasks_completed()
      : skipped ? m.native_tasks_skipped()
      : failed ? m.native_tasks_failed()
      : ativa ? m.native_tasks_in_progress()
      : m.native_tasks_pending();
    const iconName = completed ? 'CircleCheck' : skipped ? 'Minus' : failed ? 'CircleX' : ativa ? 'LoaderCircle' : 'CircleDashed';
    const iconColor = completed ? theme.tokens.status.success : failed ? theme.tokens.status.warning : ativa ? theme.tokens.accent.base : theme.tokens.text.muted;
    const textColor = completed || skipped ? theme.tokens.text.secondary : failed ? theme.tokens.status.warning : ativa ? theme.tokens.accent.base : theme.tokens.text.primary;
    const aberta = !!abertas[k] && !!t.description;
    return (
      <View key={k} style={cols > 1 ? styles.cell : undefined}>
        <Pressable
          onPress={t.description ? () => setAbertas((a) => ({ ...a, [k]: !a[k] })) : undefined}
          accessibilityRole={t.description ? 'button' : undefined}
          accessibilityLabel={`${titulo}: ${estado}`}
          accessibilityState={t.description ? { expanded: aberta } : undefined}
          style={({ pressed }) => [
            styles.passo,
            ativa && { backgroundColor: theme.tokens.accent.dim },
            pressed && !!t.description && { backgroundColor: theme.tokens.bg.hover },
          ]}
        >
          <Icon name={iconName} size={14} color={iconColor} />
          <Text
            style={[styles.titulo, { color: textColor }, skipped && styles.skipped]}
            numberOfLines={1}
          >
            {mostrado}
          </Text>
        </Pressable>
        {aberta ? <Text style={[styles.descricao, { color: theme.tokens.text.secondary }]}>{t.description}</Text> : null}
      </View>
    );
  };

  const rows: Task[][] = [];
  if (!minimizada && cols > 1) {
    for (let i = 0; i < tasks.length; i += cols) rows.push(tasks.slice(i, i + cols));
  }

  return (
    <View style={[styles.box, { borderColor: theme.tokens.border.subtle, backgroundColor: superficie(theme, 0.8) }]}>
      <View style={styles.head}>
        <Svg width={16} height={16} viewBox="0 0 16 16" accessibilityLabel={`${feitas}/${total}`}>
          <Circle cx={8} cy={8} r={R} fill="none" stroke={theme.tokens.border.default} strokeWidth={2.5} />
          <Circle
            cx={8}
            cy={8}
            r={R}
            fill="none"
            stroke={cor}
            strokeWidth={2.5}
            strokeLinecap="round"
            strokeDasharray={CIRC}
            strokeDashoffset={CIRC * (1 - feitas / Math.max(1, total))}
            transform="rotate(-90 8 8)"
          />
        </Svg>
        <Text style={[styles.rotulo, { color: theme.tokens.text.primary }]} numberOfLines={1}>{rotulo}</Text>
        <Pressable
          onPress={() => setMinimizada((v) => !v)}
          hitSlop={12}
          accessibilityRole="button"
          accessibilityLabel={minimizada ? m.native_tasks_expand() : m.native_tasks_minimize()}
          accessibilityState={{ expanded: !minimizada }}
          style={({ pressed }) => [styles.min, pressed && { backgroundColor: theme.tokens.bg.hover }]}
        >
          <Icon name={minimizada ? 'ChevronDown' : 'Minus'} size={14} color={theme.tokens.text.secondary} />
        </Pressable>
      </View>
      {!minimizada ? (
        <View style={styles.passos}>
          {cols <= 1 ? tasks.map(renderStep) : rows.map((chunk, r) => (
            <View key={`row-${r}`} style={styles.gridRow}>
              {chunk.map((t, c) => renderStep(t, r * cols + c))}
              {chunk.length < cols ? Array.from({ length: cols - chunk.length }, (_, p) => (
                <View key={`pad-${p}`} style={styles.cell} />
              )) : null}
            </View>
          ))}
        </View>
      ) : null}
    </View>
  );
});

const styles = StyleSheet.create((theme) => ({
  box: {
    alignSelf: 'stretch',
    marginVertical: theme.base.space[1.5],
    gap: theme.base.space[1.5],
    paddingHorizontal: theme.base.space[3],
    paddingVertical: theme.base.space[2],
    borderRadius: theme.base.radius.md,
    borderWidth: 1,
  },
  head: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2] },
  rotulo: { flex: 1, minWidth: 0, fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  min: { width: 24, height: 24, borderRadius: theme.base.radius.sm, alignItems: 'center', justifyContent: 'center' },
  passos: { gap: theme.base.space[0.5] },
  gridRow: { flexDirection: 'row', alignItems: 'flex-start', gap: theme.base.space[2] },
  cell: { flex: 1, minWidth: 0 },
  passo: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], minHeight: 32, paddingHorizontal: theme.base.space[1.5], borderRadius: theme.base.radius.sm },
  titulo: { flex: 1, minWidth: 0, fontSize: theme.base.text.sm },
  skipped: { textDecorationLine: 'line-through' },
  descricao: { paddingLeft: theme.base.space[6], paddingRight: theme.base.space[1.5], paddingBottom: theme.base.space[1], fontSize: theme.base.text.xs, lineHeight: 18 },
}));
