import { useMemo } from 'react';
import { Text, View } from 'react-native';
import Animated, { FadeIn, FadeInDown } from 'react-native-reanimated';
import { StyleSheet } from 'react-native-unistyles';
import * as m from '@hangar/core/src/paraglide/messages';
import { ComposerBox } from '../../chat/ComposerField';
import { superficie } from '../../theme/superficie';
import { AttachmentPreview } from '../../ui/AttachmentPreview';
import { WorkingMarkPaused } from '../../ui/WorkingMark';
import { SessionRow } from '../sessions/SessionRow';
import { SessionSectionCard } from '../sessions/SessionSection';
import type { IncomingShare } from '../shareIn/incomingShare';
import { NewWithShare, SharePreview } from '../shareIn/SharePreview';
import { sampleRows } from './GroupTagsAnimation';
import { useScriptStep } from './scriptStep';
import { useStage } from './useStage';

// Roteiro do `compartilhar-para-o-hangar`: "Enviar para" com o arquivo no alto, a sessão tocada, e a conversa dela
// com o arquivo já no campo e a mensagem sendo digitada.
const CYCLE = 7;
const PICK = 1.8;
const OPEN = 2.3;
const TYPE = 3;
const TYPE_GAP = 0.05;
const noop = () => {};

export function ShareIntoAnimation({ width }: { width: number }) {
  const { stage, still } = useStage();
  const text = m.news_share_into_text();
  const share: IncomingShare = useMemo(() => ({
    files: [{ uri: 'sample', name: m.news_share_into_file(), mime: 'application/pdf', kind: 'file', size: 482_000 }], text: '', link: false,
  }), []);
  const rows = useMemo(() => sampleRows().slice(0, 2), []);
  const steps = useMemo(() => [PICK, OPEN, ...Array.from(text, (_, i) => TYPE + i * TYPE_GAP)], [text]);
  // Movimento reduzido: a conversa aberta, com o arquivo e a mensagem.
  const t = useScriptStep(steps, CYCLE, CYCLE - 0.5, still);
  const typed = Array.from(text).filter((_, i) => t >= TYPE + i * TYPE_GAP).join('');
  return (
    <WorkingMarkPaused.Provider value={still}>
      <View ref={stage} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants" style={[styles.stage, { width }]}>
        {t < OPEN ? (
          <Animated.View key="pick" entering={still ? undefined : FadeIn.duration(220)} style={styles.pick}>
            <Text style={styles.title}>{m.share_in_title()}</Text>
            <SharePreview share={share} />
            <NewWithShare share={share} onPress={noop} />
            <View>
              {rows.map((s, index) => (
                <SessionSectionCard key={s.name} index={index} total={rows.length}>
                  <SessionRow session={s} compact mostrarServidor={false} selected={(index === 0 && t >= PICK) || undefined} onPress={noop} />
                </SessionSectionCard>
              ))}
            </View>
          </Animated.View>
        ) : (
          <Animated.View key="chat" entering={still ? undefined : FadeInDown.duration(260)} style={styles.pick}>
            <Text style={styles.title}>{rows[0].name}</Text>
            <ComposerBox focused={!!typed}>
              <AttachmentPreview attachment={share.files[0]} onRemove={noop} />
              {/* Texto no lugar do campo: a miniatura não abre o teclado. */}
              <Text style={[styles.field, !typed && styles.placeholder]}>{typed || m.composer_mensagem_para({ nome: 'Claude' })}</Text>
            </ComposerBox>
          </Animated.View>
        )}
      </View>
    </WorkingMarkPaused.Provider>
  );
}

const styles = StyleSheet.create((theme) => ({
  // Altura da escolha, o quadro mais alto: o cartão não pula quando a conversa abre.
  stage: {
    minHeight: 320, justifyContent: 'flex-end', padding: theme.base.space[3], borderRadius: theme.base.radius.md,
    borderCurve: 'continuous', borderWidth: 1, borderColor: theme.tokens.border.default, backgroundColor: superficie(theme, 0.6), overflow: 'hidden',
  },
  pick: { gap: theme.base.space[2] },
  title: { fontSize: theme.base.text.lg, fontWeight: theme.base.weight.semibold, color: theme.tokens.text.primary },
  field: { padding: theme.base.space[3], fontSize: theme.base.text.base, color: theme.tokens.text.primary },
  placeholder: { color: theme.tokens.text.muted },
}));
