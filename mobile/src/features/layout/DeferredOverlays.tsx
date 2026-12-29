import { LiveVoiceRoot } from '../voice/LiveVoiceRoot';
import { VaultRequestSheet } from '../vault/VaultRequests';
import { IntegrationRequestSheet } from '../integrations/IntegrationRequests';
import { OutboxRequestSheet } from '../whatsapp/OutboxRequests';
import { CompanyInvitesSheet } from '../company/CompanyInvites';
import { PairAccessNotices } from '../pair/PairAccessNotices';
import { ConnectWatch } from '../connect/ConnectWatch';
import { TelemetryNoticeHost } from '../machines/TelemetryNotice';
import { TourHost } from '../tour/TourHost';
import { DecideOverlay } from '../mainMachine/Decide';
import { MainMachineGate } from '../mainMachine/MainMachineGate';

/**
 * Overlays globais montados após o primeiro frame para tirar da avaliação e do render inicial
 * do boot módulos que não aparecem no Frame 0 (voz, cofre, integrações, WhatsApp, convites, acesso do par, conta do Connect, telemetria, tour e máquina principal).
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
      <ConnectWatch />
      <TelemetryNoticeHost />
      <TourHost enabled={tourEnabled} />
      {/* Por último: cobre as outras camadas enquanto espera a escolha. */}
      <MainMachineGate />
      <DecideOverlay />
    </>
  );
}
