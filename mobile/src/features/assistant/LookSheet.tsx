import { useRef, useState, type ReactNode } from 'react';
import { Alert, ScrollView, Text, View, type StyleProp, type ViewStyle } from 'react-native';
import { GestureHandlerRootView } from 'react-native-gesture-handler';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import Svg, { Path } from 'react-native-svg';
import { StyleSheet } from 'react-native-unistyles';
import {
  ASSISTANT_CHARACTER_API, ASSISTANT_LOOK_ACCENTS, ASSISTANT_PERSONALITIES, knownLookPieces, toggleLookPiece, type AssistantDrawing, type AssistantLook, type AssistantLookView, type Server,
} from '@hangar/core';
import { Sheet } from '../../ui/Sheet';
import { HangarMark } from '../../ui/HangarMark';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { LookNotices, PIECE_NAMES } from './AssistantBoard';
import { CHARACTER_NAMES, LookImage } from './AssistantCharacter';
import { Button, Collapse, Spinner, Tap, Toggle, usePalette } from './AssistantPageParts';
import { CharacterCreator } from './CharacterCreator';
import { ColorPicker } from './ColorPicker';
import { useDrawing } from './drawing';
import { hsvToHex } from './hsv';
import { changeAssistantLook, deleteOwnCharacter, resetAssistantLook, undoLookReset, useLookApi } from './look';
import { PersonalityField } from './PersonalityField';
import * as m from '@hangar/core/src/paraglide/messages';

const ACCENT_NAMES: Record<typeof ASSISTANT_LOOK_ACCENTS[number], () => string> = {
  '#7c87e8': m.assistant_look_color_purple, '#ff7a59': m.assistant_look_color_orange, '#2ec4b6': m.assistant_look_color_teal,
  '#f0b429': m.assistant_look_color_yellow, '#e86aa6': m.assistant_look_color_pink,
};
const PERSONALITY_NAMES: Record<typeof ASSISTANT_PERSONALITIES[number], () => string> = {
  direct: m.assistant_personality_direct, cheerful: m.assistant_personality_cheerful, calm: m.assistant_personality_calm, own: m.assistant_personality_own,
};
const SWATCH = 36;
const RING = 3;
const WEDGES = 24;
/** A roda de cores da amostra livre: o SVG do app não tem gradiente em volta do centro. */
const WHEEL = Array.from({ length: WEDGES }, (_, i) => {
  // Um fio a mais em cada fatia: sem ele aparece o fundo entre duas.
  const at = (turn: number) => `${18 + 18 * Math.sin(2 * Math.PI * turn)} ${18 - 18 * Math.cos(2 * Math.PI * turn)}`;
  return { color: hsvToHex(i / WEDGES, 0.6, 1), d: `M18 18L${at(i / WEDGES)}A18 18 0 0 1 ${at((i + 1.2) / WEDGES)}Z` };
});

/** `personality`: a máquina segue a personalidade escolhida. `undoCharacter`: o Desfazer é da troca do personagem. */
type Props = { server: Server; personality: boolean; look: AssistantLook; view: AssistantLookView; error: string; undo: string | null; undoCharacter: boolean };
/** `description`: a do personagem, guardada por quem não some quando a folha fecha. `onAccounts`: fecha a folha e abre as contas. */
type BodyProps = Props & { description: string; onDescription: (text: string) => void; onAccounts: () => void };

/** "Aparência do assistente": cada toque já vale na tela, que fica à vista atrás da folha. `onConnectCodex`: chamado com a folha já fora da tela. */
export function LookSheet({ open, onDismiss, onConnectCodex, ...props }: Props & { open: boolean; onDismiss: () => void; onConnectCodex: () => void }) {
  // O TrueSheet desenha filhos mesmo fechado: nasce só na primeira abertura.
  const [mounted, setMounted] = useState(false);
  const [description, setDescription] = useState('');
  const leaving = useRef(false);
  if (open && !mounted) setMounted(true);
  if (!mounted) return null;
  return <Sheet open={open} sizes={['medium', 'large']} scrollable onPresentError={onDismiss}
    onDismiss={() => { onDismiss(); if (leaving.current) { leaving.current = false; onConnectCodex(); } }}>
    {open ? <LookSheetBody {...props} description={description} onDescription={setDescription} onAccounts={() => { leaving.current = true; onDismiss(); }} /> : null}
  </Sheet>;
}

function LookSheetBody({ server, personality, look, view, error, undo, undoCharacter, description, onDescription, onAccounts }: BodyProps) {
  const p = usePalette();
  const insets = useSafeAreaInsets();
  const api = useLookApi(server.id);
  const ready = (ASSISTANT_LOOK_ACCENTS as readonly string[]).includes(look.accent);
  const [free, setFree] = useState(!ready);
  const [writing, setWriting] = useState(false);
  const creates = api >= ASSISTANT_CHARACTER_API;
  const drawing = useDrawing(server, creates);
  const [creating, setCreating] = useState(false);
  const mine = creates ? view.own_characters ?? [] : [];
  const current = mine.find((file) => look.character === `own:${file}`);
  const choose = (character: string) => { if (look.character === character) return; haptic.selection(); changeAssistantLook(server, 'character', () => ({ character })); };
  const confirmDelete = (file: string) => {
    haptic.selection();
    Alert.alert(m.assistant_create_delete_title(), m.assistant_create_delete_body(), [
      { text: m.comum_cancelar(), style: 'cancel' },
      { text: m.assistant_create_delete_confirm(), style: 'destructive', onPress: () => deleteOwnCharacter(server, file) },
    ]);
  };
  const undoButton = (a11yLabel?: string) => (undo ? <Button label={m.comum_desfazer()} a11yLabel={a11yLabel} onPress={() => { haptic.selection(); undoLookReset(server, undo); }} /> : null);
  return <GestureHandlerRootView style={styles.fill}>
    {/* A folha com `scrollable` já rola até o cursor acima do teclado; no iPhone ela só acha a rolagem até aqui, sem mais uma vista em volta. */}
    <ScrollView keyboardShouldPersistTaps="handled" keyboardDismissMode="on-drag" contentContainerStyle={[styles.body, { paddingBottom: insets.bottom + 24 }]}>
      <Text style={[styles.heading, { color: p.ink }]} accessibilityRole="header">{m.assistant_look_title()}</Text>
      {view.error || error ? <View style={styles.notices}><LookNotices server={server} view={view} error={error} /></View> : null}

      <Section title={m.assistant_look_character()} />
      <View style={styles.characters} accessibilityRole="radiogroup" accessibilityLabel={m.assistant_look_character()}>
        {view.characters.filter((id) => CHARACTER_NAMES[id]).map((id) => <Cell key={id} name={CHARACTER_NAMES[id]()} on={look.character === id} box={id === 'orb' ? styles.cellCentered : null} onPress={() => choose(id)}>
          {id === 'orb' ? <HangarMark size={46} color={look.accent} /> : <LookImage server={server} image={id} fit="contain" style={styles.cellImage} />}
        </Cell>)}
        {mine.map((file, i) => <Cell key={file} name={m.assistant_create_mine({ n: i + 1 })} on={current === file} onPress={() => choose(`own:${file}`)}>
          <LookImage server={server} image={`own:${file}`} fit="contain" style={styles.cellImage} />
        </Cell>)}
        {creates ? <CreateTile state={drawing.drawing?.state} onPress={() => { haptic.selection(); drawing.opened(); setCreating(true); }} /> : null}
      </View>
      {current || (undo && undoCharacter) ? <View style={styles.characterActions}>
        {undoCharacter ? undoButton() : null}
        {current ? <Button kind="ghost" label={m.assistant_create_delete()} onPress={() => confirmDelete(current)} /> : null}
      </View> : null}
      {creates ? <CharacterCreator server={server} look={look} open={creating} state={drawing} text={description} onText={onDescription}
        onClose={() => setCreating(false)} onAccounts={onAccounts} /> : null}

      <Section title={m.assistant_look_color()} />
      <View style={styles.swatches} accessibilityRole="radiogroup" accessibilityLabel={m.assistant_look_color()}>
        {ASSISTANT_LOOK_ACCENTS.map((accent) => <Swatch key={accent} label={ACCENT_NAMES[accent]()} on={look.accent === accent}
          onPress={() => { haptic.selection(); setFree(false); if (look.accent !== accent) changeAssistantLook(server, 'accent', () => ({ accent })); }}>
          <View style={[styles.swatch, { backgroundColor: accent }]} />
        </Swatch>)}
        <Swatch label={m.assistant_look_color_free()} on={!ready} onPress={() => { haptic.selection(); setFree((v) => !v); }}>
          <Svg width={SWATCH} height={SWATCH} viewBox="0 0 36 36">{WHEEL.map((w) => <Path key={w.color} d={w.d} fill={w.color} />)}</Svg>
        </Swatch>
      </View>
      <Collapse open={free}><ColorPicker value={look.accent} onChange={(accent) => changeAssistantLook(server, 'accent', () => ({ accent }))} /></Collapse>

      <Section title={m.assistant_look_pieces()} />
      {knownLookPieces(look.pieces, api).map((piece) => <View key={piece.id} style={styles.piece}>
        <Text style={[styles.pieceName, { color: p.ink }]}>{PIECE_NAMES[piece.id]()}</Text>
        <Toggle large value={piece.on} label={PIECE_NAMES[piece.id]()} onChange={(on) => changeAssistantLook(server, `on:${piece.id}`, (l) => ({ pieces: toggleLookPiece(l.pieces, piece.id, on) }))} />
      </View>)}

      {personality ? <>
        <Section title={m.assistant_personality_title()} />
        <View style={styles.choices} accessibilityRole="radiogroup" accessibilityLabel={m.assistant_personality_title()}>
          {ASSISTANT_PERSONALITIES.map((id) => {
            const on = look.personality === id;
            return <Tap key={id} role="radio" checked={on} label={PERSONALITY_NAMES[id]()} style={[styles.choice, { backgroundColor: on ? p.accA(0.28) : p.s2, borderColor: on ? p.acc : p.line }]}
              onPress={() => { if (on) return; haptic.selection(); setWriting(id === 'own'); changeAssistantLook(server, 'personality', () => ({ personality: id })); }}>
              <Text style={[styles.choiceText, { color: p.ink }]}>{PERSONALITY_NAMES[id]()}</Text>
            </Tap>;
          })}
        </View>
        <Collapse open={look.personality === 'own'}><PersonalityField server={server} autoFocus={writing} /></Collapse>
      </> : null}

      <View style={styles.reset}>
        <Button label={m.assistant_look_reset()} onPress={() => { haptic.selection(); setFree(false); resetAssistantLook(server); }} />
        {undoCharacter ? null : undoButton(m.assistant_look_reset_undo())}
      </View>
    </ScrollView>
  </GestureHandlerRootView>;
}

/** Uma casa da grade. Sem `on`, ela não é um personagem para escolher, e o nome que muda é falado. */
function Cell({ name, on, box, onPress, children }: { name: string; on?: boolean; box?: StyleProp<ViewStyle>; onPress: () => void; children: ReactNode }) {
  const p = usePalette();
  return <View style={styles.characterSlot}>
    <Tap role={on === undefined ? 'button' : 'radio'} checked={on} label={name} onPress={onPress}>
      <View style={[styles.cell, { backgroundColor: p.s2, borderColor: p.line }, box]}>{children}</View>
      {on ? <View pointerEvents="none" style={[styles.cellRing, { borderColor: p.acc }]} /> : null}
      <Text style={[styles.cellName, { color: p.sub }]} numberOfLines={2} accessibilityLiveRegion={on === undefined ? 'polite' : 'none'}>{name}</Text>
    </Tap>
  </View>;
}

/** O "+" no fim da grade, que também diz em que pé está o desenho. */
function CreateTile({ state, onPress }: { state?: AssistantDrawing['state']; onPress: () => void }) {
  const p = usePalette();
  const ready = state === 'ready';
  const name = state === 'drawing' ? m.assistant_create_drawing() : ready ? m.assistant_create_ready() : m.assistant_create_tile();
  return <Cell name={name} onPress={onPress} box={[styles.cellCentered, styles.cellCreate, { borderColor: ready ? p.acc : p.line2 }]}>
    {state === 'drawing' ? <Spinner size={20} /> : <Icon name={ready ? 'Sparkles' : 'Plus'} size={22} color={ready ? p.acc2 : p.sub} />}
  </Cell>;
}

function Section({ title }: { title: string }) {
  const p = usePalette();
  return <Text style={[styles.section, { color: p.sub }]} accessibilityRole="header">{title}</Text>;
}

function Swatch({ label, on, onPress, children }: { label: string; on: boolean; onPress: () => void; children: ReactNode }) {
  const p = usePalette();
  return <Tap role="radio" checked={on} label={label} onPress={onPress} hitSlop={4}>
    {children}
    {on ? <View pointerEvents="none" style={[styles.swatchRing, { borderColor: p.acc }]} /> : null}
  </Tap>;
}

const styles = StyleSheet.create((theme) => ({
  fill: { flex: 1 },
  body: { paddingHorizontal: theme.base.space[4], paddingTop: theme.base.space[2] },
  heading: { ...theme.type.heading },
  section: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold, marginTop: theme.base.space[5], marginBottom: theme.base.space[2] },
  notices: { paddingTop: theme.base.space[3] },
  characters: { flexDirection: 'row', flexWrap: 'wrap', columnGap: theme.base.space[2], rowGap: theme.base.space[3] },
  // A sobra da linha são os vãos.
  characterSlot: { width: '23%' },
  cell: { height: 70, borderRadius: theme.base.radius.md, borderWidth: 1, alignItems: 'center', justifyContent: 'flex-end', overflow: 'hidden' },
  cellCentered: { justifyContent: 'center' },
  cellCreate: { borderStyle: 'dashed', backgroundColor: 'transparent' },
  cellImage: { width: '100%', height: 58 },
  cellRing: { position: 'absolute', top: -RING, left: -RING, right: -RING, height: 70 + 2 * RING, borderWidth: 2, borderRadius: theme.base.radius.md + RING },
  cellName: { fontSize: theme.base.text.xxs, textAlign: 'center', marginTop: theme.base.space[1.5] },
  characterActions: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[2], marginTop: theme.base.space[3] },
  swatches: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[3] },
  swatch: { width: SWATCH, height: SWATCH, borderRadius: SWATCH / 2 },
  swatchRing: { position: 'absolute', top: -RING - 1, left: -RING - 1, right: -RING - 1, bottom: -RING - 1, borderWidth: 2, borderRadius: SWATCH },
  piece: { flexDirection: 'row', alignItems: 'center', justifyContent: 'space-between', minHeight: 48 },
  pieceName: { flex: 1, fontSize: theme.base.text.sm },
  choices: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[2] },
  choice: { minHeight: 44, justifyContent: 'center', paddingHorizontal: theme.base.space[4], borderWidth: 1, borderRadius: theme.base.radius.md },
  choiceText: { fontSize: theme.base.text.sm },
  reset: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[2], marginTop: theme.base.space[6] },
}));
