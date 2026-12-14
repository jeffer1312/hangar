import { NativeModule, requireOptionalNativeModule } from 'expo';

declare class NativeCrashReportModule extends NativeModule<{ crash: () => void }> {
  /** A última queda nativa ainda não gravada pelo JS, em JSON. */
  pending(): string | null;
  /** Apaga a queda já gravada; uma mais nova, com outro JSON, fica. */
  consume(json: string): void;
}

/** null no Android, na web e em binário sem o módulo. */
export default requireOptionalNativeModule<NativeCrashReportModule>('NativeCrashReport');
