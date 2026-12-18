import { Pressable, Text, View } from 'react-native';
import { openTextLink } from '../../chat/openTextLink';
import { Image } from 'expo-image';
import { useRouter } from 'expo-router';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { fmtWhen, machineLabel, providerName, type AssistantDoneAction, type AssistantDoneKind, type AssistantMessage } from '@hangar/core';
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
  task_disable: 'CalendarClock', memory: 'BookMarked', message: 'MessageSquare', help_create: 'Ticket', help_comment: 'Ticket',
  integration: 'Plug', other: 'Plug',
};

type Title = (p: { target: string; app: string }) => string;
/** Feita, falhou e (só na integração) sem resposta. */
type Titles = [Title, Title, Title?];
const TITLES: Record<Exclude<AssistantDoneKind, 'message' | 'integration' | 'other'>, Titles> = {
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
  help_create: [m.assistant_done_help_create, m.assistant_done_help_create_failed, m.assistant_done_help_create_uncertain],
  help_comment: [m.assistant_done_help_comment, m.assistant_done_help_comment_failed, m.assistant_done_help_comment_uncertain],
};
/** Na integração a chave muda com o que se sabe: sem alvo não sobra dois-pontos, sem o nome do app "numa integração". */
const APP_TITLES: Record<'message' | 'integration', Record<'app' | 'appPlain' | 'noApp' | 'noAppPlain', Titles>> = {
  message: {
    app: [m.assistant_done_message, m.assistant_done_message_failed, m.assistant_done_message_uncertain],
    appPlain: [m.assistant_done_message_plain, m.assistant_done_message_plain_failed, m.assistant_done_message_plain_uncertain],
    noApp: [m.assistant_done_message_noapp, m.assistant_done_message_noapp_failed],
    noAppPlain: [m.assistant_done_message_noapp_plain, m.assistant_done_message_noapp_plain_failed],
  },
  integration: {
    app: [m.assistant_done_integration, m.assistant_done_integration_failed, m.assistant_done_integration_uncertain],
    appPlain: [m.assistant_done_integration_plain, m.assistant_done_integration_plain_failed, m.assistant_done_integration_plain_uncertain],
    noApp: [m.assistant_done_integration_noapp, m.assistant_done_integration_noapp_failed],
    noAppPlain: [m.assistant_done_integration_noapp_plain, m.assistant_done_integration_noapp_plain_failed],
  },
};

/** O título no idioma da tela, em pedaços: o alvo é o do meio. */
export function doneTitle(done: AssistantDoneAction): [string, string, string] {
  const failed = done.failed != null;
  const app = done.app ?? '';
  const titles = done.kind === 'message' || done.kind === 'integration' || done.kind === 'other' || !(done.kind in TITLES)
    ? APP_TITLES[done.kind === 'message' ? 'message' : 'integration'][`${done.app ? 'app' : 'noApp'}${done.target ? '' : 'Plain'}` as 'app']
    : TITLES[done.kind as keyof typeof TITLES];
  const pick = failed ? titles[1] : done.uncertain != null && titles[2] ? titles[2] : titles[0];
  const [before, after = ''] = pick({ target: TARGET, app }).split(TARGET);
  return done.target ? [before, done.target, after] : [before, '', ''];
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
      return at && !Number.isNaN(at.getTime()) ? m.assistant_done_next_run({ when: fmtWhen(at.getTime() / 1000) }) : '';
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
  const failed = done.failed != null;
  // Sem resposta do envio: aviso, não falha (o pedido pode ter saído).
  const unsure = !failed && done.uncertain != null;
  const help = done.kind === 'help_create' || done.kind === 'help_comment';
  // Só endereço https: a url vem do `ppc`, e o atalho não abre outro esquema.
  const helpUrl = help && done.url?.startsWith('https://') ? done.url : null;
  const alert = failed || unsure;
  const warn = theme.tokens.status.warning;
  const [before, target, after] = doneTitle(done);
  // A máquina pelo nome da lista, como no cartão de sugestão; desconhecida, o identificador.
  const { server } = useChoiceServer(done.machine ?? null, ownerServerId);
  const tags = useSessions((s) => (server ? s.tags?.[server.id] ?? null : null));
  const machine = done.kind === 'new_session' ? server ? machineLabel(server, tags) : done.machine ?? null : null;
  const line = detail(done, machine);
  const session = !failed && done.session && ['send', 'new_session', 'rename_session', 'describe_session'].includes(done.kind) ? done.session : null;
  const logo = !alert && done.logo && LOGOS[done.logo] ? done.logo : undefined;
  // O atalho contornado do mock: 28 de altura, ícone e texto.
  const link = (label: string, onPress: () => void) => <Pressable onPress={onPress} accessibilityRole="button" hitSlop={8}
    style={({ pressed }) => [styles.link, { borderColor: c.borderStrong }, pressed && { backgroundColor: withAlpha(theme.tokens.text.primary, 0.06) }]}>
    <Icon name="ExternalLink" size={13} color={c.muted} />
    <Text style={[styles.linkText, { color: c.text }]}>{label}</Text>
  </Pressable>;
  return <View style={[styles.card, { borderColor: failed ? withAlpha(warn, 0.5) : unsure ? withAlpha(warn, 0.35) : c.border, backgroundColor: superficie(theme) }]}>
    <View style={[styles.tile, { borderColor: alert ? withAlpha(warn, failed ? 0.45 : 0.3) : c.border, backgroundColor: withAlpha(theme.tokens.text.primary, 0.04) }]}>
      {logo ? <Image source={LOGOS[logo]} style={styles.logo} contentFit="contain" accessible={false} />
        : <Icon name={failed ? 'TriangleAlert' : unsure ? 'CircleAlert' : ICONS[done.kind] ?? 'Plug'} size={16} color={alert ? warn : c.muted} />}
    </View>
    <View style={styles.body}>
      <View style={styles.head}>
        {alert ? null : <Icon name="Check" size={16} color={theme.tokens.status.success} />}
        <Text style={[styles.title, { color: failed ? warn : c.text }]}>
          {before}{target ? <Text style={styles.bold}>{target}</Text> : null}{after}
        </Text>
        <Text style={styles.time}>{hhmm(new Date(message.at))}</Text>
      </View>
      {line ? <Text style={styles.detail}>{line}</Text> : null}
      {failed ? <Text style={[styles.detail, { color: warn }]} accessibilityRole="text">{done.failed}</Text> : null}
      {unsure ? <>
        <Text style={[styles.detail, { color: warn }]} accessibilityRole="text">{help ? m.assistant_done_help_uncertain_hint() : m.assistant_done_uncertain_hint()}</Text>
        <Text style={styles.detail}>{done.uncertain}</Text>
      </> : null}
      {/* Falhou: o que ia junto continua à vista, para saber o que não saiu. */}
      {done.text ? <View style={[styles.quote, { borderLeftColor: c.borderStrong }]}>
        {/* Feita, duas linhas; falhou ou ficou sem resposta, inteira: é o que não saiu (ou talvez saiu). */}
        <Text style={styles.quoteText} numberOfLines={alert ? undefined : 2}>{done.text}</Text>
      </View> : null}
      {session && onOpenSession ? link(m.assistant_open_session(), () => onOpenSession(session))
        : done.kind === 'memory' && !failed ? link(m.assistant_done_view_memory(), () => router.push('/config/memoria' as never))
        : helpUrl && !failed ? link(m.assistant_done_open_help(), () => openTextLink(helpUrl))
        : null}
    </View>
  </View>;
}

const styles = StyleSheet.create((theme) => ({
  card: { alignSelf: 'stretch', flexDirection: 'row', gap: theme.base.space[3], padding: theme.base.space[3], borderWidth: 1, borderRadius: theme.base.radius.lg },
  tile: { width: 30, height: 30, borderRadius: theme.base.radius.sm, borderWidth: 1, alignItems: 'center', justifyContent: 'center' },
  logo: { width: 17, height: 17 },
  body: { flex: 1, minWidth: 0, gap: theme.base.space[0.5] },
  head: { flexDirection: 'row', alignItems: 'flex-start', gap: theme.base.space[1.5] },
  title: { flex: 1, ...theme.type.meta },
  bold: { fontWeight: theme.base.weight.semibold },
  time: { fontSize: theme.base.text.xxs, color: theme.tokens.text.muted },
  detail: { fontSize: theme.base.text.xxs, color: theme.tokens.text.muted },
  quote: { borderLeftWidth: 2, paddingLeft: theme.base.space[2], marginTop: theme.base.space[0.5] },
  quoteText: { fontSize: theme.base.text.xs, color: theme.tokens.text.secondary },
  link: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1.5], alignSelf: 'flex-start', marginTop: theme.base.space[1.5],
    height: 28, paddingHorizontal: theme.base.space[2], borderWidth: 1, borderRadius: theme.base.radius.sm },
  linkText: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.medium },
}));
