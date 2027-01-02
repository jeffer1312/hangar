import { lazy, Suspense, useEffect, useMemo, useState } from 'react';
import { Pressable, Text, View } from 'react-native';
import { KeyboardAwareScrollView, type KeyboardAwareScrollViewProps } from 'react-native-keyboard-controller';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { questionImages, splitRecommendation, type AnswerItem, type AskQuestionPayload } from '@hangar/core';
import * as m from '@hangar/core/src/paraglide/messages';
import { buildAnswers, type PickState } from './buildAnswers';
import { questionSize } from './questionSize';
import { askDraftKey, clearAskDraft, readAskDraft, saveAskDraft } from './askDraft';
import { haptic } from '../../ui/haptics';
import { Icon } from '../../ui/Icon';
import { MultilineInput } from '../../ui/MultilineInput';
import { semEmoji } from '../../ui/semEmoji';
import { superficie } from '../../theme/superficie';
import { useAskColor } from '../../ui/AskFill';
import { QuestionText } from '../../chat/QuestionText';
import { SelectionPressable } from '../../chat/SelectionPressable';

// Só carrega com imagem na pergunta: os anexos puxam áudio, visor e imagem nativos que a pergunta comum não usa.
const CitedFiles = lazy(() => import('../../chat/CitedFiles').then((mod) => ({ default: mod.CitedFiles })));

/** O Confirmar fica logo abaixo do campo e também precisa escapar do teclado. */
const BELOW_CURSOR = 88;

interface Props {
  /** A conversa da pergunta (servidor e sessão), que separa os rascunhos. */
  scope: string;
  payload: AskQuestionPayload;
  /** `true` quando a resposta foi entregue; só então o rascunho sai (falha ou recusa o guardam para reabrir). */
  onSubmit: (answers: AnswerItem[], payload: AskQuestionPayload) => Promise<boolean | void>;
  onClose?: (payload: AskQuestionPayload) => void;
  /** Sessão da pergunta: com ela, as imagens citadas na pergunta aparecem em miniatura. */
  sessionName?: string;
  serverId?: string;
}

export function AskStepper(props: Props) {
  return <AskStepperContent key={askDraftKey(props.scope, props.payload)} {...props} />;
}

function AskStepperContent({ scope, payload, onSubmit, onClose, sessionName, serverId }: Props) {
  const { theme } = useUnistyles();
  const insets = useSafeAreaInsets();
  const displayed = { ...payload };
  const questions = payload.questions ?? [];

  // Fechar a folha para ler a conversa e reabrir pela pílula volta na mesma pergunta, com as escolhas feitas.
  const [draft] = useState(() => readAskDraft(scope, payload));
  const [step, setStep] = useState(draft?.step ?? 0);
  const [picks, setPicks] = useState<PickState[]>(
    () => draft?.picks ?? questions.map(() => ({ kind: 'option', indices: [] }) as PickState),
  );
  const [textOpen, setTextOpen] = useState(draft?.typing !== undefined);
  const [textValue, setTextValue] = useState(draft?.typing ?? '');
  useEffect(() => saveAskDraft(scope, payload, { step, picks, ...(textOpen ? { typing: textValue } : {}) }),
    [scope, payload, step, picks, textOpen, textValue]);
  const [sending, setSending] = useState(false);
  const [error, setError] = useState('');

  function advance() {
    setStep((s) => s + 1);
    setTextOpen(false);
    setTextValue('');
  }

  function goBack() {
    setStep((s) => s - 1);
    setTextOpen(false);
    setTextValue('');
  }

  function toggleOption(i: number) {
    const cur = picks[step];
    if (!cur || cur.kind !== 'option') return;
    const q = questions[step];
    if (!q) return;
    haptic.selection();
    if (!q.multiSelect) {
      const next = picks.map((p, idx) => (idx === step ? ({ kind: 'option', indices: [i] } as PickState) : p));
      setPicks(next);
      advance();
    } else {
      const has = cur.indices.includes(i);
      const nextIndices = has ? cur.indices.filter((x) => x !== i) : [...cur.indices, i];
      const next = picks.map((p, idx) => (idx === step ? ({ kind: 'option', indices: nextIndices } as PickState) : p));
      setPicks(next);
    }
  }

  function confirmText() {
    const v = textValue.trim();
    if (!v) return;
    const next = picks.map((p, idx) => (idx === step ? ({ kind: 'text', value: v } as PickState) : p));
    setPicks(next);
    advance();
  }

  function setChat() {
    const next = picks.map((p, idx) => (idx === step ? ({ kind: 'chat' } as PickState) : p));
    setPicks(next);
    advance();
  }

  async function submit() {
    setSending(true);
    setError('');
    try {
      if ((await onSubmit(buildAnswers(questions, picks), displayed)) === true) clearAskDraft(scope, payload);
      haptic.success();
    } catch (e) {
      haptic.error();
      setError(e instanceof Error ? e.message : m.askq_erro_envio());
    } finally {
      setSending(false);
    }
  }

  function pickLabel(qi: number): string {
    const p = picks[qi];
    if (!p) return '—';
    if (p.kind === 'text') return questions[qi]?.isSecret ? '••••••' : p.value;
    if (p.kind === 'chat') return m.askq_conversar();
    const q = questions[qi];
    if (!q) return '—';
    return p.indices.map((i) => q.options[i]?.label ?? '').filter(Boolean).join(', ') || '—';
  }

  const images = useMemo(() => (questions[step] ? questionImages(questions[step]) : []), [questions, step]);
  const currentPick = picks[step] as PickState | undefined;
  const selectedIndices = currentPick?.kind === 'option' ? currentPick.indices : [];
  const askColor = useAskColor();
  const { accentText } = theme;
  const surface = theme.palette === 'neutral' ? superficie(theme) : theme.tokens.bg.surface;
  const more = payload.more_after ? (
    <Text style={[styles.counter, { color: theme.tokens.text.muted }]}>{m.askq_more_after({ n: payload.more_after })}</Text>
  ) : null;
  const back = (
    <Pressable onPress={goBack} hitSlop={8} disabled={sending} style={styles.backLink} accessibilityRole="button">
      <Icon name="ChevronLeft" size={18} color={accentText} />
      <Text style={[styles.backTxt, { color: accentText }]}>{m.comum_voltar()}</Text>
    </Pressable>
  );

  const scroll: KeyboardAwareScrollViewProps = {
    contentContainerStyle: [styles.scroll, { paddingBottom: insets.bottom + theme.base.space[6] }],
    keyboardShouldPersistTaps: 'handled', keyboardDismissMode: 'on-drag',
    bottomOffset: BELOW_CURSOR, disableScrollOnKeyboardHide: true,
  };

  // Revisão quando step fora das perguntas
  if (step >= questions.length) {
    return (
      <KeyboardAwareScrollView {...scroll}>
        {more}
        {/* Escolha única avança sozinha ao tocar: sem esta volta, um toque errado na ÚLTIMA
            pergunta (ou na única) só tinha saída pelo cancelar, que descarta tudo. */}
        <View style={styles.stepNav}>
          {back}
          <Text style={[styles.counter, { color: theme.tokens.text.muted }]}>{questions.length} / {questions.length}</Text>
        </View>
        <Text style={[styles.sheetTitle, { color: theme.tokens.text.primary }]}>{m.askq_revisar()}</Text>
        <View style={styles.reviewList}>
          {questions.map((q, qi) => (
            <View key={qi} style={[styles.reviewItem, { backgroundColor: surface, borderColor: theme.tokens.border.subtle }]}>
              {q.header && q.question && q.header !== q.question ? <QuestionText style={styles.topic}>{q.header}</QuestionText> : null}
              <QuestionText style={styles.label}>{q.question || q.header}</QuestionText>
              <QuestionText style={[styles.reviewA, styles.answerText]}>{pickLabel(qi)}</QuestionText>
            </View>
          ))}
        </View>
        {error ? (
          <Text style={[styles.error, { color: theme.tokens.status.error }]} accessibilityRole="alert">
            {error}
          </Text>
        ) : null}
        <Pressable
          onPress={submit}
          disabled={sending}
          style={[styles.primaryBtn, { backgroundColor: theme.tokens.accent.base }, sending && styles.primaryDis]}
          accessibilityRole="button"
        >
          <Text style={styles.primaryTxt}>{sending ? m.askq_enviando() : m.lista_enviar()}</Text>
        </Pressable>
        <Pressable onPress={() => onClose?.(displayed)} style={styles.ghostBtn} accessibilityRole="button">
          <Text style={[styles.ghostTxt, { color: theme.tokens.text.secondary }]}>{m.comum_cancelar()}</Text>
        </Pressable>
      </KeyboardAwareScrollView>
    );
  }

  const q = questions[step];
  // Mesma regra de `desktop-native/src/interaction.rs`: no Antigravity o campo livre só existe quando
  // a pergunta traz "Other" em escolha única (ou não traz opções; no formulário, também na múltipla), e
  // "Conversar sobre isso" não existe. O OpenCode responde sempre pelo formulário.
  const isCodex = payload.provider === 'codex';
  const isAntigravity = payload.provider === 'antigravity' || payload.provider === 'opencode';
  const allowsText = isCodex
    ? Boolean(q.isOther) || q.options.length === 0
    : isAntigravity
      ? (Boolean(q.isOther) && (!q.multiSelect || Boolean(payload.form))) || q.options.length === 0
      : true;
  const allowsChat = !isCodex && !isAntigravity;
  const directTextOnly = (isCodex || isAntigravity) && q.options.length === 0;

  return (
    <KeyboardAwareScrollView {...scroll}>
      {more}
      <View style={styles.stepNav}>
        {step > 0 ? back : null}
        {q.header ? (
          <QuestionText style={[styles.topic, styles.navTopic, askColor === theme.tokens.status.warning && { color: askColor }]}>{q.header}</QuestionText>
        ) : step === 0 ? <View /> : null}
        <Text style={[styles.counter, { color: theme.tokens.text.muted }]}>{step + 1} / {questions.length}</Text>
      </View>

      <QuestionText style={[styles.question, styles[questionSize(q.question)]]}>{q.question}</QuestionText>
      {sessionName && images.length ? (
        <Suspense fallback={null}><CitedFiles refs={images} sessionName={sessionName} serverId={serverId} /></Suspense>
      ) : null}

      <View style={q.options.length > 0 && [styles.group, { backgroundColor: surface }]}>
        {q.options.map((opt, i) => {
          const sel = selectedIndices.includes(i);
          const marked = splitRecommendation(opt.label);
          return (
            <SelectionPressable
              key={i}
              onPress={() => toggleOption(i)}
              style={[styles.groupRow, sel && { backgroundColor: theme.selection }]}
              accessibilityRole={q.multiSelect ? 'checkbox' : 'radio'}
              accessibilityState={{ checked: sel }}
            >
              {i > 0 && !sel && !selectedIndices.includes(i - 1) ? <View style={styles.rule} /> : null}
              <View style={[
                styles.choiceMark,
                { borderColor: sel ? accentText : theme.tokens.border.strong },
                q.multiSelect && styles.checkBox,
                q.multiSelect && sel && { backgroundColor: theme.tokens.accent.base },
              ]}>
                {q.multiSelect ? (
                  <Text style={styles.checkMark}>{sel ? '✓' : ''}</Text>
                ) : sel ? (
                  <View style={[styles.radioDot, { backgroundColor: accentText }]} />
                ) : null}
              </View>
              <View style={styles.optContent}>
                <View style={styles.labelRow}>
                  <QuestionText style={[styles.label, sel && styles.answerText]}>{marked?.title ?? opt.label}</QuestionText>
                  {marked ? <QuestionText style={[styles.recommended, styles.answerText]}>{marked.recommendation}</QuestionText> : null}
                </View>
                {opt.description ? (
                  <QuestionText style={[styles.optDesc, sel && { color: theme.tokens.text.secondary }]}>{opt.description}</QuestionText>
                ) : null}
                {opt.preview ? (
                  <View style={[styles.previewBox, { backgroundColor: superficie(theme, 0.8), borderColor: theme.tokens.border.subtle }]}>
                    <QuestionText style={[styles.previewTxt, { color: theme.tokens.text.secondary }]}>{opt.preview}</QuestionText>
                  </View>
                ) : null}
              </View>
            </SelectionPressable>
          );
        })}
      </View>

      {q.multiSelect && !textOpen ? (
        <Pressable
          onPress={advance}
          disabled={selectedIndices.length === 0}
          style={[styles.primaryBtn, { backgroundColor: theme.tokens.accent.base }, selectedIndices.length === 0 && styles.primaryDis]}
          accessibilityRole="button"
        >
          <Text style={styles.primaryTxt}>{m.askq_proximo()}</Text>
        </Pressable>
      ) : null}

      {!textOpen && !directTextOnly ? (
        (allowsText || allowsChat) && (
          <View style={styles.support}>
            {allowsText ? (
              <Pressable
                onPress={() => setTextOpen(true)}
                style={styles.supportAction}
                accessibilityRole="button"
              >
                <Icon name="PenLine" size={17} color={theme.tokens.text.secondary} />
                <Text style={styles.supportText}>{semEmoji(m.askq_digitar_resposta())}</Text>
              </Pressable>
            ) : null}
            {allowsChat ? (
              <Pressable
                onPress={setChat}
                style={styles.supportAction}
                accessibilityRole="button"
              >
                {allowsText ? <View style={styles.supportRule} /> : null}
                <Icon name="MessageCircle" size={17} color={theme.tokens.text.secondary} />
                <Text style={styles.supportText}>{semEmoji(m.askq_conversar_sobre())}</Text>
              </Pressable>
            ) : null}
          </View>
        )
      ) : (
        <View style={[styles.textEscape, { borderTopColor: theme.tokens.border.subtle }]}>
          <MultilineInput
            style={styles.fieldInput}
            value={textValue}
            // Quebra de linha colada vira espaço: na sessão com terminal o servidor recusa a resposta que a traz.
            onChangeText={(text) => setTextValue(text.replace(/\s*\n\s*/g, ' '))}
            multiline={!q.isSecret}
            submitBehavior="blurAndSubmit"
            secureTextEntry={q.isSecret}
            autoCorrect={!q.isSecret}
            autoCapitalize={q.isSecret ? 'none' : 'sentences'}
            accessibilityLabel={q.question}
            placeholder={m.askq_sua_resposta()}
            autoFocus
          />
          <View style={styles.textActions}>
            <Pressable
              onPress={confirmText}
              disabled={!textValue.trim()}
              style={[styles.primaryBtn, { backgroundColor: theme.tokens.accent.base }, !textValue.trim() && styles.primaryDis]}
              accessibilityRole="button"
            >
              <Text style={styles.primaryTxt}>{m.comum_confirmar()}</Text>
            </Pressable>
            <Pressable
              onPress={() => {
                if (q.options.length === 0) onClose?.(displayed);
                else { setTextOpen(false); setTextValue(''); }
              }}
              style={styles.ghostBtn}
              accessibilityRole="button"
            >
              <Text style={[styles.ghostTxt, { color: theme.tokens.text.secondary }]}>{m.comum_cancelar()}</Text>
            </Pressable>
          </View>
        </View>
      )}
    </KeyboardAwareScrollView>
  );
}

const styles = StyleSheet.create((theme) => ({
  scroll: {
    paddingHorizontal: theme.base.space[5],
    paddingTop: theme.base.space[6],
    gap: theme.base.space[3],
  },
  topic: { ...theme.type.control, color: theme.accentText },
  navTopic: { flexShrink: 1, marginRight: 'auto' },
  question: { fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  questionShort: { fontSize: theme.base.text.xxl, lineHeight: 34, letterSpacing: -0.75 },
  questionMedium: { fontSize: theme.base.text.xl, lineHeight: 28, letterSpacing: -0.4 },
  questionLong: { fontSize: theme.base.text.lg, lineHeight: 26, letterSpacing: -0.25 },
  group: {
    marginTop: theme.base.space[3], borderColor: theme.tokens.border.default,
    borderRadius: theme.base.radius.lg, borderWidth: 1, overflow: 'hidden',
  },
  groupRow: {
    flexDirection: 'row', alignItems: 'flex-start', gap: theme.base.space[3], minHeight: 52,
    paddingHorizontal: theme.base.space[4], paddingVertical: theme.base.space[5],
  },
  rule: {
    position: 'absolute', top: 0, left: theme.base.space[4] + 20 + theme.base.space[3],
    right: theme.base.space[4], height: 1, backgroundColor: theme.tokens.border.default,
  },
  labelRow: {
    flexDirection: 'row', flexWrap: 'wrap', alignItems: 'baseline', justifyContent: 'space-between',
    columnGap: theme.base.space[2],
  },
  label: { ...theme.type.heading, color: theme.tokens.text.primary, letterSpacing: -0.25, flexShrink: 1 },
  answerText: { color: theme.palette === 'neutral' ? theme.tokens.text.primary : theme.accentText },
  recommended: { ...theme.type.meta, fontWeight: theme.base.weight.medium },
  // O recorte esconde a divisória que cai fora da linha quando o segundo botão desce.
  support: { flexDirection: 'row', flexWrap: 'wrap', columnGap: theme.base.space[2], overflow: 'hidden' },
  supportRule: { position: 'absolute', left: -theme.base.space[1], width: 1, height: 20, backgroundColor: theme.tokens.border.default },
  supportAction: {
    flexDirection: 'row', alignItems: 'center', justifyContent: 'center', flexGrow: 1,
    gap: theme.base.space[1.5], minHeight: 52, maxWidth: '100%',
  },
  supportText: { ...theme.type.label, color: theme.tokens.text.secondary, flexShrink: 1, textAlign: 'center' },
  stepNav: {
    gap: theme.base.space[2],
    flexDirection: 'row',
    justifyContent: 'space-between',
    alignItems: 'center',
  },
  backLink: {
    minHeight: 44,
    flexDirection: 'row',
    alignItems: 'center',
    gap: theme.base.space[0.5],
  },
  backTxt: {
    fontSize: theme.base.text.sm,
    fontWeight: theme.base.weight.medium,
  },
  counter: {
    fontSize: theme.base.text.sm,
  },
  sheetTitle: {
    fontSize: theme.base.text.lg,
    fontWeight: theme.base.weight.semibold,
  },
  choiceMark: {
    width: 20,
    height: 20,
    borderWidth: 1.5,
    borderRadius: theme.base.radius.full,
    alignItems: 'center',
    justifyContent: 'center',
    marginTop: theme.base.space[0.5],
  },
  checkBox: {
    borderRadius: theme.base.radius.xs,
    marginTop: 1,
  },
  radioDot: {
    width: 8,
    height: 8,
    borderRadius: theme.base.radius.full,
  },
  checkMark: {
    color: theme.palette === 'neutral' ? theme.tokens.text.inverse : theme.ink.onAction,
    fontSize: theme.base.text.xs,
    fontWeight: theme.base.weight.bold,
    lineHeight: 14,
  },
  optContent: {
    flex: 1,
    gap: theme.base.space[0.5],
  },
  optDesc: {
    color: theme.palette === 'neutral' ? theme.tokens.text.secondary : theme.tokens.text.muted,
    fontSize: theme.base.text.sm,
    lineHeight: 21,
    marginTop: theme.base.space[0.5],
  },
  previewBox: {
    marginTop: theme.base.space[2],
    padding: theme.base.space[2],
    borderWidth: 1,
    borderRadius: theme.base.radius.sm,
  },
  previewTxt: {
    fontFamily: theme.base.fontMono,
    fontSize: theme.base.text.xs,
    lineHeight: 16,
  },
  primaryBtn: {
    height: 50,
    borderRadius: theme.base.radius.md,
    justifyContent: 'center',
    alignItems: 'center',
  },
  primaryDis: {
    opacity: 0.5,
  },
  primaryTxt: {
    color: theme.ink.onAction,
    fontWeight: theme.base.weight.semibold,
    fontSize: theme.base.text.base,
  },
  ghostBtn: {
    height: 44,
    justifyContent: 'center',
    alignItems: 'center',
    marginTop: theme.base.space[1],
  },
  ghostTxt: {
    fontSize: theme.base.text.sm,
  },
  textEscape: {
    gap: theme.base.space[3],
    marginTop: theme.base.space[2],
    borderTopWidth: 1,
    paddingTop: theme.base.space[3],
  },
  fieldInput: {
    backgroundColor: superficie(theme),
    borderColor: theme.palette === 'neutral' ? theme.tokens.border.default : theme.tokens.border.strong,
    color: theme.tokens.text.primary,
    minHeight: 44,
    borderWidth: 1,
    borderRadius: theme.base.radius.md,
    fontSize: theme.base.text.sm,
    paddingHorizontal: theme.base.space[3],
    textAlignVertical: 'center',
  },
  textActions: {
    gap: theme.base.space[2],
  },
  reviewList: {
    gap: theme.base.space[2],
  },
  reviewItem: {
    padding: theme.base.space[3],
    borderWidth: 1,
    borderRadius: theme.base.radius.md,
    gap: theme.base.space[0.5],
  },
  reviewA: {
    fontSize: theme.base.text.base,
    fontWeight: theme.base.weight.semibold,
  },
  error: {
    fontSize: theme.base.text.sm,
    textAlign: 'center',
  },
}));
