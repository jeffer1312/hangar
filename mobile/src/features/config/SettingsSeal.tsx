import { memo, useId, type ReactElement } from 'react';
import { View } from 'react-native';
import Svg, { ClipPath, Defs, G, LinearGradient, Mask, Path, Rect, Stop } from 'react-native-svg';
import { StyleSheet } from 'react-native-unistyles';
import { HANGAR_MARK_ARCS } from '../../ui/HangarMark';
import { Icon } from '../../ui/Icon';
import { SETTINGS_AREAS, SETTINGS_PAGES, isCustomGlyph, type CustomGlyph, type SettingsGlyphName, type SettingsPageId } from './settingsPages';

/** Selo do topo das páginas de topo grande (Memória, Integrações). */
export const SEAL_HERO_SIZE = 60;
/** Daqui para cima o selo leva a marca d'água, o canto maior e a sombra. */
export const SEAL_LARGE_MIN = 40;

// O useId do React traz ":" que o url(#id) do SVG não aceita.
const svgId = (raw: string) => raw.replace(/[^a-zA-Z0-9_-]/g, '');

const MEMORY_LINES = 'M7.7 11.8h5.2M7.7 14.7h5.2M7.7 17.6h3';

function Arcs({ color }: { color: string }) {
  return (
    <G fill="none" stroke={color} strokeWidth={2.05} strokeLinecap="round">
      {HANGAR_MARK_ARCS.map((a) => <Path key={a.d} d={a.d} />)}
    </G>
  );
}

type GlyphDraw = (p: { color: string; cut?: string; mask: string }) => ReactElement;

// Cada desenho no quadro 24 cortado em 2..22. `cut` pinta as linhas da nota da Memória nessa cor;
// sem ele elas são vazadas, e o fundo da lista aparece por elas.
const CUSTOM_DRAW: Record<CustomGlyph, GlyphDraw> = {
  // desktop-native/assets/settings/memory.svg
  memory: ({ color, cut, mask }) => (
    <>
      {cut ? null : (
        <Defs>
          <Mask id={mask} maskUnits="userSpaceOnUse" x="0" y="0" width="24" height="24">
            <Rect x="0" y="0" width="24" height="24" fill="#fff" />
            <Path d={MEMORY_LINES} stroke="#000" strokeWidth={1.6} strokeLinecap="round" />
          </Mask>
        </Defs>
      )}
      <G mask={cut ? undefined : `url(#${mask})`}>
        <Rect x="8.6" y="3.4" width="11.2" height="13.4" rx="2.8" fill={color} fillOpacity={0.42} />
        <Rect x="4.4" y="7.2" width="11.8" height="13.6" rx="2.8" fill={color} />
      </G>
      {cut ? <Path d={MEMORY_LINES} stroke={cut} strokeWidth={1.6} strokeLinecap="round" /> : null}
    </>
  ),
  // desktop-native/assets/settings/integrations.svg
  integrations: ({ color }) => (
    <>
      <Path d="M5 11.2a7 7 0 0 1 14 0" fill="none" stroke={color} strokeWidth={2.3} strokeLinecap="round" />
      <Rect x="9.6" y="10.4" width="1.5" height="3.2" rx="0.75" fill={color} />
      <Rect x="12.9" y="10.4" width="1.5" height="3.2" rx="0.75" fill={color} />
      <Rect x="8.2" y="13.2" width="7.6" height="4.8" rx="1.9" fill={color} />
      <Path d="M12 18v2.6" stroke={color} strokeOpacity={0.55} strokeWidth={2.3} strokeLinecap="round" />
    </>
  ),
  // desktop-native/assets/settings/assistant.svg
  assistant: ({ color }) => (
    <G fill="none" stroke={color} strokeWidth={2.3} strokeLinecap="round">
      <Path d="M17.6 6.6A7.8 7.8 0 1 0 17.6 17.4" />
      <Path d="M15 9.3A4.1 4.1 0 1 0 15 14.7" strokeOpacity={0.62} />
    </G>
  ),
  // desktop-native/assets/hangar-mark.svg, descido 1,2 para centrar no quadro
  hangar: ({ color }) => <G transform="translate(0 1.2)"><Arcs color={color} /></G>,
};

function CustomGlyphSvg({ name, size, color, cut }: { name: CustomGlyph; size: number; color: string; cut?: string }) {
  const mask = svgId(useId());
  const Draw = CUSTOM_DRAW[name];
  return (
    <Svg width={size} height={size} viewBox="2 2 20 20">
      <Draw color={color} cut={cut} mask={mask} />
    </Svg>
  );
}

/** O símbolo de uma página, sem caixa: Lucide (SF Symbol no iOS) ou um dos próprios do Hangar. */
export function SettingsGlyph({ glyph, size, color, cut }: { glyph: SettingsGlyphName; size: number; color: string; cut?: string }) {
  if (isCustomGlyph(glyph)) return <CustomGlyphSvg name={glyph} size={size} color={color} cut={cut} />;
  return <Icon name={glyph} size={size} color={color} />;
}

/**
 * O selo da página: quadrado arredondado no degradê da área, luz de cima, borda fina, os arcos do Hangar
 * de marca d'água (só nos grandes) e o símbolo em branco no meio. Desenhado no quadro 64 do mock.
 */
export const SettingsSeal = memo(function SettingsSeal({ page, size }: { page: SettingsPageId; size: number }) {
  const { area, glyph } = SETTINGS_PAGES[page];
  const { c1, c2 } = SETTINGS_AREAS[area];
  const id = svgId(useId());
  const large = size >= SEAL_LARGE_MIN;
  const r = large ? 15 : 13.5;
  const px = 64 / size;
  // Os próprios ocupam 36/64 no quadro 24 do mock; cortados em 20, ficam 30/64. O Lucide vai a 50%.
  const glyphSize = isCustomGlyph(glyph) ? (size * 30) / 64 : size / 2;
  return (
    <View
      style={[styles.seal, { width: size, height: size, borderRadius: (r * size) / 64 }, large && styles.lift]}
      accessible={false}
      importantForAccessibility="no-hide-descendants"
    >
      <Svg style={StyleSheet.absoluteFill} width={size} height={size} viewBox="0 0 64 64">
        <Defs>
          <LinearGradient id={`${id}bg`} x1="0" y1="0" x2="1" y2="1">
            <Stop offset="0" stopColor={c1} />
            <Stop offset="1" stopColor={c2} />
          </LinearGradient>
          <LinearGradient id={`${id}hl`} x1="0" y1="0" x2="0" y2="1">
            <Stop offset="0" stopColor="#fff" stopOpacity={0.26} />
            <Stop offset="0.5" stopColor="#fff" stopOpacity={0} />
          </LinearGradient>
          <ClipPath id={`${id}clip`}><Rect width="64" height="64" rx={r} /></ClipPath>
        </Defs>
        <Rect width="64" height="64" rx={r} fill={`url(#${id}bg)`} />
        {large ? (
          <G clipPath={`url(#${id}clip)`} opacity={0.09}>
            <G transform="translate(30 30) scale(2.5)"><Arcs color="#fff" /></G>
          </G>
        ) : null}
        <Rect width="64" height="64" rx={r} fill={`url(#${id}hl)`} />
        <Rect x={px / 2} y={px / 2} width={64 - px} height={64 - px} rx={r - px / 2} fill="none" stroke="#fff" strokeOpacity={0.16} strokeWidth={px} />
      </Svg>
      <SettingsGlyph glyph={glyph} size={glyphSize} color="#fff" cut={c2} />
    </View>
  );
});

const styles = StyleSheet.create({
  seal: { alignItems: 'center', justifyContent: 'center' },
  lift: { boxShadow: '0px 8px 16px rgba(0,0,0,0.4)' },
});
