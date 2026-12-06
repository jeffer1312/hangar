import { LiveVoiceRoot } from '../voice/LiveVoiceRoot';
import { VaultRequestSheet } from '../vault/VaultRequests';
import { IntegrationRequestSheet } from '../integrations/IntegrationRequests';
import { OutboxRequestSheet } from '../whatsapp/OutboxRequests';
import { CompanyInvitesSheet } from '../company/CompanyInvites';
import { PairAccessNotices } from '../pair/PairAccessNotices';
import { TelemetryNoticeHost } from '../machines/TelemetryNotice';
import { TourHost } from '../tour/TourHost';

/**
 * Overlays globais montados após o primeiro frame para tirar da avaliação e do render inicial
 * do boot módulos que não aparecem no Frame 0 (voz, cofre, integrações, WhatsApp, convites, acesso do par, telemetria e tour).
 */
export default function DeferredOverlays({ tourEnabled }: { tourEnabled: boolean }) {
  return (
    <>
      <LiveVoiceRoot />
      <VaultRequestSheet />
      <IntegrationRequestSheet />
      <OutboxRequestSheet />
      <CompanyInvitesSheet />
      <PairAccessNotices />
      <TelemetryNoticeHost />
      <TourHost enabled={tourEnabled} />
    </>
  );
}
