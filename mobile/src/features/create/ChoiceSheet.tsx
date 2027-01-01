import { createContext, useContext, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { View, useWindowDimensions } from 'react-native';
import { useReducedMotion } from 'react-native-reanimated';
import { KeyboardAvoidingView } from 'react-native-keyboard-controller';
import { LinearGradient } from 'expo-linear-gradient';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import * as m from '@hangar/core/src/paraglide/messages';
import { AnchoredPanel } from '../../ui/AnchoredPanel';
import { Sheet } from '../../ui/Sheet';
import { SHEET_HEADER, tallSheetHeight } from '../../ui/sheetHeight';
import { withAlpha } from '../config/colors';
import { ChoiceShapeContext, type ChoiceShape } from './ChoiceParts';

const GLOW_HEIGHT = 250;
const PANEL_RADIUS = 18;

/** Quem remonta a tela espera: desmontar a folha nativa apresentada deixa no iPhone a foto dela parada por cima. Devolve o que solta a espera. */
export const SheetHoldContext = createContext<() => () => void>(() => () => {});

/** A folha das escolhas da conversa nova. Nasce na primeira abertura e sai da árvore depois de descer, para nada animar com ela fechada.
 *  `anchor`: onde a tela já é uma folha, o mesmo conteúdo abre preso a quem o chamou, porque folha não abre sobre folha. */
export function ChoiceSheet({ open, onClose, onDismissed, anchor, label, children }: {
  open: boolean; onClose: () => void; onDismissed?: () => void; anchor?: View | null; label: string; children: ReactNode;
}) {
  const { theme } = useUnistyles();
  const { height } = useWindowDimensions();
  const [mounted, setMounted] = useState(open);
  const [shape, setShape] = useState<ChoiceShape>({ tall: false, glow: true });
  if (open && !mounted) setMounted(true);
  const hold = useContext(SheetHoldContext);
  useLayoutEffect(() => mounted ? hold() : undefined, [mounted, hold]);
  if (!mounted) return null;

  const gone = () => { setMounted(false); onClose(); onDismissed?.(); };
  const glow = (alpha: number) => withAlpha(theme.tokens.accent.base, alpha, 'transparent');
  const anchored = anchor !== undefined;
  const tall = tallSheetHeight(height);
  const size = shape.tall ? { height: tall } : { maxHeight: tall };
  const content = <ChoiceShapeContext.Provider value={setShape}>
    {shape.glow ? <LinearGradient pointerEvents="none" colors={[glow(0.2), glow(0.13), glow(0)]} locations={[0, 0.45, 1]}
      style={[styles.glow, { height: anchored ? GLOW_HEIGHT : GLOW_HEIGHT - SHEET_HEADER }]} /> : null}
    {children}
  </ChoiceShapeContext.Provider>;

  if (anchored) return <AnchoredPanel open={open} anchor={anchor} placement="roomier" onClose={onClose} onDismissed={gone} label={label} closeLabel={m.native_close()}
    radius={PANEL_RADIUS} padding={0} maxHeightRatio={1}>
    <View testID="choice-sheet" style={[styles.panel, size]}>{content}</View>
  </AnchoredPanel>;
  return <Sheet open={open} onDismiss={gone} onPresentError={gone} headerColor={shape.glow ? glow(0.2) : undefined}>
    <View testID="choice-sheet"><KeyboardAvoidingView behavior="padding" automaticOffset enabled={shape.tall} style={size}>{content}</KeyboardAvoidingView></View>
  </Sheet>;
}

/** Fecha depois de `afterMs`; `cancel` desiste do fechamento já marcado. */
export interface Leave { (afterMs: number): void; cancel: () => void }

/** Fecha sozinha depois da animação curta; com movimento reduzido, na hora. Abrir ou fechar antes disso cancela. */
export function useLeave(open: boolean, close: () => void): Leave {
  const still = useReducedMotion();
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const latest = useRef(close);
  latest.current = close;
  useEffect(() => () => clearTimeout(timer.current), [open]);
  const cancel = () => clearTimeout(timer.current);
  return Object.assign((afterMs: number) => {
    cancel();
    if (still || !afterMs) latest.current();
    else timer.current = setTimeout(() => latest.current(), afterMs);
  }, { cancel });
}

const styles = StyleSheet.create((theme) => ({
  glow: { position: 'absolute', top: 0, left: 0, right: 0 },
  panel: { flexShrink: 1, minHeight: 0, overflow: 'hidden', borderRadius: theme.base.radius.lg, borderCurve: 'continuous' },
}));
