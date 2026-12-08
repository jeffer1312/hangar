import { memo, useEffect, useMemo, useState } from 'react';
import { Text, View } from 'react-native';
import { Image } from 'expo-image';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { orgPhotoSources, orgThumbnailKnown, orgThumbnailUri, personName, type OrgPhotoSource, type Server } from '@hangar/core';
import { useSettingsColors } from '../config/colors';
import { initials } from '../sessions/drawerMenu';

interface Props {
  /** Servidor que busca a miniatura; sem ele, vale só o endereço. */
  server: Server | null | undefined;
  /** Empresa pela qual a miniatura é pedida. */
  slug: string | null | undefined;
  account: string;
  displayName: string | null | undefined;
  avatarUrl: string | null | undefined;
  avatarVersion: number | null | undefined;
  size: number;
}

/** Foto da pessoa da empresa: a miniatura, senão o endereço do perfil, senão as iniciais (a mesma ordem do nativo).
 *  Fonte que falha passa para a seguinte. Decorativa: o nome já está ao lado. */
export const OrgPhoto = memo(function OrgPhoto({ server, slug, account, displayName, avatarUrl, avatarVersion, size }: Props) {
  const sources = useMemo(
    () => orgPhotoSources(server ? slug : null, avatarUrl, avatarVersion),
    [server, slug, avatarUrl, avatarVersion],
  );
  // O passo vale só para as fontes em que foi dado: fontes novas recomeçam do 0 no mesmo render.
  const [at, setAt] = useState({ sources, step: 0 });
  const step = at.sources === sources ? at.step : 0;
  const next = () => setAt((prev) => ({ sources, step: (prev.sources === sources ? prev.step : 0) + 1 }));
  const [uri, setUri] = useState(() => knownUri(sources[0], server, account, avatarVersion));

  useEffect(() => {
    const source = sources[step];
    const known = knownUri(source, server, account, avatarVersion);
    setUri(known);
    if (known || source?.kind !== 'thumbnail' || !server) return;
    let alive = true;
    void orgThumbnailUri(server, source.slug, account, avatarVersion ?? 0).then((found) => {
      if (!alive) return;
      if (found) setUri(found);
      else next();
    });
    return () => { alive = false; };
    // `next` só lê `sources`, que já está aqui.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sources, step, server, account, avatarVersion]);

  return <PersonCircle uri={uri} name={personName({ account, display_name: displayName })} size={size} onError={next} />;
});

/** O endereço da fonte sem esperar: o https direto ou a miniatura já buscada; null = iniciais por enquanto. */
function knownUri(
  source: OrgPhotoSource | undefined,
  server: Server | null | undefined,
  account: string,
  avatarVersion: number | null | undefined,
): string | null {
  if (!source) return null;
  if (source.kind === 'url') return source.url;
  return server ? orgThumbnailKnown(server, account, avatarVersion ?? 0) : null;
}

// Abaixo disto duas letras não cabem no círculo e cresceriam com a fonte do sistema: fica só a cor.
const MIN_INITIALS_SIZE = 20;

/** O círculo da pessoa: a imagem, ou as iniciais do nome no mesmo tamanho (só a cor no círculo pequeno). */
export function PersonCircle({ uri, name, size, onError }: { uri: string | null; name: string; size: number; onError?: () => void }) {
  const c = useSettingsColors();
  const { theme } = useUnistyles();
  const box = { width: size, height: size, borderRadius: size / 2 };
  if (uri) {
    return (
      <Image
        source={{ uri }}
        contentFit="cover"
        cachePolicy="memory-disk"
        accessible={false}
        onError={onError}
        style={[styles.photo, box, { borderColor: c.borderStrong }]}
      />
    );
  }
  return (
    <View
      accessibilityElementsHidden
      importantForAccessibility="no-hide-descendants"
      style={[styles.photo, styles.initials, box, { backgroundColor: c.accentDim, borderColor: c.borderStrong }]}
    >
      {size >= MIN_INITIALS_SIZE ? (
        <Text style={[styles.initialsText, { color: c.accentText, fontSize: size >= 40 ? theme.base.text.base : theme.base.text.xs }]}>
          {initials(name)}
        </Text>
      ) : null}
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  photo: { borderWidth: StyleSheet.hairlineWidth, overflow: 'hidden' },
  initials: { alignItems: 'center', justifyContent: 'center' },
  initialsText: { fontWeight: theme.base.weight.semibold },
}));
