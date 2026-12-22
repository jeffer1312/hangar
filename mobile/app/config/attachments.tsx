import { Box, ConfigRow, ServerConfigPage } from '../../src/features/config/ServerConfigParts';
import { useServerConfig } from '../../src/features/config/serverConfig';
import { MediaCacheSection } from '../../src/features/attachments/MediaCacheSection';

export default function Attachments() {
  const cfg = useServerConfig();
  return (
    <ServerConfigPage cfg={cfg} extra={<MediaCacheSection />}>
      <Box><ConfigRow cfg={cfg} k="upload_retention_days" /></Box>
    </ServerConfigPage>
  );
}
