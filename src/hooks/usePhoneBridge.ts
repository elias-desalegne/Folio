import { useCallback, useEffect, useRef, useState } from 'react';
import { listen } from '@tauri-apps/api/event';
import type { PhoneStatus } from '../types';
import { api, syncMediaProxyFromStatus } from '../api';

export interface ReceivedTransferInfo {
  name: string;
  path: string;
  size: number;
  phoneName: string;
}

export function usePhoneBridge(
  showToast: (msg: string) => void,
  onForegroundResume: () => void
) {
  const [phoneStatus, setPhoneStatus] = useState<PhoneStatus | null>(null);
  const [phonePairingOpen, setPhonePairingOpen] = useState(false);
  const [receivedTransfer, setReceivedTransfer] = useState<ReceivedTransferInfo | null>(null);
  const wasHiddenRef = useRef(false);
  const onForegroundResumeRef = useRef(onForegroundResume);
  onForegroundResumeRef.current = onForegroundResume;

  const updatePhoneStatusIfChanged = useCallback((next: PhoneStatus) => {
    setPhoneStatus((prev) => {
      if (
        prev &&
        prev.paired === next.paired &&
        prev.connected === next.connected &&
        prev.transport === next.transport &&
        prev.activeEndpoint === next.activeEndpoint &&
        prev.availableSpace === next.availableSpace &&
        prev.photoCount === next.photoCount &&
        prev.cachedThumbCount === next.cachedThumbCount &&
        prev.lastSyncMs === next.lastSyncMs &&
        prev.lanIp === next.lanIp &&
        prev.tailscaleIp === next.tailscaleIp
      ) {
        return prev;
      }
      return next;
    });
  }, []);

  useEffect(() => {
    api.getPhoneStatus(true).then(updatePhoneStatusIfChanged).catch(() => {});
  }, [updatePhoneStatusIfChanged]);

  // Listen for files & clipboard items pushed from paired Android phone
  useEffect(() => {
    const unlistenFiles = listen<ReceivedTransferInfo>('phone-file-received', (event) => {
      setReceivedTransfer(event.payload);
    });
    const unlistenClipboard = listen<{
      type: 'text' | 'image';
      text?: string;
      preview?: string;
      filename?: string;
      path?: string;
      phoneName: string;
    }>('phone-clipboard-received', (event) => {
      if (event.payload.type === 'text') {
        showToast(
          `Copied to clipboard from ${event.payload.phoneName}: "${event.payload.preview || event.payload.text || ''}"`
        );
      } else {
        showToast('Screenshot copied to clipboard · Ctrl+V to paste');
      }
    });

    return () => {
      unlistenFiles.then((fn) => fn()).catch(() => {});
      unlistenClipboard.then((fn) => fn()).catch(() => {});
    };
  }, [showToast]);

  // Real-time event-driven phone status push + visibility/focus refresh
  const isPhonePaired = Boolean(phoneStatus?.paired);
  const isPhoneConnected = Boolean(phoneStatus?.connected);

  useEffect(() => {
    const unlistenStatus = listen<PhoneStatus>('phone-status-changed', (event) => {
      if (event.payload) {
        updatePhoneStatusIfChanged(syncMediaProxyFromStatus(event.payload));
      }
    });
    return () => {
      unlistenStatus.then((fn) => fn()).catch(() => {});
    };
  }, [updatePhoneStatusIfChanged]);

  useEffect(() => {
    let timer: number | null = null;

    const startPolling = () => {
      if (timer !== null || document.hidden || !isPhonePaired) return;
      const intervalMs = isPhoneConnected ? 15000 : 4000;
      timer = window.setInterval(() => {
        if (!document.hidden) {
          api.getPhoneStatus(false).then(updatePhoneStatusIfChanged).catch(() => {});
        }
      }, intervalMs);
    };

    const stopPolling = () => {
      if (timer !== null) {
        window.clearInterval(timer);
        timer = null;
      }
    };

    const onWindowFocus = () => {
      if (isPhonePaired && !document.hidden) {
        api.getPhoneStatus(false).then(updatePhoneStatusIfChanged).catch(() => {});
      }
    };

    const onVisibilityChange = () => {
      if (document.hidden) {
        wasHiddenRef.current = true;
        stopPolling();
      } else {
        api.getPhoneStatus(isPhonePaired).then(updatePhoneStatusIfChanged).catch(() => {});
        if (wasHiddenRef.current) {
          wasHiddenRef.current = false;
          onForegroundResumeRef.current();
        }
        startPolling();
      }
    };

    startPolling();
    document.addEventListener('visibilitychange', onVisibilityChange);
    window.addEventListener('focus', onWindowFocus);
    return () => {
      stopPolling();
      document.removeEventListener('visibilitychange', onVisibilityChange);
      window.removeEventListener('focus', onWindowFocus);
    };
  }, [isPhonePaired, isPhoneConnected, updatePhoneStatusIfChanged]);

  return {
    phoneStatus,
    setPhoneStatus,
    phonePairingOpen,
    setPhonePairingOpen,
    receivedTransfer,
    setReceivedTransfer,
  };
}
