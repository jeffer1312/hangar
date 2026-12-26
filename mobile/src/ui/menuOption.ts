import { Platform } from 'react-native';
import * as m from '@hangar/core/src/paraglide/messages';

/** Opção de escolha única num MenuView. O PopupMenu do Android não marca opção: a atual vem dita no título. */
export const menuOption = (id: string, label: string, selected: boolean) => ({
  id, title: selected && Platform.OS === 'android' ? m.mobile_queue_mode_selected({ mode: label }) : label,
  state: selected ? 'on' as const : 'off' as const,
});
