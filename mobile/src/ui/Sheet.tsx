import { forwardRef, useEffect, useImperativeHandle, useRef, type ReactNode } from 'react';
import { Platform, View } from 'react-native';
import { TrueSheet, type SheetDetent } from '@lodev09/react-native-true-sheet';
import { isLiquidGlassAvailable } from 'expo-glass-effect';
import { useUnistyles } from 'react-native-unistyles';
import { alphaDoVidro, useReduceTransparency } from './Glass';
import { SHEET_HEADER } from './sheetHeight';
import { toast } from './Toast';
import * as m from '@hangar/core/src/paraglide/messages';

export type SheetRef = TrueSheet;
type Size = 'auto' | 'small' | 'medium' | 'large';
// A API do true-sheet 3.11 é `detents: SheetDetent[]` ('auto' | 'peek' | fração 0..1).
const DETENT: Record<Size, SheetDetent> = { auto: 'auto', small: 0.35, medium: 0.5, large: 0.92 };

type Props = {
  sizes?: Size[];
  children: ReactNode;
  open?: boolean;
  onDismiss?: () => void;
  onDidPresent?: () => void;
  /** O `present()` nativo falhou: a folha não apareceu. */
  onPresentError?: () => void;
  scrollable?: boolean;
  /** `false`: nem arrastar nem o voltar fecham; quem fecha é o botão da própria folha. */
  dismissible?: boolean;
  /** Cor da faixa da alça, quando o conteúdo continua nela (o brilho do topo). */
  headerColor?: string;
};

// true-sheet exige New Arch (ligada: app.json newArchEnabled). Teto de 3 detents: Android trunca em 3.
// Fundo do vidro: a sheet é navegação, então leva o modalAlpha; conteúdo dentro dela usa surfaceAlpha.
// No Android a true-sheet não desfoca (`backgroundBlur` é só do iOS): sem desfoque, a folha
// translúcida deixa o texto da conversa vazar por trás do dela — mesmo a 97%, folha sobre folha
// mostrava o texto de baixo. Lá ela é opaca.
const alphaFolha = (theme: Parameters<typeof alphaDoVidro>[0]) =>
  Platform.OS === 'android' ? 1 : alphaDoVidro(theme, 'modal');

export const Sheet = forwardRef<TrueSheet, Props>(function Sheet({ sizes = ['auto'], open, children, onDismiss, onDidPresent, onPresentError, scrollable, dismissible, headerColor }, ref) {
  const { theme, rt } = useUnistyles();
  const reduzir = useReduceTransparency();
  const innerRef = useRef<TrueSheet>(null);
  // present()/dismiss() nativos rejeitam se a view nunca montou (lazy no 1º present); rastreia pra não
  // chamar dismiss() antes de qualquer present(), e pra saber quando reapresentar após swipe-to-close.
  const apresentada = useRef(false);
  const querAberta = useRef(open);
  querAberta.current = open;

  useImperativeHandle(ref, () => innerRef.current as TrueSheet);

  const fechar = () => { innerRef.current?.dismiss().catch((e: unknown) => console.error('Sheet: dismiss() falhou', e)); };

  useEffect(() => {
    if (open === undefined) return; // sem a prop, controle é só imperativo (ref.current.present()/.dismiss())
    if (open) {
      innerRef.current
        ?.present()
        .then(() => {
          apresentada.current = true;
          // Toque durante a animação de entrada: o pedido de fechar chegou antes de dar para atender.
          if (querAberta.current === false) fechar();
        })
        .catch((e: unknown) => {
          console.error('Sheet: present() falhou', e);
          toast.erro(m.erro_desconhecido());
          onPresentError?.();
        });
    } else if (apresentada.current) {
      fechar();
    }
  }, [open]);

  const [r, g, b] = theme.tokens.glass.panelRgb;
  const vidroNativo = Platform.OS === 'ios' && isLiquidGlassAvailable();
  return (
    <TrueSheet
      ref={innerRef}
      detents={sizes.slice(0, 3).map((s) => DETENT[s])}
      // iOS 26: sem raio, cor e desfoque próprios a folha usa o vidro do sistema, igual às folhas nativas.
      cornerRadius={vidroNativo ? undefined : theme.base.radius.xl}
      backgroundBlur={reduzir || vidroNativo ? undefined : rt.themeName === 'dark' ? 'dark' : 'light'}
      backgroundColor={reduzir ? `rgb(${r},${g},${b})` : vidroNativo ? undefined : `rgba(${r},${g},${b},${alphaFolha(theme)})`}
      grabber
      // A alça sobe e ganha uma faixa própria: no padrão (16 dp do topo) ela caía em cima do título
      // de toda folha, que começa logo ali.
      grabberOptions={{ topMargin: 8, color: theme.tokens.text.muted }}
      header={<View style={{ height: SHEET_HEADER, backgroundColor: headerColor, borderTopLeftRadius: theme.base.radius.xl, borderTopRightRadius: theme.base.radius.xl }} />}
      scrollable={scrollable}
      dismissible={dismissible}
      onDidPresent={onDidPresent}
      onDidDismiss={() => {
        apresentada.current = false;
        onDismiss?.();
      }}
    >
      {children}
    </TrueSheet>
  );
});
