import { Linking } from 'react-native';

/** Mantém a política dos links da conversa, inclusive o correio já aceito pelo Markdown. */
export function openTextLink(url: string, onError?: (message: string) => void) {
  if (!/^(https?|mailto):/i.test(url)) return;
  void Linking.openURL(url).catch(async (error: unknown) => {
    const report = onError ?? (await import('../ui/Toast')).toast.erro;
    report(error instanceof Error ? error.message : String(error));
  });
}

export const onMarkdownLinkPress = ({ url }: { url: string }) => openTextLink(url);
