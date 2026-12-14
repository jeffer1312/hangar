import { NativeModule, requireOptionalNativeModule } from 'expo';

declare class NativeCrashReportModule extends NativeModule<{ crash: () => void }> {
  /** A última queda nativa ainda não lida, em JSON; lida, sai do aparelho. */
  takeLatest(): string | null;
}

/** null no Android, na web e em binário sem o módulo. */
export default requireOptionalNativeModule<NativeCrashReportModule>('NativeCrashReport');
