import { Share } from 'react-native';
import { toast } from '../../ui/Toast';
import { errorText } from '../../net/errorText';
import * as m from '@hangar/core/src/paraglide/messages';

export type InstallOs = 'windows' | 'unix';

export const INSTALL_COMMAND: Record<InstallOs, string> = {
  windows: 'irm https://raw.githubusercontent.com/jeffer1312/hangar/main/bootstrap.ps1 | iex',
  unix: 'curl -fsSL https://raw.githubusercontent.com/jeffer1312/hangar/main/bootstrap.sh | bash',
};
export const installOsLabel = (os: InstallOs) => (os === 'windows' ? m.install_os_windows() : m.install_os_unix());

/** Manda o endereço e o comando do sistema escolhido; sem escolha, os dois. */
export async function shareInstall(os?: InstallOs) {
  const systems: InstallOs[] = os ? [os] : ['windows', 'unix'];
  const message = [m.install_share({ link: 'https://hangar.dev.br' }), ...systems.map((item) => `${installOsLabel(item)}:\n${INSTALL_COMMAND[item]}`)].join('\n\n');
  try { await Share.share({ message }); }
  catch (error) { toast.erro(errorText(error)); }
}
