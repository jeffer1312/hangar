import { useContext, useEffect, useRef, type ComponentType, type ReactElement, type ReactNode, type Ref, type RefObject } from 'react';
import { FlatList, Platform, ScrollView, View, type FlatListProps, type RefreshControlProps, type ScrollViewProps } from 'react-native';
import { useIsFocused } from 'expo-router';
import { useHeaderHeight } from 'expo-router/react-navigation';
import { StyleSheet } from 'react-native-unistyles';
import type { Edge } from 'react-native-safe-area-context';
import { Screen } from '../../ui/Screen';
import { TourHidden } from '../tour/TourAnchor';
import { usePageScroll } from '../tour/usePageScroll';

// O cabeçalho das telas de config é transparente (o papel de parede passa por trás do título) e,
// no Android, não tem fundo. Lá a rolagem começa na borda de baixo dele e corta ali, então o texto
// dos cards nunca passa sob o título. A altura é a medida: no formSheet do Android ela já inclui o recuo
// da barra de status, e por isso a borda de cima da área segura fica de fora.
const BORDAS_SEM_TOPO: Edge[] = ['bottom', 'left', 'right'];
// No iOS o recuo de cima e de baixo é do próprio ScrollView (`automatic`): o conteúdo rola por
// baixo do cabeçalho e o desfoque dele tem o que desfocar. A borda de baixo daqui dobraria o recuo.
const BORDAS_IOS: Edge[] = ['left', 'right'];
const IOS = Platform.OS === 'ios';

/** Casca das telas de `/config`: papel de parede, área segura e rolagem com o recuo do cabeçalho. */
export function Pagina<T>({
  children,
  scrollRef,
  scrollSize,
  stickyHeaderIndices,
  refreshControl,
  list,
  onScroll,
  onScrollBeginDrag,
  contentStyle,
  floatingHeader,
  footer,
  bottom,
  followEnd,
  Scroll = ScrollView,
}: {
  children: ReactNode;
  scrollRef?: RefObject<ScrollView | null>;
  scrollSize?: RefObject<{ frame: number; content: number }>;
  stickyHeaderIndices?: number[];
  refreshControl?: ReactElement<RefreshControlProps>;
  /** Lista longa: ela vira a rolagem da tela, virtualizada, e `children` fica no cabeçalho dela. */
  list?: Pick<FlatListProps<T>, 'data' | 'renderItem' | 'keyExtractor'>;
  /** Para a tela que só anima o que está à vista. */
  onScroll?: ScrollViewProps['onScroll'];
  onScrollBeginDrag?: ScrollViewProps['onScrollBeginDrag'];
  contentStyle?: ScrollViewProps['contentContainerStyle'];
  /** Mantém os atalhos sob o cabeçalho transparente sem alterar as posições dos cartões. */
  floatingHeader?: ReactElement;
  /** Com `list`: o que vem depois da lista (Mostrar mais, ajustes do fim). */
  footer?: ReactElement;
  /** Barra parada embaixo da rolagem. */
  bottom?: ReactNode;
  /** Sem `list`: valor novo leva a rolagem ao fim assim que o conteúdo dele é medido (conversa). */
  followEnd?: unknown;
  /** Sem `list`: a rolagem da tela que precisa subir com o teclado. */
  Scroll?: ComponentType<ScrollViewProps & { ref?: Ref<ScrollView> }>;
}) {
  const cabecalho = useHeaderHeight();
  // Aba já visitada continua montada: sem o foco, as peças dela saem do tour.
  const focused = useIsFocused();
  const hidden = useContext(TourHidden);
  const ownRef = useRef<ScrollView>(null);
  const scroll = scrollRef ?? ownRef;
  const rows = useRef<FlatList<T>>(null);
  const page = usePageScroll({
    focused, header: cabecalho, start: IOS ? -cabecalho : 0,
    scrollTo: (y, animated) => (list ? rows.current?.scrollToOffset({ offset: y, animated }) : scroll.current?.scrollTo({ y, animated })),
  });
  const ownSize = useRef({ frame: 0, content: 0 });
  const size = scrollSize ?? ownSize;
  const following = useRef(false);
  useEffect(() => { if (followEnd !== undefined) following.current = true; }, [followEnd]);
  const contentSized = (_: number, height: number) => {
    size.current.content = height;
    page.onContentSizeChange();
    if (!following.current) return;
    following.current = false;
    // Não o `scrollToEnd`: no iOS ele ignora o recuo automático e esconde o começo da conversa curta sob o cabeçalho.
    scroll.current?.scrollTo({ y: Math.max(IOS ? -cabecalho : 0, height - size.current.frame), animated: true });
  };
  return (
    <TourHidden.Provider value={hidden || !focused}>
    {/* Com a barra, a rolagem não chega à borda de baixo: o recuo passa a ser da casca. */}
    <Screen edges={IOS && !bottom ? BORDAS_IOS : BORDAS_SEM_TOPO}>
      {list ? <FlatList
        ref={rows}
        {...list}
        ListHeaderComponent={<View style={styles.listHeader}>{children}</View>}
        ListFooterComponent={footer}
        refreshControl={refreshControl}
        onScroll={page.onScroll}
        onContentSizeChange={page.onContentSizeChange}
        scrollEventThrottle={100}
        scrollToOverflowEnabled
        style={IOS ? undefined : { marginTop: cabecalho }}
        contentInsetAdjustmentBehavior={IOS ? 'automatic' : undefined}
        contentContainerStyle={styles.listContent}
        keyboardShouldPersistTaps="handled"
        keyboardDismissMode="on-drag"
      /> : <Scroll
        ref={scroll}
        stickyHeaderIndices={stickyHeaderIndices}
        refreshControl={refreshControl}
        onScroll={(event) => { page.onScroll(event); onScroll?.(event); }}
        onScrollBeginDrag={onScrollBeginDrag}
        onLayout={(event) => { size.current.frame = event.nativeEvent.layout.height; }}
        onContentSizeChange={contentSized}
        scrollEventThrottle={floatingHeader ? 50 : 100}
        // Sem isto o iOS limita a rolagem pedida ao recuo manual, que aqui é automático, e a ponta da página não chega.
        scrollToOverflowEnabled
        style={IOS ? undefined : { marginTop: cabecalho }}
        contentInsetAdjustmentBehavior={IOS ? 'automatic' : undefined}
        contentContainerStyle={[styles.conteudo, contentStyle]}
        keyboardShouldPersistTaps="handled"
        keyboardDismissMode="on-drag"
      >
        {children}
      </Scroll>}
      {floatingHeader ? <View style={[styles.floating, { top: cabecalho }]}>{floatingHeader}</View> : null}
      {bottom}
    </Screen>
    </TourHidden.Provider>
  );
}

const styles = StyleSheet.create((theme) => ({
  floating: { position: 'absolute', left: theme.base.space[4], right: theme.base.space[4] },
  conteudo: {
    paddingTop: theme.base.space[3],
    paddingHorizontal: theme.base.space[3],
    paddingBottom: theme.base.space[8],
    gap: theme.base.space[4],
  },
  // As células da lista ficam coladas (um cartão só); o espaçamento vale entre as peças do cabeçalho.
  listContent: {
    paddingTop: theme.base.space[3],
    paddingHorizontal: theme.base.space[3],
    paddingBottom: theme.base.space[8],
  },
  listHeader: { gap: theme.base.space[4], paddingBottom: theme.base.space[4] },
}));
