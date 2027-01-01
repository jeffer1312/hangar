import { RootLayer } from '../../ui/RootLayer';
import { Lightbox, type LightboxProps } from './Lightbox';

// O Lightbox é camada absoluta: dentro de uma bolha ele ficaria do tamanho dela. `media` nulo = visor fechado.
export function LightboxModal({ media, onClose }: { media: Omit<LightboxProps, 'visible' | 'onClose'> | null; onClose: () => void }) {
  return media ? <RootLayer transparent onClose={onClose}><Lightbox visible {...media} onClose={onClose} /></RootLayer> : null;
}
