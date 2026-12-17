import { Pressable, Text, View } from 'react-native';
import { Image } from 'expo-image';
import { useRouter } from 'expo-router';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { machineLabel, providerName, type AssistantDoneAction, type AssistantDoneKind, type AssistantMessage } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { superficie } from '../../theme/superficie';
import { Icon, type IconName } from '../../ui/Icon';
import { useSettingsColors, withAlpha } from '../config/colors';
import { effortLabel } from '../pills/pills';
import { LOGOS } from './AssistantApps';
import { hhmm } from './model';
import { useChoiceServer } from './SuggestionCard';
import { useSessions } from '../../stores/sessions';

/** Marca o lugar do alvo no título traduzido: o texto em volta vem da chave, o alvo vai em negrito. */
const TARGET = '\u0001';

const ICONS: Record<AssistantDoneKind, IconName> = {
  send: 'MessageSquare', new_session: 'SquareTerminal', close_session: 'SquareX', rename_session: 'Pencil', describe_session: 'Pencil',
  task_create: 'CalendarClock', task_delete: 'CalendarClock', task_change: 'CalendarClock', task_run: 'CalendarClock', task_enable: 'CalendarClock',
  task_disable: 'CalendarClock', memory: 'BookMarked', message: 'MessageSquare',
  integration: 'Plug', other: 'Plug',
};

type Title = (p: { target: string; app: string }) => string;
const TITLES: Record<AssistantDoneKind, [Title, Title]> = {
  send: [m.assistant_done_send, m.assistant_done_send_failed],
  new_session: [m.assistant_done_new_session, m.assistant_done_new_session_failed],
  close_session: [m.assistant_done_close_session, m.assistant_done_close_session_failed],
  rename_session: [m.assistant_done_rename, m.assistant_done_rename_failed],
  describe_session: [m.assistant_done_describe, m.assistant_done_describe_failed],
  task_create: [m.assistant_done_task_create, m.assistant_done_task_create_failed],
  task_delete: [m.assistant_done_task_delete, m.assistant_done_task_delete_failed],
  task_change: [m.assistant_done_task_change, m.assistant_done_task_change_failed],
  task_run: [m.assistant_done_task_run, m.assistant_done_task_run_failed],
  task_enable: [m.assistant_done_task_enable, m.assistant_done_task_enable_failed],
  task_disable: [m.assistant_done_task_disable, m.assistant_done_task_disable_failed],
  memory: [m.assistant_done_memory, m.assistant_done_memory_failed],
  message: [m.assistant_done_message, m.assistant_done_message_failed],
  integration: [m.assistant_done_integration, m.assistant_done_integration_failed],
  other: [m.assistant_done_integration, m.assistant_done_integration_failed],
};

/** O título no idioma da tela, em pedaços: o alvo é o do meio. */
export function doneTitle(done: AssistantDoneAction): [string, string, string] {
  const failed = !!done.failed;
  const app = done.app ?? m.assistant_done_app();
  if (done.kind === 'message' && !done.target) {
    return [failed ? m.assistant_done_message_plain_failed({ app }) : m.assistant_done_message_plain({ app }), '', ''];
  }
  const title = (TITLES[done.kind] ?? TITLES.other)[failed ? 1 : 0]({ target: TARGET, app });
  const [before, after = ''] = title.split(TARGET);
  return [before, done.target ?? done.tool ?? '', after];
}

const homeShort = (path: string) => path.replace(/^\/(?:home|Users)\/[^/]+(?=\/|$)/, '~').replace(/^~$/, '~/');

/** A linha cinza: onde a sessão abriu, quando a tarefa roda, em que camada a nota ficou, o nome de antes, e o aviso da ação que
 * deu com um porém. `machine` é o nome que a pessoa conhece. */
function detail(done: AssistantDoneAction, machine: string | null): string {
  return [kindDetail(done, machine), done.note ?? ''].filter(Boolean).join(' · ');
}

function kindDetail(done: AssistantDoneAction, machine: string | null): string {
  switch (done.kind) {
    case 'new_session':
      return [machine, done.cwd ? homeShort(done.cwd) : '', done.provider ? providerName(done.provider as never) : '',
        done.effort ? effortLabel(done.effort) : ''].filter(Boolean).join(' · ');
    case 'task_create': case 'task_change': case 'task_run': case 'task_enable': {
      const at = done.when ? new Date(done.when) : null;
      return at && !Number.isNaN(at.getTime())
        ? m.assistant_done_next_run({ when: `${String(at.getDate()).padStart(2, '0')}/${String(at.getMonth() + 1).padStart(2, '0')} ${hhmm(at)}` }) : '';
    }
    case 'memory': return m.assistant_done_memory_layer();
    case 'rename_session': return done.from ? m.assistant_done_renamed_from({ name: done.from }) : '';
    default: return '';
  }
}

/** O registro de uma ação que o Assistente fez (ou tentou) direto: ícone ou logo, ✓ e o título com o alvo em negrito, a hora,
 * o detalhe, o texto que foi junto e o atalho. Falhou: borda e ícone laranja, com o motivo. */
export function DoneCard({ message, done, ownerServerId, onOpenSession }: {
  message: AssistantMessage; done: AssistantDoneAction; ownerServerId: string; onOpenSession?: (session: string) => void;
}) {
  const { theme } = useUnistyles();
  const c = useSettingsColors();
  const router = useRouter();
  const failed = !!done.failed;
  const warn = theme.tokens.status.warning;
  const [before, target, after] = doneTitle(done);
  // A máquina pelo nome da lista, como no cartão de sugestão; desconhecida, o identificador.
  const { server } = useChoiceServer(done.machine ?? null, ownerServerId);
  const tags = useSessions((s) => (server ? s.tags?.[server.id] ?? null : null));
  const machine = done.kind === 'new_session' ? server ? machineLabel(server, tags) : done.machine ?? null : null;
  const line = detail(done, machine);
  const session = !failed && done.session && ['send', 'new_session', 'rename_session', 'describe_session'].includes(done.kind) ? done.session : null;
  const logo = !failed ? done.logo : undefined;
  // O atalho contornado do mock: 28 de altura, ícone e texto.
  const link = (label: string, onPress: () => void) => <Pressable onPress={onPress} accessibilityRole="button" hitSlop={8}
    style={({ pressed }) => [styles.link, { borderColor: c.borderStrong }, pressed && { backgroundColor: withAlpha(theme.tokens.text.primary, 0.06) }]}>
    <Icon name="ExternalLink" size={13} color={c.muted} />
    <Text style={[styles.linkText, { color: c.text }]}>{label}</Text>
  </Pressable>;
  return <View style={[styles.card, { borderColor: failed ? withAlpha(warn, 0.5) : c.border, backgroundColor: superficie(theme) }]}>
    <View style={[styles.tile, { borderColor: failed ? withAlpha(warn, 0.45) : c.border, backgroundColor: withAlpha(theme.tokens.text.primary, 0.04) }]}>
      {logo ? <Image source={LOGOS[logo]} style={styles.logo} contentFit="contain" accessible={false} />
        : <Icon name={failed ? 'TriangleAlert' : ICONS[done.kind] ?? 'Plug'} size={16} color={failed ? warn : c.muted} />}
    </View>
    <View style={styles.body}>
      <View style={styles.head}>
        {failed ? null : <Icon name="Check" size={16} color={theme.tokens.status.success} />}
        <Text style={[styles.title, { color: failed ? warn : c.text }]}>
          {before}{target ? <Text style={styles.bold}>{target}</Text> : null}{after}
        </Text>
        <Text style={styles.time}>{hhmm(new Date(message.at))}</Text>
      </View>
      {line ? <Text style={styles.detail}>{line}</Text> : null}
      {done.failed ? <Text style={[styles.detail, { color: warn }]} accessibilityRole="alert">{done.failed}</Text> : null}
      {/* Falhou: o que ia junto continua à vista, para saber o que não saiu. */}
      {done.text ? <View style={[styles.quote, { borderLeftColor: c.borderStrong }]}>
        <Text style={styles.quoteText} numberOfLines={2}>{done.text}</Text>
      </View> : null}
      {session && onOpenSession ? link(m.assistant_open_session(), () => onOpenSession(session))
        : done.kind === 'memory' && !failed ? link(m.assistant_done_view_memory(), () => router.push('/config/memoria')) : null}
    </View>
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  card: { alignSelf: 'stretch', flexDirection: 'row', gap: theme.base.space[3], padding: theme.base.space[3], borderWidth: 1, borderRadius: theme.base.radius.lg },
  tile: { width: 30, height: 30, borderRadius: theme.base.radius.sm, borderWidth: 1, alignItems: 'center', justifyContent: 'center' },
  logo: { width: 17, height: 17 },
  body: { flex: 1, minWidth: 0, gap: 3 },
  head: { flexDirection: 'row', alignItems: 'flex-start', gap: theme.base.space[1.5] },
  title: { flex: 1, fontSize: 13, lineHeight: 16 },
  bold: { fontWeight: theme.base.weight.semibold },
  time: { fontSize: theme.base.text.xxs, color: theme.tokens.text.muted },
  detail: { fontSize: 12, color: theme.tokens.text.muted },
  quote: { borderLeftWidth: 2, paddingLeft: theme.base.space[2], marginTop: 2 },
  quoteText: { fontSize: theme.base.text.xs, color: theme.tokens.text.secondary },
  link: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5], alignSelf: 'flex-start', marginTop: theme.base.space[1.5],
    height: 28, paddingHorizontal: 10, borderWidth: 1, borderRadius: theme.base.radius.sm },
  linkText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
}));
