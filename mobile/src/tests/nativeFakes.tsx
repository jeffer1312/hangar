import { createElement, useState, useSyncExternalStore, type ReactNode } from 'react';

// Dublês de módulos nativos que o node não carrega: o tocador do expo-audio e o menu do sistema.

interface PlayerStatus { playing: boolean; duration: number; currentTime: number; error: string | null }

export class FakePlayer {
  status: PlayerStatus = { playing: false, duration: 0, currentTime: 0, error: null };
  source: unknown = null;
  private listeners = new Set<() => void>();
  subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => { this.listeners.delete(listener); };
  };
  update(patch: Partial<PlayerStatus>) {
    this.status = { ...this.status, ...patch };
    this.listeners.forEach((listener) => listener());
  }
  replace(source: unknown) { this.source = source; this.update({ duration: 62 }); }
  play() { this.update({ playing: true }); }
  pause() { if (this.status.playing) this.update({ playing: false }); }
  seekTo(currentTime: number) { this.update({ currentTime }); return Promise.resolve(); }
}

/** Na ordem em que os componentes montaram. */
export const players: FakePlayer[] = [];
export const audioModule = {
  useAudioPlayer: () => useState(() => {
    const player = new FakePlayer();
    players.push(player);
    return player;
  })[0],
  useAudioPlayerStatus: (player: FakePlayer) => useSyncExternalStore(player.subscribe, () => player.status),
};

interface MenuProps {
  title?: string;
  actions?: { id?: string; title: string; state?: string; attributes?: { disabled?: boolean } }[];
  onPressAction?: (event: { nativeEvent: { event: string } }) => void;
  children?: ReactNode;
}
const menus = new Map<string, MenuProps>();
export const menuModule = { MenuView: (props: MenuProps) => {
  if (props.title) menus.set(props.title, props);
  return createElement('div', { 'data-menu': props.title }, props.children);
} };
/** O menu aberto por aquele título, se ele está na tela. */
export function menuIn(container: HTMLElement, title: string) {
  if (![...container.querySelectorAll('[data-menu]')].some((el) => el.getAttribute('data-menu') === title)) return null;
  const { actions = [], onPressAction } = menus.get(title)!;
  return {
    ids: actions.map((action) => action.id),
    current: actions.find((action) => action.state === 'on')?.id,
    pick: (id: string) => {
      const action = actions.find((candidate) => candidate.id === id);
      if (!action || action.attributes?.disabled) throw new Error(`option-unavailable:${id}`);
      onPressAction?.({ nativeEvent: { event: id } });
    },
  };
}
