import { prefs } from '../../stores/prefs';

// "Como funciona" escondido vale para este aparelho, como os outros avisos que a pessoa dispensa.
const KEY = 'integrations.howHidden';

export function readHowHidden(): boolean {
  try { return prefs.getBoolean(KEY) === true; } catch { return false; /* sem armazenamento: aparece */ }
}

export function saveHowHidden(hidden: boolean): void {
  try { prefs.set(KEY, hidden); } catch { /* sem armazenamento: vale até fechar o app */ }
}
