import { useContext, type ReactElement, type ReactNode, type RefObject } from 'react';
import { FlatList, Platform, ScrollView, View, type FlatListProps, type RefreshControlProps, type ScrollViewProps } from 'react-native';
import { useHeaderHeight, useIsFocused } from 'expo-router/react-navigation';
import { StyleSheet } from 'react-native-unistyles';
import type { Edge } from 'react-native-safe-area-context';
import { Screen } from '../../ui/Screen';
import { TourHidden } from '../tour/TourAnchor';
import { anchorsScrolled } from '../tour/anchors';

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
  stickyHeaderIndices,
  refreshControl,
  list,
  onScroll,
  footer,
}: {
  children: ReactNode;
  scrollRef?: RefObject<ScrollView | null>;
  stickyHeaderIndices?: number[];
  refreshControl?: ReactElement<RefreshControlProps>;
  /** Lista longa: ela vira a rolagem da tela, virtualizada, e `children` fica no cabeçalho dela. */
  list?: Pick<FlatListProps<T>, 'data' | 'renderItem' | 'keyExtractor'>;
  /** Para a tela que só anima o que está à vista. */
  onScroll?: ScrollViewProps['onScroll'];
  /** Com `list`: o que vem depois da lista (Mostrar mais, ajustes do fim). */
  footer?: ReactElement;
}) {
  const cabecalho = useHeaderHeight();
  const focused = useIsFocused();
  const covered = useContext(TourHidden);
  const scrolled: ScrollViewProps['onScroll'] = (event) => { anchorsScrolled(); onScroll?.(event); };
  // Aba ou tela de baixo continua montada: sem isto o tour apontaria uma peça que a pessoa não vê.
  return (
    <TourHidden.Provider value={covered || !focused}><Screen edges={IOS ? BORDAS_IOS : BORDAS_SEM_TOPO}>
      {list ? <FlatList
        {...list}
        ListHeaderComponent={<View style={styles.listHeader}>{children}</View>}
        ListFooterComponent={footer}
        onScroll={scrolled}
        scrollEventThrottle={100}
        refreshControl={refreshControl}
        style={IOS ? undefined : { marginTop: cabecalho }}
        contentInsetAdjustmentBehavior={IOS ? 'automatic' : undefined}
        contentContainerStyle={styles.listContent}
        keyboardShouldPersistTaps="handled"
      /> : <ScrollView
        ref={scrollRef}
        stickyHeaderIndices={stickyHeaderIndices}
        refreshControl={refreshControl}
        onScroll={scrolled}
        scrollEventThrottle={100}
        style={IOS ? undefined : { marginTop: cabecalho }}
        contentInsetAdjustmentBehavior={IOS ? 'automatic' : undefined}
        contentContainerStyle={styles.conteudo}
        keyboardShouldPersistTaps="handled"
      >
        {children}
      </ScrollView>}
    </Screen></TourHidden.Provider>
  );
}

const styles = StyleSheet.create((theme) => ({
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
