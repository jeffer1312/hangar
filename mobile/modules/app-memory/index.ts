import { NativeModule, requireOptionalNativeModule } from 'expo';

/** Em MB. `swap`, `native` e `java` só existem no Android. */
export interface AppMemory {
  /** O que o sistema cobra do app: PSS com swap no Android, `phys_footprint` no iOS. */
  used: number;
  swap?: number | null;
  native?: number | null;
  java?: number | null;
  /** Memória livre do aparelho; só no Android. */
  deviceFree?: number;
  /** Quanto o app ainda pode usar antes de o sistema encerrá-lo; só no iPhone. */
  appLeft?: number;
  total: number;
}

declare class AppMemoryModule extends NativeModule<{ warning: () => void }> {
  /** O evento `warning` (falta memória no aparelho) só sai no Android; no iPhone, use o `memoryWarning` do AppState. */
  read(): Promise<AppMemory>;
}

/** null na web e em binário sem o módulo. */
export default requireOptionalNativeModule<AppMemoryModule>('AppMemory');
