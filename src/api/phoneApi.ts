import { invoke, convertFileSrc } from '@tauri-apps/api/core';
import type {
  DiscoveredPhone,
  NotificationSnapshot,
  PendingPairingSession,
  PhoneStatus,
} from '../types';

let phoneMediaPort = 0;
let phoneMediaToken = '';

export function syncMediaProxyFromStatus(st: PhoneStatus): PhoneStatus {
  if (st.mediaProxyPort > 0 && st.mediaSessionToken) {
    phoneMediaPort = st.mediaProxyPort;
    phoneMediaToken = st.mediaSessionToken;
  }
  return st;
}

export const phoneApi = {
  toAssetUrl: (path: string, fullRes = false) => {
    if (path.startsWith('phone://')) {
      if (phoneMediaPort > 0 && phoneMediaToken) {
        const endpoint = fullRes ? 'file' : 'thumb';
        return `http://127.0.0.1:${phoneMediaPort}/${endpoint}?path=${encodeURIComponent(
          path
        )}&st=${encodeURIComponent(phoneMediaToken)}`;
      }
      return '';
    }
    return convertFileSrc(path);
  },

  getPhoneStatus: (refreshLive = false) =>
    invoke<PhoneStatus>('get_phone_status', { refreshLive }).then(syncMediaProxyFromStatus),

  discoverUnpairedPhones: () => invoke<DiscoveredPhone[]>('discover_unpaired_phones'),

  startPhonePairing: () => invoke<PendingPairingSession>('start_phone_pairing'),

  completePhonePairingDirect: (params: {
    phoneIp: string;
    phoneTailscaleIp?: string | null;
    port?: number;
    pinCode: string;
    sharedSecret?: string | null;
  }) =>
    invoke<PhoneStatus>('complete_phone_pairing_direct', params).then(syncMediaProxyFromStatus),

  unpairPhone: () => invoke<PhoneStatus>('unpair_phone').then(syncMediaProxyFromStatus),

  syncPhoneNow: () => invoke<PhoneStatus>('sync_phone_now').then(syncMediaProxyFromStatus),

  sendToPhone: (sources: string[], targetUri = 'phone://downloads') =>
    invoke<string[]>('send_to_phone', { sources, targetUri }),

  pushApkUpdateToPhone: (apkPath?: string) =>
    invoke<string>('push_apk_update_to_phone', { apkPath: apkPath ?? null }),

  getPhoneNotifications: () => invoke<NotificationSnapshot>('get_phone_notifications'),

  replyPhoneNotification: (
    key: string,
    actionIndex: number,
    source: string,
    replyText: string
  ) =>
    invoke<boolean>('reply_phone_notification', {
      key,
      actionIndex,
      source,
      replyText,
    }),

  triggerPhoneNotificationAction: (key: string, actionIndex: number, source: string) =>
    invoke<boolean>('trigger_phone_notification_action', {
      key,
      actionIndex,
      source,
    }),

  dismissPhoneNotification: (key: string, alsoOnPhone: boolean) =>
    invoke<boolean>('dismiss_phone_notification', { key, alsoOnPhone }),

  clearAllPhoneNotifications: (alsoOnPhone: boolean) =>
    invoke<boolean>('clear_all_phone_notifications', { alsoOnPhone }),

  setNotificationPreferences: (
    twoWayDismiss: boolean,
    mutedPackages: string[],
    mutedSenders?: string[],
    dndEnabled?: boolean
  ) =>
    invoke<{
      twoWayDismiss: boolean;
      mutedPackages: string[];
      mutedSenders: string[];
      dndEnabled: boolean;
    }>('set_notification_preferences', {
      twoWayDismiss,
      mutedPackages,
      ...(mutedSenders !== undefined ? { mutedSenders } : {}),
      ...(dndEnabled !== undefined ? { dndEnabled } : {}),
    }),

  copyTextToClipboard: (text: string) => invoke<void>('copy_text_to_clipboard', { text }),

  copyBase64ImageToClipboard: (dataBase64: string) =>
    invoke<void>('copy_base64_image_to_clipboard', { dataBase64 }),

  hideNotifOverlay: () => invoke<void>('hide_notif_overlay'),

  openNotifOverlay: () => invoke<void>('open_notif_overlay'),

  toggleNotifOverlay: () => invoke<void>('toggle_notif_overlay'),

  resizeNotifOverlay: (height: number) =>
    invoke<void>('resize_notif_overlay', { height }),

  hideNotifToast: () => invoke<void>('hide_notif_toast'),

  resizeNotifToast: (height: number) =>
    invoke<void>('resize_notif_toast', { height }),
};
