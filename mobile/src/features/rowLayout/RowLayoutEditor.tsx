import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { AccessibilityInfo, Pressable, Text, View, useWindowDimensions, type LayoutRectangle } from 'react-native';
import { Gesture, GestureDetector, GestureHandlerRootView, ScrollView } from 'react-native-gesture-handler';
import Animated, { useAnimatedStyle, useSharedValue, type SharedValue } from 'react-native-reanimated';
import { scheduleOnRN } from 'react-native-worklets';
import { useSafeAreaInsets } from 'react-native-safe-area-context';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { MenuView } from '@react-native-menu/menu';
import {
  EXTRA_LINES, ROW_PRESETS, activeRowPreset, addLine, addSpacer, alignTabs, applyRowPreset, belowVisible, canAddLine, countedItems, findPiece, moveItem, pieceHasData, removeLine, removeSpacer,
  resetRowView, setItemLook, slotCapacity, slotItems,
  type AggSession, type RowItem, type RowLook, type RowPiece, type RowPreset, type RowSlot, type RowView, type RowViewLayout,
} from '@hangar/core';
import { useRowLayout, useRowLayoutNow } from '../../stores/rowLayout';
import { useSessions } from '../../stores/sessions';
import { listedRows } from '../bench/listedSessions';
import { useServers } from '../../stores/servers';
import { useTabletPrefs } from '../../stores/tabletPrefs';
import { SessionRow } from '../sessions/SessionRow';
import { SessionChip } from '../tablet/SessionChip';
import { TABLET_MIN_SIDE, isTabletLandscape } from '../tablet/layout';
import { Segmented } from '../config/Segmented';
import { useSettingsColors } from '../config/colors';
import { Icon } from '../../ui/Icon';
import { haptic } from '../../ui/haptics';
import { PieceSheet } from './PieceSheet';
import { lookName, pieceName, refusalText, slotName, slotSub } from './texts';
import { richestSession, sampleRowSession } from './sample';
import * as m from '@hangar/core/src/paraglide/messages';

const NOTICE_MS = 2600;
const noop = () => {};

type Rect = LayoutRectangle;
type Measured = { root: Rect; groups: [RowSlot, Rect][]; chips: { slot: RowSlot; index: number; rect: Rect }[] };
type Drag = { from: [RowSlot, number]; label: string };
/** Posição do dedo na thread de UI: a peça flutuante segue por aqui, sem passar pelo JS a cada quadro. */
type Finger = { x: SharedValue<number>; y: SharedValue<number>; lastHover: SharedValue<number> };
type ChipAt = { slot: RowSlot; index: number; view: View };
/** O alvo é conferido no JS no máximo a cada 50 ms. */
const HOVER_MS = 50;

const measure = (view: View | null | undefined) => new Promise<Rect | null>((resolve) => {
  if (!view) { resolve(null); return; }
  view.measureInWindow((x, y, width, height) => resolve({ x, y, width, height }));
});
const inside = (r: Rect, x: number, y: number) => x >= r.x && x <= r.x + r.width && y >= r.y && y <= r.y + r.height;

/** Onde o dedo soltou: a faixa sob ele e a posição entre as peças dela, na ordem de leitura. */
function dropTarget(measured: Measured, x: number, y: number): [RowSlot, number] | null {
  const group = measured.groups.find(([, rect]) => inside(rect, x, y));
  if (!group) return null;
  const chips = measured.chips.filter((c) => c.slot === group[0]).sort((a, b) => a.index - b.index);
  for (const chip of chips) {
    const r = chip.rect;
    if (y < r.y || (y <= r.y + r.height && x < r.x + r.width / 2)) return [group[0], chip.index];
  }
  return [group[0], chips.length ? chips[chips.length - 1].index + 1 : 0];
}

/** Onde a peça que mudou foi parar: a mesma conta do `moveItem`, para a folha seguir a peça. */
function landed(after: RowViewLayout, from: [RowSlot, number], to: [RowSlot, number]): [RowSlot, number] {
  const at = from[0] === to[0] && from[1] < to[1] ? to[1] - 1 : to[1];
  return [to[0], Math.max(0, Math.min(at, slotItems(after, to[0]).length - 1))];
}

function PieceChip({ slot, index, item, dragging, mark, finger, onOpen, onBegin, onMove, onEnd, onCancel, register }: {
  slot: RowSlot; index: number; item: RowItem; dragging: boolean; finger: Finger;
  /** Onde a peça arrastada vai cair, em relação a esta: desenhado por cima, sem mudar as medidas do arrasto. */
  mark: 'before' | 'after' | null;
  onOpen: (at: [RowSlot, number]) => void;
  onBegin: (at: [RowSlot, number], label: string) => void;
  onMove: (x: number, y: number) => void;
  onEnd: (x: number, y: number) => void;
  onCancel: () => void;
  register: (at: [RowSlot, number], view: View | null) => void;
}) {
  const c = useSettingsColors();
  const label = pieceName(item.piece);
  const look = item.look && item.look !== 'auto' && item.look !== 'icon_and_name' && item.look !== 'dot_and_name' && item.look !== 'short' && item.look !== 'one_line'
    ? lookName(item.look) : null;
  // Segurar e arrastar; o toque simples abre a folha da peça, que faz o mesmo sem arrastar. As funções do editor são
  // estáveis: a lista de sessões mudando no meio do arrasto não recria o gesto nem o cancela.
  const gesture = useMemo(() => Gesture.Pan().activateAfterLongPress(300)
    .onStart((e) => {
      'worklet';
      finger.x.value = e.absoluteX;
      finger.y.value = e.absoluteY;
      finger.lastHover.value = 0;
      scheduleOnRN(onBegin, [slot, index], label);
    })
    .onUpdate((e) => {
      'worklet';
      finger.x.value = e.absoluteX;
      finger.y.value = e.absoluteY;
      const now = Date.now();
      if (now - finger.lastHover.value < HOVER_MS) return;
      finger.lastHover.value = now;
      scheduleOnRN(onMove, e.absoluteX, e.absoluteY);
    })
    .onEnd((e, success) => {
      'worklet';
      if (success) scheduleOnRN(onEnd, e.absoluteX, e.absoluteY);
    })
    .onFinalize(() => {
      'worklet';
      scheduleOnRN(onCancel);
    }), [slot, index, label, finger, onBegin, onMove, onEnd, onCancel]);
  const locked = item.piece === 'name';
  return <GestureDetector gesture={gesture}>
    <Pressable ref={(v) => register([slot, index], v)} onPress={() => onOpen([slot, index])} hitSlop={{ top: 4, bottom: 4 }}
      accessibilityRole="button" accessibilityLabel={`${label}${item.look ? `, ${lookName(item.look)}` : ''}, ${slotName(slot)}`}
      accessibilityHint={m.mobile_row_layout_chip_hint()}
      style={({ pressed }) => [styles.chip, { borderColor: locked ? c.accent : c.borderStrong, backgroundColor: pressed ? c.hover : c.inset },
        item.piece === 'spacer' && styles.dashed, slot === 'hidden' && styles.faded, dragging && styles.lifted]}>
      {locked ? <Icon name="Lock" size={12} color={c.accentText} /> : null}
      <Text style={[styles.chipText, { color: c.text }]} numberOfLines={1}>{label}</Text>
      {look ? <Text style={[styles.chipLook, { color: c.faint }]} numberOfLines={1}>{look}</Text> : null}
      {mark ? <View pointerEvents="none" style={[styles.marker, mark === 'before' ? styles.markerBefore : styles.markerAfter, { backgroundColor: c.accent }]} /> : null}
    </Pressable>
  </GestureDetector>;
}

function SettingMenu<T extends string>({ label, value, options, onChange }: {
  label: string; value: T; options: { v: T; label: string }[]; onChange: (v: T) => void;
}) {
  const c = useSettingsColors();
  const current = options.find((o) => o.v === value)?.label ?? '';
  return <MenuView title={label}
    actions={options.map((o) => ({ id: o.v, title: o.label, state: (o.v === value ? 'on' : 'off') as 'on' | 'off' }))}
    onPressAction={({ nativeEvent }) => { const next = options.find((o) => o.v === nativeEvent.event); if (next && next.v !== value) onChange(next.v); }}>
    {/* Sem Pressable aqui dentro: ele roubaria o toque que abre o menu nativo. */}
    <View style={[styles.setting, { borderTopColor: c.border }]} accessible accessibilityRole="button" accessibilityLabel={`${label}: ${current}`}>
      <Text style={[styles.settingLabel, { color: c.text }]}>{label}</Text>
      <Text style={[styles.settingValue, { color: c.muted }]} numberOfLines={1}>{current}</Text>
      <Icon name="ChevronRight" size={16} color={c.faint} />
    </View>
  </MenuView>;
}

const PRESET_NAME: Record<RowPreset, () => string> = { lean: m.row_preset_lean, balanced: m.row_preset_balanced, full: m.row_preset_full };

function PresetChips({ current, onPick }: { current: RowViewLayout; onPick: (preset: RowPreset | null) => void }) {
  const c = useSettingsColors();
  const active = activeRowPreset(current);
  const canRestore = active !== null && !!current.ownSlots;
  const look = (on: boolean) => ({ borderColor: on ? c.accent : c.borderStrong, backgroundColor: on ? c.hover : c.inset });
  return <View style={styles.presets} accessibilityRole="radiogroup" accessibilityLabel={m.row_preset_title()}>
    {ROW_PRESETS.map((preset) => {
      const on = preset === active;
      return <Pressable key={preset} onPress={() => { if (!on) onPick(preset); }} accessibilityRole="radio" accessibilityState={{ checked: on }}
        accessibilityLabel={PRESET_NAME[preset]()} style={[styles.chip, styles.preset, look(on)]}>
        <Text style={[styles.chipText, { color: on ? c.accentText : c.text }]}>{PRESET_NAME[preset]()}</Text>
      </Pressable>;
    })}
    <Pressable accessibilityRole="radio" accessibilityState={{ checked: active === null, disabled: !canRestore }} accessibilityLabel={m.row_preset_own()}
      disabled={!canRestore} onPress={() => onPick(null)}
      accessibilityHint={canRestore ? m.native_row_layout_own_restore() : m.native_row_layout_own_hint()}
      style={[styles.chip, styles.preset, styles.dashed, look(active === null)]}>
      <Text style={[styles.chipText, { color: active === null ? c.accentText : canRestore ? c.text : c.muted }]}>{m.row_preset_own()}</Text>
    </Pressable>
  </View>;
}

/** Editor das linhas das sessões: prévia da linha de verdade no alto, as faixas com as peças e a aparência. */
export function RowLayoutEditor({ onClose }: { onClose: () => void }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const insets = useSafeAreaInsets();
  const window = useWindowDimensions();
  const tablet = Math.min(window.width, window.height) >= TABLET_MIN_SIDE;
  const placement = useTabletPrefs((s) => s.placement);
  // No tablet com a barra de abas à vista, abre nas abas; no celular só existe a lista.
  const [kind, setKind] = useState<RowView>(() => tablet && isTabletLandscape(window) && placement !== 'left' ? 'tabs' : 'list');
  const view = tablet ? kind : 'list';
  const layout = useRowLayoutNow();
  const fullTabs = useTabletPrefs((s) => s.tabsDetail) === 'full';
  // As abas aparecem no Completo/Compacto em que o tablet está; é isso que se edita.
  const aligned = useMemo(() => alignTabs(layout, fullTabs), [layout, fullTabs]);
  const current = aligned[view];
  const flash = useRowLayout((s) => s.flash);
  const unreadable = useRowLayout((s) => s.unreadable);
  const rows = useSessions((s) => listedRows(s.rows));
  const servers = useServers((s) => s.servers);
  const multi = view === 'tabs' || servers.length > 1;
  const childCount = useCallback((s: AggSession) => rows.filter((r) => r.serverId === s.serverId && r.linked_by === s.name).length, [rows]);
  const sample = useMemo(() => richestSession(rows, multi, childCount) ?? sampleRowSession(theme.tokens.accent.base), [rows, multi, childCount, theme]);
  const [pieceAt, setPieceAt] = useState<[RowSlot, number] | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const noticeTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  useEffect(() => () => { if (noticeTimer.current) clearTimeout(noticeTimer.current); }, []);
  // Fechado o editor, nada pisca: reabrir não repete o brilho da última peça.
  useEffect(() => () => useRowLayout.setState({ flash: null }), []);

  const notify = useCallback((text: string) => {
    setNotice(text);
    AccessibilityInfo.announceForAccessibility(text);
    if (noticeTimer.current) clearTimeout(noticeTimer.current);
    noticeTimer.current = setTimeout(() => setNotice(null), NOTICE_MS);
  }, []);

  /** Aplica uma mudança: grava, faz a peça piscar na prévia e avisa quando ela não tem onde aparecer. */
  const apply = useCallback((next: RowViewLayout, piece: RowPiece | null) => {
    const hidden = !!piece && findPiece(next, piece)?.[0] === 'hidden';
    useRowLayout.getState().setLayout({ ...alignTabs(useRowLayout.getState().layout, fullTabs), [view]: next }, hidden ? null : piece);
    // Pôr ou tirar o que fica sob o nome é escolher entre Completo e Compacto: a preferência do tablet acompanha.
    if (view === 'tabs' && belowVisible(next) !== fullTabs) useTabletPrefs.getState().setTabsDetail(fullTabs ? 'compact' : 'full');
    haptic.selection();
    if (!piece || piece === 'spacer') return;
    const name = pieceName(piece);
    if (hidden) notify(view === 'list' ? m.mobile_row_layout_left_list({ piece: name }) : m.native_row_layout_left_tabs({ piece: name }));
    else if (!rows.some((r) => pieceHasData(piece, r, { multi, children: childCount(r) }))) notify(m.native_row_layout_no_session_has({ piece: name }));
    else AccessibilityInfo.announceForAccessibility(m.mobile_row_layout_moved({ piece: name, slot: slotName(findPiece(next, piece)![0]) }));
  }, [view, fullTabs, rows, multi, childCount, notify]);

  const move = useCallback((from: [RowSlot, number], to: [RowSlot, number]) => {
    const result = moveItem(alignTabs(useRowLayout.getState().layout, fullTabs)[view], from, to);
    if (!result.ok) { haptic.error(); notify(refusalText(view, result.refusal)); return null; }
    apply(result.view, result.piece);
    return landed(result.view, from, to);
  }, [view, fullTabs, apply, notify]);

  // O arrasto chama o `move` de agora sem que o gesto dependa dele (que muda a cada publicação das sessões).
  const moveRef = useRef(move);
  moveRef.current = move;

  // Arrasto: as medidas são lidas ao começar, e a peça flutua sob o dedo pela thread de UI.
  const groupRefs = useRef(new Map<RowSlot, View>());
  const chipRefs = useRef(new Map<string, ChipAt>());
  const rootRef = useRef<View>(null);
  const measured = useRef<Measured | null>(null);
  // As medidas do começo do arrasto: soltar antes delas chegarem espera por elas em vez de perder a peça.
  const measuring = useRef<Promise<Measured | null> | null>(null);
  const dragRef = useRef<Drag | null>(null);
  const [drag, setDrag] = useState<Drag | null>(null);
  // Onde a peça vai cair: o marcador tracejado entra entre as peças dessa faixa.
  const [hover, setHover] = useState<[RowSlot, number] | null>(null);
  const fingerX = useSharedValue(0);
  const fingerY = useSharedValue(0);
  // A origem é a do editor na janela, medida a cada arrasto: a folha que ainda sobe, a faixa de aviso e o seletor mudam o lugar dele.
  const originX = useSharedValue(0);
  const originY = useSharedValue(0);
  const originReady = useSharedValue(0);
  const lastHover = useSharedValue(0);
  const finger = useMemo<Finger>(() => ({ x: fingerX, y: fingerY, lastHover }), [fingerX, fingerY, lastHover]);
  const registerChip = useCallback(([slot, index]: [RowSlot, number], v: View | null) => {
    const key = `${slot}:${index}`;
    if (v) chipRefs.current.set(key, { slot, index, view: v }); else chipRefs.current.delete(key);
  }, []);
  const onBegin = useCallback((from: [RowSlot, number], label: string) => {
    haptic.selection();
    dragRef.current = { from, label };
    setDrag(dragRef.current);
    measured.current = null;
    originReady.value = 0;
    measuring.current = (async () => {
      const root = await measure(rootRef.current);
      if (root) { originX.value = root.x; originY.value = root.y; originReady.value = 1; }
      const groups = (await Promise.all([...groupRefs.current].map(async ([slot, v]) => [slot, await measure(v)] as const)))
        .filter((g): g is readonly [RowSlot, Rect] => !!g[1]).map(([slot, rect]) => [slot, rect] as [RowSlot, Rect]);
      const chips = (await Promise.all([...chipRefs.current.values()].map(async ({ slot, index, view }) => ({ slot, index, rect: await measure(view) }))))
        .filter((chip): chip is { slot: RowSlot; index: number; rect: Rect } => !!chip.rect);
      measured.current = root ? { root, groups, chips } : null;
      return measured.current;
    })();
  }, [originX, originY, originReady]);
  const onMove = useCallback((x: number, y: number) => {
    if (!dragRef.current) return;
    const target = measured.current ? dropTarget(measured.current, x, y) : null;
    setHover((old) => (old?.[0] === target?.[0] && old?.[1] === target?.[1] ? old : target));
  }, []);
  const onEnd = useCallback((x: number, y: number) => {
    const current = dragRef.current;
    const pending = measuring.current;
    dragRef.current = null;
    measuring.current = null;
    setDrag(null);
    setHover(null);
    if (!current || !pending) return;
    // "Padrão" tocado antes das medidas chegarem: a peça em `from` já é outra, e a soltura não vale mais.
    const before = useRowLayout.getState().layout;
    void pending.then((done) => {
      if (useRowLayout.getState().layout !== before) return;
      const target = done ? dropTarget(done, x, y) : null;
      if (!target) return;
      // Solta onde já estava: nada a mudar, gravar, piscar nem avisar.
      const [slot, index] = current.from;
      if (target[0] === slot && (target[1] === index || target[1] === index + 1)) return;
      moveRef.current(current.from, target);
    });
  }, []);
  // Toque sem arrasto, ou arrasto cancelado pelo sistema: nada muda.
  const onCancel = useCallback(() => {
    if (!dragRef.current) return;
    dragRef.current = null;
    measuring.current = null;
    setDrag(null);
    setHover(null);
  }, []);
  // Escondida até a origem medida chegar: antes disso ela apareceria fora do dedo.
  const floatStyle = useAnimatedStyle(() => ({
    opacity: originReady.value,
    transform: [{ translateX: fingerX.value - originX.value - 40 }, { translateY: fingerY.value - originY.value - 44 }],
  }));

  const piece = pieceAt ? slotItems(current, pieceAt[0])[pieceAt[1]] : undefined;
  const groups = current.slots;
  const lineGroups = groups.filter(([slot]) => slot !== 'hidden');
  const hiddenGroup = groups.find(([slot]) => slot === 'hidden');
  const group = ([slot, items]: [RowSlot, RowItem[]]) => {
    const sub = slotSub(slot);
    const marker = hover?.[0] === slot ? hover[1] : null;
    return <View key={slot} ref={(v) => { if (v) groupRefs.current.set(slot, v); else groupRefs.current.delete(slot); }}
      style={[styles.group, { borderColor: c.border }]}>
      <View style={styles.groupHead}>
        <Text accessibilityRole="header" style={[styles.groupTitle, { color: c.text }]}>{slotName(slot)}</Text>
        {sub ? <Text style={[styles.groupSub, { color: c.faint }]} numberOfLines={1}>{sub}</Text> : null}
        <View style={styles.flex} />
        {slot !== 'hidden' ? <Text style={[styles.groupSub, { color: c.faint }]}>
          {m.mobile_row_layout_count({ n: String(countedItems(items)), max: String(slotCapacity(slot)) })}
        </Text> : null}
        {EXTRA_LINES.includes(slot) ? <Pressable onPress={() => apply(removeLine(current, slot), null)} hitSlop={10} style={styles.remove}
          accessibilityRole="button" accessibilityLabel={`${m.native_row_layout_remove_line()}, ${slotName(slot)}`}>
          <Icon name="X" size={16} color={c.muted} />
        </Pressable> : null}
      </View>
      <View style={styles.chips}>
        {items.map((it, index) => <PieceChip key={`${slot}:${index}:${it.piece}`} slot={slot} index={index} item={it} finger={finger}
          dragging={drag?.from[0] === slot && drag.from[1] === index} onOpen={setPieceAt}
          mark={marker === index ? 'before' : marker !== null && marker >= items.length && index === items.length - 1 ? 'after' : null}
          onBegin={onBegin} onMove={onMove} onEnd={onEnd} onCancel={onCancel} register={registerChip} />)}
        {marker !== null && !items.length ? <View pointerEvents="none" style={[styles.emptyMarker, { borderColor: c.accent }]} /> : null}
      </View>
    </View>;
  };

  const marks = [{ v: 'large' as const, label: m.native_row_layout_mark_large() }, { v: 'small' as const, label: m.native_row_layout_mark_small() },
    { v: 'none' as const, label: m.native_row_layout_mark_none() }];
  const states = [{ v: 'auto' as const, label: m.native_row_layout_state_auto() }, { v: 'badge' as const, label: m.native_row_layout_state_badge() },
    { v: 'end' as const, label: m.native_row_layout_state_end() }, { v: 'text' as const, label: m.native_row_layout_state_text() }];
  const rings = [{ v: 'on' as const, label: m.native_row_layout_ring_on() }, { v: 'off' as const, label: m.native_row_layout_ring_off() }];
  const groupLines = [{ v: 'tree' as const, label: m.row_group_lines_tree() }, { v: 'strip' as const, label: m.row_group_lines_strip() },
    { v: 'none' as const, label: m.row_group_lines_none() }];
  const heights = [{ v: 'fit' as const, label: m.native_row_layout_height_fit() }, { v: 'same' as const, label: m.native_row_layout_height_same() }];

  return <GestureHandlerRootView style={styles.flex}>
    <View ref={rootRef} collapsable={false} style={[styles.root, { paddingBottom: insets.bottom }]}>
      <View style={styles.header}>
        <Pressable onPress={() => { useRowLayout.getState().setLayout(resetRowView(aligned, view), null); haptic.selection(); }}
          hitSlop={8} style={styles.headerButton} accessibilityRole="button" accessibilityLabel={m.native_row_layout_reset()}>
          <Text style={[styles.headerText, { color: c.muted }]}>{m.mobile_row_layout_reset()}</Text>
        </Pressable>
        <Text accessibilityRole="header" style={[styles.title, { color: c.text }]} numberOfLines={1}>{m.native_row_layout_title()}</Text>
        <Pressable onPress={onClose} hitSlop={8} style={[styles.headerButton, styles.headerEnd]} accessibilityRole="button" accessibilityLabel={m.native_row_layout_done()}>
          <Text style={[styles.headerText, styles.done, { color: c.accentText }]}>{m.native_row_layout_done()}</Text>
        </Pressable>
      </View>
      {unreadable ? <View style={[styles.banner, { borderColor: theme.tokens.status.warning }]} accessibilityRole="alert" accessibilityLiveRegion="polite">
        <Icon name="TriangleAlert" size={16} color={theme.tokens.status.warning} />
        <Text style={[styles.bannerText, { color: c.text }]}>{m.mobile_row_layout_unreadable()}</Text>
      </View> : null}
      {tablet ? <View style={styles.segmented}>
        <Segmented options={[{ v: 'list' as const, label: m.mobile_row_layout_view_list() }, { v: 'tabs' as const, label: m.mobile_row_layout_view_tabs() }]}
          value={view} onChange={(v) => { setPieceAt(null); setKind(v); }} label={m.native_row_layout_title()} />
      </View> : null}
      <Text style={[styles.caption, { color: c.faint }]}>{m.mobile_row_layout_preview()}</Text>
      {/* A prévia é a linha de verdade desenhada com a escolha de agora; o leitor de tela ouve os avisos no lugar dela. */}
      <View style={[styles.preview, { borderColor: c.border }]} pointerEvents="none" accessibilityElementsHidden importantForAccessibility="no-hide-descendants">
        {view === 'list'
          ? <SessionRow session={sample} mostrarServidor={multi} listLevel="top" compact onPress={noop} layout={current} flash={flash} childrenCount={childCount(sample)} />
          : <View style={styles.tabPreview}>
            <SessionChip session={sample} full={belowVisible(current)} onPick={noop} layout={current} flash={flash} childrenCount={childCount(sample)} />
          </View>}
      </View>
      <ScrollView style={styles.flex} contentContainerStyle={styles.scroll} scrollEnabled={!drag}>
        {view === 'list' ? <>
          <Text style={[styles.caption, { color: c.faint }]}>{m.row_preset_title()}</Text>
          <PresetChips current={current} onPick={(preset) => { setPieceAt(null); apply(applyRowPreset(current, preset), null); }} />
        </> : null}
        <Text style={[styles.caption, { color: c.faint }]}>{m.mobile_row_layout_hint()}</Text>
        {lineGroups.map(group)}
        <View style={styles.adds}>
          {view === 'list' && canAddLine(current) ? <Pressable onPress={() => { const r = addLine(current); if (r) apply(r.view, null); }}
            style={({ pressed }) => [styles.add, { borderColor: c.borderStrong }, pressed && { backgroundColor: c.hover }]} accessibilityRole="button">
            <Text style={[styles.addText, { color: c.text }]}>{m.native_row_layout_add_line()}</Text>
          </Pressable> : null}
          <Pressable onPress={() => apply(addSpacer(current, current.slots[0][0]), 'spacer')}
            style={({ pressed }) => [styles.add, { borderColor: c.borderStrong }, pressed && { backgroundColor: c.hover }]} accessibilityRole="button">
            <Text style={[styles.addText, { color: c.text }]}>{m.native_row_layout_add_spacer()}</Text>
          </Pressable>
        </View>
        {hiddenGroup ? group(hiddenGroup) : null}
        <Text style={[styles.caption, { color: c.faint }]}>{m.config_modal_aparencia()}</Text>
        <View style={[styles.list, { borderColor: c.border }]}>
          <SettingMenu label={m.native_row_layout_mark()} value={current.mark} options={marks} onChange={(v) => apply({ ...current, mark: v }, null)} />
          <SettingMenu label={m.native_row_layout_state()} value={current.state} options={states} onChange={(v) => apply({ ...current, state: v }, null)} />
          <SettingMenu label={m.native_row_layout_ring()} value={current.ring ? 'on' : 'off'} options={rings} onChange={(v) => apply({ ...current, ring: v === 'on' }, null)} />
          <SettingMenu label={m.native_row_layout_height()} value={current.height} options={heights} onChange={(v) => apply({ ...current, height: v }, null)} />
          {view === 'list' ? <SettingMenu label={m.row_group_lines()} value={current.groupLines} options={groupLines} onChange={(v) => apply({ ...current, groupLines: v }, null)} /> : null}
        </View>
        {unreadable ? null : <Text style={[styles.device, { color: c.faint }]}>{m.mobile_row_layout_device()}</Text>}
      </ScrollView>
      {notice ? <View style={[styles.notice, { backgroundColor: theme.tokens.bg.elevated, borderColor: c.borderStrong }]} accessibilityLiveRegion="polite">
        <Text style={[styles.noticeText, { color: theme.tokens.status.warning }]}>{notice}</Text>
      </View> : null}
      {drag ? <Animated.View pointerEvents="none" style={[styles.float, { borderColor: c.accent, backgroundColor: theme.tokens.bg.elevated }, floatStyle]}>
        <Text style={[styles.chipText, { color: c.text }]} numberOfLines={1}>{drag.label}</Text>
      </Animated.View> : null}
    </View>
    <PieceSheet view={view} layout={current} at={piece ? pieceAt : null} onClose={() => setPieceAt(null)}
      onMove={(to) => { if (!pieceAt) return; const next = move(pieceAt, to); if (next) setPieceAt(to[0] === 'hidden' && slotItems(current, pieceAt[0])[pieceAt[1]]?.piece === 'spacer' ? null : next); }}
      onLook={(look: RowLook) => { if (!pieceAt || !piece) return; const next = setItemLook(current, pieceAt, { piece: piece.piece, look }); if (next) apply(next, piece.piece); }}
      onRemoveSpacer={() => { if (!pieceAt) return; apply(removeSpacer(current, pieceAt), null); setPieceAt(null); }} />
  </GestureHandlerRootView>;
}

const styles = StyleSheet.create((theme) => ({
  flex: { flex: 1 },
  root: { flex: 1, paddingTop: theme.base.space[2] },
  header: { flexDirection: 'row', alignItems: 'center', minHeight: 48, paddingHorizontal: theme.base.space[2] },
  headerButton: { minWidth: 72, minHeight: 44, justifyContent: 'center', paddingHorizontal: theme.base.space[2] },
  headerEnd: { alignItems: 'flex-end' },
  headerText: { fontSize: theme.base.text.base },
  done: { fontWeight: theme.base.weight.semibold },
  title: { flex: 1, textAlign: 'center', fontSize: theme.base.text.base, fontWeight: theme.base.weight.semibold },
  segmented: { paddingHorizontal: theme.base.space[4], paddingBottom: theme.base.space[2] },
  caption: { fontSize: theme.base.text.xs, fontWeight: theme.base.weight.semibold, paddingHorizontal: theme.base.space[4], marginTop: theme.base.space[2], marginBottom: theme.base.space[1] },
  preview: { marginHorizontal: theme.base.space[3], borderWidth: 1, borderRadius: theme.base.radius.md, overflow: 'hidden' },
  tabPreview: { alignItems: 'center', paddingTop: theme.base.space[2] },
  scroll: { paddingBottom: theme.base.space[6], gap: theme.base.space[2] },
  group: { marginHorizontal: theme.base.space[3], borderWidth: 1, borderRadius: theme.base.radius.md, padding: theme.base.space[2], gap: theme.base.space[2] },
  groupHead: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], minHeight: 24 },
  groupTitle: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.semibold },
  groupSub: { fontSize: theme.base.text.xs, flexShrink: 1 },
  remove: { minWidth: 32, minHeight: 32, alignItems: 'center', justifyContent: 'center' },
  chips: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[1.5], minHeight: 36 },
  chip: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[1], minHeight: 36, paddingHorizontal: theme.base.space[3], borderRadius: theme.base.radius.full, borderWidth: 1 },
  dashed: { borderStyle: 'dashed' },
  presets: { flexDirection: 'row', flexWrap: 'wrap', gap: theme.base.space[2], paddingHorizontal: theme.base.space[3] },
  preset: { minHeight: 44 },
  // Por cima do vão entre as peças: o marcador não ocupa lugar, e as medidas do começo do arrasto continuam valendo.
  marker: { position: 'absolute', top: 4, bottom: 4, width: 3, borderRadius: theme.base.radius.full },
  markerBefore: { left: -4.5 },
  markerAfter: { right: -4.5 },
  emptyMarker: { position: 'absolute', top: 0, right: 0, bottom: 0, left: 0, borderRadius: theme.base.radius.full, borderWidth: 1.5, borderStyle: 'dashed' },
  banner: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], marginHorizontal: theme.base.space[3], marginBottom: theme.base.space[2],
    padding: theme.base.space[3], borderWidth: 1, borderRadius: theme.base.radius.md },
  bannerText: { flex: 1, fontSize: theme.base.text.sm },
  faded: { opacity: 0.7 },
  lifted: { opacity: 0.3 },
  chipText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  chipLook: { fontSize: theme.base.text.xs },
  adds: { flexDirection: 'row', gap: theme.base.space[2], paddingHorizontal: theme.base.space[3] },
  add: { minHeight: 44, justifyContent: 'center', paddingHorizontal: theme.base.space[4], borderRadius: theme.base.radius.md, borderWidth: 1, borderStyle: 'dashed' },
  addText: { fontSize: theme.base.text.sm, fontWeight: theme.base.weight.medium },
  list: { marginHorizontal: theme.base.space[3], borderWidth: 1, borderRadius: theme.base.radius.md, overflow: 'hidden', marginTop: -1 },
  setting: { flexDirection: 'row', alignItems: 'center', gap: theme.base.space[2], minHeight: 48, paddingHorizontal: theme.base.space[4], borderTopWidth: 1 },
  settingLabel: { fontSize: theme.base.text.base, flexShrink: 0 },
  settingValue: { flex: 1, textAlign: 'right', fontSize: theme.base.text.sm },
  device: { fontSize: theme.base.text.xs, paddingHorizontal: theme.base.space[4] },
  notice: { position: 'absolute', left: theme.base.space[4], right: theme.base.space[4], bottom: theme.base.space[6], borderWidth: 1, borderRadius: theme.base.radius.md, padding: theme.base.space[3] },
  noticeText: { fontSize: theme.base.text.sm },
  float: { position: 'absolute', top: 0, left: 0, minHeight: 36, justifyContent: 'center', paddingHorizontal: theme.base.space[3], borderRadius: theme.base.radius.full, borderWidth: 1 },
}));
