export interface PhoneStatus {
  paired: boolean;
  connected: boolean;
  transport: 'direct-lan' | 'tailscale' | 'offline-cache' | 'unpaired' | string;
  activeEndpoint?: string | null;
  latencyMs?: number | null;
  phoneName: string;
  phoneModel: string;
  lanIp: string;
  tailscaleIp?: string | null;
  keyFingerprint: string;
  totalSpace: number;
  availableSpace: number;
  photoCount: number;
  cachedThumbCount: number;
  lastSyncMs: number;
  mediaProxyPort: number;
  mediaSessionToken: string;
  securityMode: string;
}

export interface DiscoveredPhone {
  phoneDeviceId: string;
  phoneName: string;
  phoneModel: string;
  lanIp: string;
  tailscaleIp?: string | null;
  port: number;
  paired: boolean;
}

export interface PendingPairingSession {
  sessionId: string;
  laptopDeviceId: string;
  laptopName: string;
  laptopLanIps: string[];
  laptopTailscaleIp?: string | null;
  callbackPort: number;
  pairingSecretHex: string;
  pinCode: string;
  qrSvg: string;
  qrPayload: string;
  expiresAtMs: number;
}

export interface PhoneNotifMessage {
  sender: string;
  text: string;
  timeMs: number;
}

export interface PhoneNotifAction {
  index: number;
  source: 'main' | 'wearable' | string;
  title: string;
  hasRemoteInput: boolean;
  remoteInputLabel: string;
}

export interface PhoneNotification {
  key: string;
  packageName: string;
  appName: string;
  title: string;
  text: string;
  postTimeMs: number;
  messages: PhoneNotifMessage[];
  lines: string[];
  links: string[];
  otpCode?: string | null;
  imageBase64?: string | null;
  avatarBase64?: string | null;
  appIconBase64?: string | null;
  phoneName?: string | null;
  isGroupSummary?: boolean;
  groupKey?: string;
  actions: PhoneNotifAction[];
  dismissed: boolean;
}

export interface NotificationSnapshot {
  active: PhoneNotification[];
  history: PhoneNotification[];
  twoWayDismiss: boolean;
  mutedPackages: string[];
  mutedSenders?: string[];
  dndEnabled?: boolean;
}
