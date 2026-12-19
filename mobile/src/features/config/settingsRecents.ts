import { create } from 'zustand';
import { prefs } from '../../stores/prefs';
import { SETTINGS_PAGES, type SettingsPageId } from './settingsPages';

const KEY = 'settings.recentPages';
const MAX_RECENTS = 4;

function isPageId(value: unknown): value is SettingsPageId {
  return typeof value === 'string' && Object.prototype.hasOwnProperty.call(SETTINGS_PAGES, value);
}

function readStored(): SettingsPageId[] {
  const raw = prefs.getString(KEY);
  if (!raw) return [];
  try {
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    const unique: SettingsPageId[] = [];
    for (const item of parsed) {
      if (isPageId(item) && !unique.includes(item)) {
        unique.push(item);
        if (unique.length >= MAX_RECENTS) break;
      }
    }
    return unique;
  } catch {
    return [];
  }
}

export const useSettingsRecents = create<{
  recents: SettingsPageId[];
  record: (page: SettingsPageId) => void;
}>((set, get) => ({
  recents: readStored(),
  record(page) {
    if (!isPageId(page)) return;
    const next = [page, ...get().recents.filter((id) => id !== page)].slice(0, MAX_RECENTS);
    prefs.set(KEY, JSON.stringify(next));
    set({ recents: next });
  },
}));

export function _resetRecentsForTests() {
  prefs.remove(KEY);
  useSettingsRecents.setState({ recents: [] });
}
