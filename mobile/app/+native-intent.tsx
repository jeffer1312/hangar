import { isOAuthCallbackLink, parseInviteLink, parseOAuthCallback } from '@hangar/core';

export function redirectSystemPath({ path }: { path: string; initial: boolean }): string {
  // Retorno do login pelo app: só code/error e state seguem; sem eles a tela diz que o login expirou.
  if (isOAuthCallbackLink(path)) {
    const oauth = parseOAuthCallback(path);
    return oauth ? `/slack/callback?${new URLSearchParams(Object.entries(oauth))}` : '/slack/callback';
  }
  const invite = parseInviteLink(path);
  if (invite) return `/convite/${invite.code}?link=${encodeURIComponent(path)}`;

  try {
    const url = new URL(path);
    const isApp = url.protocol === 'hangar:';
    // O endereço que o expo-sharing abre é sempre o mesmo: o `at` separa um compartilhamento do outro.
    if (isApp && url.hostname === 'expo-sharing') return `/share-to?at=${Date.now()}`;
    // Só o que a tela usa segue; quem confere se há pedido aberto é ela.
    if (isApp && url.hostname === 'connect-login') {
      const kept = ['code', 'error'].flatMap((key) => { const value = url.searchParams.get(key); return value ? [[key, value]] : []; });
      return `/connect-login?${new URLSearchParams(kept)}`;
    }
    if (isApp && url.hostname === 'importar') {
      if (url.username || url.password || url.port || url.pathname && url.pathname !== '/'
        || path.split('#')[0].includes('?')) return '/importar';
      return `/importar${url.hash}`;
    }
    const isInvitePath = url.pathname === '/convite' || url.pathname.startsWith('/convite/');
    if (isApp && url.host !== 'convite' && url.pathname.startsWith('/convite/') && !url.username && !url.password) {
      // Conserva query e fragmento para validar o convite inteiro.
      const suffix = path.slice(path.indexOf('/convite/') + '/convite/'.length);
      const canonical = `hangar://convite/${url.host}/${suffix}`;
      const aliasInvite = parseInviteLink(canonical);
      if (aliasInvite) return `/convite/${aliasInvite.code}?link=${encodeURIComponent(canonical)}`;
    }
    if ((isApp && (url.host === 'convite' || isInvitePath))
      || ((url.protocol === 'http:' || url.protocol === 'https:') && isInvitePath)) {
      return '/convite/invalid';
    }
  } catch {
    const isInvite = /^(?:hangar:\/\/convite(?:[/?#]|$)|(?:hangar|https?):\/\/[^/?#]*\/convite(?:[/?#]|$))/i.test(path.trim());
    return isInvite ? '/convite/invalid' : path;
  }
  return path;
}
