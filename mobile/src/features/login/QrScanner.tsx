import { useEffect, useState } from 'react';
import { ActivityIndicator, AppState, Linking, Platform, Pressable, Text, View } from 'react-native';
import { StyleSheet, useUnistyles } from 'react-native-unistyles';
import { CameraView, useCameraPermissions } from 'expo-camera';
import { registrarDiag } from '@hangar/core';
import { toast } from '../../ui/Toast';
import * as m from '@hangar/core/src/paraglide/messages';

export function QrScanner({ onScan, onClose, onTypeCode }: {
  onScan: (texto: string) => void; onClose: () => void; onTypeCode: () => void;
}) {
  const { theme } = useUnistyles();
  const [perm, request, refresh] = useCameraPermissions();
  // 'idle': o sistema ainda não perguntou nesta abertura; 'asking': aviso do sistema aberto; 'done': respondido.
  const [phase, setPhase] = useState<'idle' | 'asking' | 'done'>('idle');

  // App Store 5.1.1(iv): o pedido do sistema abre direto, sem tela nossa antes dele.
  useEffect(() => {
    if (!perm || perm.granted || !perm.canAskAgain || phase !== 'idle') return;
    setPhase('asking');
    request()
      .catch((e: unknown) => {
        registrarDiag({ evento: 'login.camera_request_failed', nivel: 'aviso', codigo: 'camera_permission_request_failed', detalhe: e instanceof Error ? e.message : String(e) });
      })
      .finally(() => setPhase('done'));
  }, [perm, request, phase]);

  // Voltando dos Ajustes com a câmera liberada, o leitor abre sem reabrir a folha.
  const granted = !!perm?.granted;
  useEffect(() => {
    if (granted) return;
    const subscription = AppState.addEventListener('change', (state) => {
      if (state === 'active') void refresh().catch(() => {});
    });
    return () => subscription.remove();
  }, [refresh, granted]);

  const denied = !!perm && !perm.granted && (phase === 'done' || (phase === 'idle' && !perm.canAskAgain));

  if (denied) {
    const openSettings = () => {
      Linking.openSettings().catch((e: unknown) => toast.erro(e instanceof Error ? e.message : m.erro_desconhecido()));
    };
    const ios = Platform.OS === 'ios';
    return (
      <View style={styles.center}>
        <Text accessibilityRole="alert" style={styles.msg}>{ios ? m.login_camera_denied() : m.login_camera_denied_android()}</Text>
        <Pressable style={styles.btn} onPress={openSettings} accessibilityRole="button">
          <Text style={styles.btnText}>{ios ? m.login_open_settings() : m.login_open_settings_android()}</Text>
        </Pressable>
        <Pressable style={styles.btnGhost} onPress={onTypeCode} accessibilityRole="button">
          <Text style={styles.btnGhostText}>{m.login_type_code()}</Text>
        </Pressable>
      </View>
    );
  }

  if (!perm?.granted) {
    // Enquanto o aviso do sistema está aberto: só o fundo.
    return (
      <View style={styles.center}>
        <ActivityIndicator color={theme.tokens.text.secondary} />
      </View>
    );
  }

  return (
    <View style={styles.full}>
      <CameraView
        style={styles.camera}
        barcodeScannerSettings={{ barcodeTypes: ['qr'] }}
        onBarcodeScanned={(e) => onScan(e.data)}
      />
      <Pressable style={styles.close} onPress={onClose}>
        <Text style={styles.closeText}>✕</Text>
      </Pressable>
    </View>
  );
}

const styles = StyleSheet.create((theme) => ({
  center: {
    flex: 1,
    justifyContent: 'center',
    alignItems: 'center',
    padding: theme.base.space[6],
    gap: theme.base.space[4],
    backgroundColor: theme.tokens.bg.base,
  },
  msg: {
    color: theme.tokens.text.primary,
    fontSize: theme.base.text.base,
    textAlign: 'center',
  },
  btn: {
    backgroundColor: theme.tokens.accent.base,
    paddingVertical: theme.base.space[3],
    paddingHorizontal: theme.base.space[6],
    borderRadius: theme.base.radius.md,
    minHeight: 44,
    justifyContent: 'center',
    alignItems: 'center',
  },
  btnText: {
    color: theme.ink.onAccent,
    fontSize: theme.base.text.base,
    fontWeight: theme.base.weight.semibold,
  },
  btnGhost: {
    minHeight: 44,
    justifyContent: 'center',
    paddingHorizontal: theme.base.space[4],
  },
  btnGhostText: {
    color: theme.tokens.accent.base,
    fontSize: theme.base.text.sm,
    fontWeight: theme.base.weight.medium,
  },
  full: { flex: 1, backgroundColor: '#000' },
  camera: { flex: 1 },
  close: {
    position: 'absolute',
    top: 50,
    right: 16,
    width: 44,
    height: 44,
    borderRadius: theme.base.radius.full,
    backgroundColor: 'rgba(0,0,0,0.5)',
    justifyContent: 'center',
    alignItems: 'center',
  },
  closeText: { color: '#fff', fontSize: theme.base.text.lg, fontWeight: theme.base.weight.semibold },
}));
