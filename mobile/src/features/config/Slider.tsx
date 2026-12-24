import { useRef } from 'react';
import RNSlider from '@react-native-community/slider';
import { useUnistyles } from 'react-native-unistyles';

/**
 * O valor só sobe pro store em `onSlidingComplete`: cada `setPanelAlpha` refaz o tema inteiro
 * (dois `updateTheme` e um re-render da árvore), e um por quadro de arrasto trava a tela.
 * O intermediário fica dentro do próprio slider, que já se anima sozinho.
 */
export function Slider({
  valor,
  min,
  max,
  onChange,
  label,
  disabled = false,
  step,
  onMove,
}: {
  valor: number;
  min: number;
  max: number;
  onChange: (v: number) => void;
  label: string;
  /** Ajuste que depende de outro (Força sem tinta): fica à vista e apagado, como no Rust. */
  disabled?: boolean;
  step?: number;
  /** Cada passo do arrasto, para quem mostra o valor ao vivo; `valor` só deve mudar no `onChange`. */
  onMove?: (v: number) => void;
}) {
  const { theme } = useUnistyles();
  // O ajuste pelo leitor de tela ou teclado não abre arrasto nem emite o fim dele: cada passo já é a escolha.
  const dragging = useRef(false);
  return (
    <RNSlider
      value={valor}
      minimumValue={min}
      maximumValue={max}
      step={step}
      onSlidingStart={() => { dragging.current = true; }}
      onValueChange={(v) => { onMove?.(v); if (!dragging.current) onChange(v); }}
      onSlidingComplete={(v) => { dragging.current = false; onChange(v); }}
      minimumTrackTintColor={theme.tokens.accent.base}
      maximumTrackTintColor={theme.tokens.border.strong}
      thumbTintColor={theme.tokens.accent.base}
      accessibilityLabel={label}
      disabled={disabled}
      style={{ width: '100%', height: 40, opacity: disabled ? 0.4 : 1 }}
    />
  );
}
