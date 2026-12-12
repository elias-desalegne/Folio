import React, { useCallback, useEffect, useState } from 'react';
import {
  Camera,
  Check,
  Download,
  FileText,
  Film,
  FolderOpen,
  HardDrive,
  Image,
  KeyRound,
  QrCode,
  RefreshCw,
  ShieldCheck,
  Smartphone,
  Unlink,
  Wifi,
  X,
} from 'lucide-react';
import type {
  DiscoveredPhone,
  FileEntry,
  NavDirection,
  PendingPairingSession,
  PhoneStatus,
} from '../types';
import { api } from '../api';
import { formatBytes } from '../utils/format';

interface PhoneHomeViewProps {
  status: PhoneStatus | null;
  navDirection: NavDirection;
  navKey: number;
  onNavigate: (path: string, dir?: NavDirection) => void;
  onQuickLook: (entry: FileEntry) => void;
  onOpenExternal: (entry: FileEntry) => void;
  onOpenPairingModal: () => void;
  onStatusChange: (next: PhoneStatus) => void;
  onToast: (msg: string) => void;
}

export const PhoneHomeView: React.FC<PhoneHomeViewProps> = ({
  status,
  navDirection,
  navKey,
  onNavigate,
  onQuickLook,
  onOpenExternal,
  onOpenPairingModal,
  onStatusChange,
  onToast,
}) => {
  const [recentPhotos, setRecentPhotos] = useState<FileEntry[]>([]);
  const [loadingPhotos, setLoadingPhotos] = useState(false);
  const [syncing, setSyncing] = useState(false);
  const [updatingApp, setUpdatingApp] = useState(false);

  useEffect(() => {
    if (!status?.paired) {
      setRecentPhotos([]);
      return;
    }
    setLoadingPhotos(true);
    api
      .listDirectory('phone://photos', false)
      .then((items) => setRecentPhotos(items.slice(0, 24)))
      .catch(() => setRecentPhotos([]))
      .finally(() => setLoadingPhotos(false));
  }, [status?.paired, status?.connected]);

  const handleSyncNow = async () => {
    if (syncing) return;
    setSyncing(true);
    try {
      const next = await api.syncPhoneNow();
      onStatusChange(next);
      const items = await api.listDirectory('phone://photos', false);
      setRecentPhotos(items.slice(0, 24));
      onToast(
        next.connected
          ? `Connected to ${next.phoneName}`
          : 'Showing cached files — open Folio on your phone to reconnect'
      );
    } catch (e) {
      onToast(String(e));
    } finally {
      setSyncing(false);
    }
  };

  const handleUnpair = async () => {
    const ok = window.confirm(
      `Unpair ${status?.phoneName || 'your phone'} from Folio?`
    );
    if (!ok) return;
    try {
      const next = await api.unpairPhone();
      onStatusChange(next);
      onToast('Phone unpaired');
    } catch (e) {
      onToast(String(e));
    }
  };

  if (!status?.paired) {
    return (
      <div className="file-pane active-pane">
        <div className="file-scroll special-scroll">
          <div key={navKey} className={`nav-stage nav-${navDirection}`}>
            <div className="phone-onboard-hero">
              <div className="phone-onboard-badge">
                <Smartphone size={14} />
                <span>FOLIO PHONE</span>
              </div>
              <h2 className="phone-onboard-title">
                Connect Your Android Phone
              </h2>
              <p className="phone-onboard-sub">
                Browse your photos, downloads, and files wirelessly from Folio—encrypted
                end-to-end and ready whenever you are.
              </p>

              <div className="phone-onboard-actions">
                <button className="phone-primary-btn" onClick={onOpenPairingModal}>
                  <Smartphone size={16} />
                  <span>Pair Phone</span>
                </button>
              </div>
            </div>
          </div>
        </div>
      </div>
    );
  }

  const usedSpace = Math.max(0, status.totalSpace - status.availableSpace);
  const usedPct =
    status.totalSpace > 0 ? Math.min(100, (usedSpace / status.totalSpace) * 100) : 0;

  const transportLabel =
    status.transport === 'direct-lan'
      ? 'Connected · Wi-Fi'
      : status.transport === 'tailscale'
      ? 'Connected · Tailscale'
      : 'Offline Cache';

  const quickSpaces = [
    {
      title: 'Photos & Camera',
      sub: 'Camera roll & albums',
      path: 'phone://photos',
      icon: <Camera size={22} style={{ color: '#38bdf8' }} />,
      accent: 'rgba(56, 189, 248, 0.14)',
    },
    {
      title: 'Downloads',
      sub: 'Saved downloads',
      path: 'phone://downloads',
      icon: <Download size={22} style={{ color: '#60a5fa' }} />,
      accent: 'rgba(96, 165, 250, 0.14)',
    },
    {
      title: 'All Files',
      sub: 'Browse phone storage',
      path: 'phone://storage',
      icon: <HardDrive size={22} style={{ color: '#a5b4fc' }} />,
      accent: 'rgba(165, 180, 252, 0.14)',
    },
    {
      title: 'Pictures',
      sub: 'Screenshots & saved images',
      path: 'phone://storage/Pictures',
      icon: <Image size={22} style={{ color: '#34d399' }} />,
      accent: 'rgba(52, 211, 153, 0.14)',
    },
    {
      title: 'Documents',
      sub: 'PDFs & documents',
      path: 'phone://storage/Documents',
      icon: <FileText size={22} style={{ color: '#c084fc' }} />,
      accent: 'rgba(192, 132, 252, 0.14)',
    },
    {
      title: 'Videos',
      sub: 'Movies & clips',
      path: 'phone://storage/Movies',
      icon: <Film size={22} style={{ color: '#f472b6' }} />,
      accent: 'rgba(244, 114, 182, 0.14)',
    },
  ];

  return (
    <div className="file-pane active-pane">
      <div className="file-scroll special-scroll">
        <div key={navKey} className={`nav-stage nav-${navDirection}`}>
          <div className="phone-device-hero">
            <div className="phone-device-left">
              <div className={`phone-avatar ${status.connected ? 'online' : 'cached'}`}>
                <Smartphone size={26} />
                <span className={`phone-status-dot ${status.connected ? 'online' : 'cached'}`} />
              </div>
              <div className="phone-device-meta">
                <div className="phone-device-title-row">
                  <h3>{status.phoneName || 'Android Phone'}</h3>
                  <span
                    className={`phone-transport-pill ${
                      status.transport === 'direct-lan'
                        ? 'lan'
                        : status.transport === 'tailscale'
                        ? 'ts'
                        : 'cache'
                    }`}
                    title={`Encrypted · Key ${status.keyFingerprint}`}
                  >
                    <Wifi size={11} />
                    <span>{transportLabel}</span>
                  </span>
                </div>

                <div className="phone-storage-row">
                  <div className="drive-bar-track lg phone-bar">
                    <div
                      className={`drive-bar-fill ${usedPct > 88 ? 'warn' : ''}`}
                      style={{ width: `${usedPct.toFixed(1)}%` }}
                    />
                  </div>
                  <div className="phone-storage-caption">
                    <span>
                      {formatBytes(status.availableSpace)} free of {formatBytes(status.totalSpace)}
                    </span>
                  </div>
                </div>
              </div>
            </div>

            <div className="phone-device-actions">
              <button
                className="phone-act-btn"
                onClick={handleSyncNow}
                disabled={syncing}
                title="Refresh photos and check connection"
              >
                <RefreshCw size={14} className={syncing ? 'spin' : ''} />
                <span>{syncing ? 'Syncing…' : 'Sync'}</span>
              </button>
              <button
                className="phone-act-btn"
                onClick={onOpenPairingModal}
                title="Connection settings"
              >
                <KeyRound size={14} />
                <span>Connection</span>
              </button>
              <button
                className="phone-act-btn"
                disabled={updatingApp}
                onClick={async () => {
                  setUpdatingApp(true);
                  try {
                    const msg = await api.pushApkUpdateToPhone();
                    onToast(msg);
                  } catch (e) {
                    onToast(String(e));
                  } finally {
                    setUpdatingApp(false);
                  }
                }}
                title="Send latest Folio Companion APK wirelessly to your phone"
              >
                <Download size={14} />
                <span>{updatingApp ? 'Sending…' : 'Update App'}</span>
              </button>
              <button
                className="phone-act-btn danger"
                onClick={handleUnpair}
                title="Unpair phone"
              >
                <Unlink size={14} />
              </button>
            </div>
          </div>

          <div className="special-section-title">Folders</div>
          <div className="phone-spaces-grid">
            {quickSpaces.map((sp) => (
              <button
                key={sp.path}
                className="phone-space-card"
                onClick={() => onNavigate(sp.path, 'in')}
              >
                <div className="phone-space-icon" style={{ background: sp.accent }}>
                  {sp.icon}
                </div>
                <div className="phone-space-info">
                  <div className="phone-space-name">{sp.title}</div>
                  <div className="phone-space-sub">{sp.sub}</div>
                </div>
              </button>
            ))}
          </div>

          <div className="phone-photos-header">
            <div className="special-section-title" style={{ marginBottom: 0 }}>
              Recent Photos
            </div>
            <button
              className="phone-link-btn"
              onClick={() => onNavigate('phone://photos', 'in')}
            >
              <FolderOpen size={13} />
              <span>View all photos →</span>
            </button>
          </div>

          {loadingPhotos ? (
            <div className="empty-state" style={{ minHeight: 180 }}>
              <div className="spinner" />
              <span>Loading photos…</span>
            </div>
          ) : recentPhotos.length === 0 ? (
            <div className="phone-empty-photos">
              <Camera size={24} style={{ color: '#60a5fa', opacity: 0.7 }} />
              <div>
                <strong>No photos synced yet</strong>
                <p>
                  Open Folio on your phone, then click <strong>Sync</strong> to load your camera roll.
                </p>
              </div>
              <button
                className="phone-act-btn"
                onClick={handleSyncNow}
              >
                Sync Now
              </button>
            </div>
          ) : (
            <div className="gallery-grid phone-recent-grid">
              {recentPhotos.map((img) => (
                <div
                  key={img.path}
                  className="gallery-card"
                  draggable
                  onDragStart={(e) => {
                    e.dataTransfer.setData(
                      'application/x-velo-paths',
                      JSON.stringify([img.path])
                    );
                    e.dataTransfer.effectAllowed = 'copyMove';
                  }}
                  onClick={() => onQuickLook(img)}
                  onDoubleClick={() => onOpenExternal(img)}
                  title={img.name}
                >
                  <img
                    src={api.toAssetUrl(img.path, false)}
                    alt={img.name}
                    loading="lazy"
                    decoding="async"
                  />
                  <div className="gallery-caption">{img.name}</div>
                </div>
              ))}
            </div>
          )}
        </div>
      </div>
    </div>
  );
};

interface PhonePairingModalProps {
  open: boolean;
  status: PhoneStatus | null;
  onClose: () => void;
  onPaired: (next: PhoneStatus) => void;
  onToast: (msg: string) => void;
}

export const PhonePairingModal: React.FC<PhonePairingModalProps> = ({
  open,
  status,
  onClose,
  onPaired,
  onToast,
}) => {
  const [session, setSession] = useState<PendingPairingSession | null>(null);
  const [tab, setTab] = useState<'auto' | 'manual'>('auto');
  const [discovered, setDiscovered] = useState<DiscoveredPhone[]>([]);
  const [scanning, setScanning] = useState(false);
  const [selectedDevice, setSelectedDevice] = useState<DiscoveredPhone | null>(null);
  const [phonePin, setPhonePin] = useState('');
  const [phoneIp, setPhoneIp] = useState(status?.lanIp || '');
  const [tailscaleIp, setTailscaleIp] = useState(status?.tailscaleIp || '');
  const [busy, setBusy] = useState(false);

  const scanPhones = useCallback(() => {
    setScanning(true);
    api
      .discoverUnpairedPhones()
      .then((list) => {
        setDiscovered(list);
        if (list.length === 1) {
          setSelectedDevice((prev) => prev || list[0]);
        }
      })
      .catch(() => {})
      .finally(() => setScanning(false));
  }, []);

  useEffect(() => {
    if (!open) return;
    setPhonePin('');
    if (status?.lanIp) setPhoneIp(status.lanIp);
    if (status?.tailscaleIp) setTailscaleIp(status.tailscaleIp);
    scanPhones();
    api
      .startPhonePairing()
      .then((s) => setSession(s))
      .catch((e) => onToast(String(e)));
  }, [open, status?.lanIp, status?.tailscaleIp, scanPhones, onToast]);

  // Poll for phone-initiated pairing completion while modal is open
  useEffect(() => {
    if (!open) return;
    const baselineFingerprint = status?.keyFingerprint || '';
    const timer = window.setInterval(async () => {
      try {
        const latest = await api.getPhoneStatus(false);
        if (
          latest.paired &&
          latest.keyFingerprint &&
          latest.keyFingerprint !== baselineFingerprint
        ) {
          onPaired(latest);
          onToast(`Connected to ${latest.phoneName}`);
          onClose();
        }
      } catch {
        // ignore
      }
    }, 1000);
    return () => window.clearInterval(timer);
  }, [open, status?.keyFingerprint, onPaired, onToast, onClose]);

  if (!open) return null;

  const handlePairDiscovered = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!selectedDevice) return;
    if (phonePin.trim().length !== 6) {
      onToast(`Enter the 6-digit PIN shown in Folio on ${selectedDevice.phoneName}`);
      return;
    }
    setBusy(true);
    try {
      const next = await api.completePhonePairingDirect({
        phoneIp: selectedDevice.lanIp || selectedDevice.tailscaleIp || '',
        phoneTailscaleIp: selectedDevice.tailscaleIp || null,
        port: selectedDevice.port || 48210,
        pinCode: phonePin.trim(),
        sharedSecret: session?.pairingSecretHex || null,
      });
      onPaired(next);
      onToast(`Connected to ${next.phoneName}`);
      onClose();
    } catch (err) {
      onToast(String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleDirectPair = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!phoneIp.trim() && !tailscaleIp.trim()) {
      onToast('Enter your phone Wi-Fi IP or Tailscale IP');
      return;
    }
    if (phonePin.trim().length !== 6) {
      onToast('Enter the 6-digit PIN shown in Folio on your phone');
      return;
    }
    setBusy(true);
    try {
      const primaryIp = phoneIp.trim() || tailscaleIp.trim();
      const next = await api.completePhonePairingDirect({
        phoneIp: primaryIp,
        phoneTailscaleIp: tailscaleIp.trim() || null,
        port: 48210,
        pinCode: phonePin.trim(),
        sharedSecret: session?.pairingSecretHex || null,
      });
      onPaired(next);
      onToast(`Connected to ${next.phoneName}`);
      onClose();
    } catch (err) {
      onToast(String(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div
        className="modal-window phone-pair-modal"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="modal-header">
          <div className="modal-title-row">
            <Smartphone size={18} style={{ color: '#38bdf8' }} />
            <span>{status?.paired ? 'Phone Connection' : 'Pair Android Phone'}</span>
          </div>
          <button className="ql-btn close" onClick={onClose}>
            <X size={15} />
          </button>
        </div>

        <div className="phone-pair-tabs">
          <button
            className={`phone-pair-tab ${tab === 'auto' ? 'active' : ''}`}
            onClick={() => setTab('auto')}
          >
            <QrCode size={14} />
            <span>Nearby &amp; Automatic</span>
          </button>
          <button
            className={`phone-pair-tab ${tab === 'manual' ? 'active' : ''}`}
            onClick={() => setTab('manual')}
          >
            <Wifi size={14} />
            <span>Manual IP / Tailscale</span>
          </button>
        </div>

        <div className="modal-body phone-pair-body">
          {tab === 'auto' ? (
            <div className="phone-auto-pair-stack">
              <div className="phone-discovered-section">
                <div className="phone-discovered-hdr">
                  <strong>Phones on your Wi-Fi</strong>
                  <button
                    type="button"
                    className="phone-link-btn"
                    onClick={scanPhones}
                    disabled={scanning}
                  >
                    <RefreshCw size={12} className={scanning ? 'spin' : ''} />
                    <span>{scanning ? 'Scanning…' : 'Scan again'}</span>
                  </button>
                </div>

                {discovered.length === 0 ? (
                  <div className="phone-discovered-empty">
                    {scanning
                      ? 'Looking for Folio open on your Android phone…'
                      : 'Open the Folio app on your Android phone on the same Wi-Fi, or pair from your phone using the PIN below.'}
                  </div>
                ) : (
                  <div className="phone-discovered-list">
                    {discovered.map((dev) => {
                      const active = selectedDevice?.phoneDeviceId === dev.phoneDeviceId;
                      return (
                        <button
                          type="button"
                          key={dev.phoneDeviceId}
                          className={`phone-discovered-card ${active ? 'selected' : ''}`}
                          onClick={() => setSelectedDevice(dev)}
                        >
                          <Smartphone size={18} style={{ color: '#38bdf8' }} />
                          <div className="phone-discovered-meta">
                            <strong>{dev.phoneName}</strong>
                            <span>{dev.lanIp || dev.tailscaleIp}</span>
                          </div>
                          {active && <Check size={15} style={{ color: '#4ade80' }} />}
                        </button>
                      );
                    })}
                  </div>
                )}

                {selectedDevice && (
                  <form className="phone-pin-inline-form" onSubmit={handlePairDiscovered}>
                    <input
                      type="text"
                      inputMode="numeric"
                      maxLength={6}
                      className="phone-input pin"
                      placeholder={`6-digit PIN on ${selectedDevice.phoneName}`}
                      value={phonePin}
                      onChange={(e) => setPhonePin(e.target.value.replace(/\D/g, ''))}
                      autoFocus
                    />
                    <button type="submit" className="phone-primary-btn" disabled={busy}>
                      <ShieldCheck size={15} />
                      <span>{busy ? 'Connecting…' : 'Connect'}</span>
                    </button>
                  </form>
                )}
              </div>

              {session && (
                <div className="phone-pc-pin-card">
                  <div className="phone-qr-mini">
                    {session.qrSvg ? (
                      <div
                        className="phone-qr-svg"
                        dangerouslySetInnerHTML={{ __html: session.qrSvg }}
                      />
                    ) : (
                      <div className="spinner" />
                    )}
                  </div>
                  <div className="phone-pc-pin-info">
                    <span className="phone-ticket-lbl">Or select this PC on your phone &amp; enter:</span>
                    <div className="phone-ticket-pin-lg">{session.pinCode}</div>
                    <span className="phone-input-hint">
                      {session.laptopName} · {session.laptopLanIps[0] || session.laptopTailscaleIp || 'Wi-Fi'}
                    </span>
                  </div>
                </div>
              )}
            </div>
          ) : (
            <form className="phone-manual-form" onSubmit={handleDirectPair}>
              <div className="phone-form-group">
                <label>Phone Wi-Fi IP</label>
                <input
                  type="text"
                  className="phone-input"
                  placeholder="e.g. 192.168.0.42"
                  value={phoneIp}
                  onChange={(e) => setPhoneIp(e.target.value)}
                />
              </div>

              <div className="phone-form-group">
                <label>Phone Tailscale IP (Optional)</label>
                <input
                  type="text"
                  className="phone-input"
                  placeholder="e.g. 100.101.102.103"
                  value={tailscaleIp}
                  onChange={(e) => setTailscaleIp(e.target.value)}
                />
              </div>

              <div className="phone-form-group">
                <label>6-Digit PIN shown on your phone</label>
                <input
                  type="text"
                  inputMode="numeric"
                  maxLength={6}
                  className="phone-input pin"
                  placeholder="6-digit PIN"
                  value={phonePin}
                  onChange={(e) => setPhonePin(e.target.value.replace(/\D/g, ''))}
                />
              </div>

              {status?.paired && status.keyFingerprint && (
                <div className="phone-security-callout">
                  <ShieldCheck size={14} />
                  <span>
                    Currently paired with <strong>{status.phoneName}</strong> · Key {status.keyFingerprint}
                  </span>
                </div>
              )}

              <div className="modal-footer">
                <button type="button" className="ql-btn" onClick={onClose}>
                  Cancel
                </button>
                <button type="submit" className="phone-primary-btn" disabled={busy}>
                  <ShieldCheck size={15} />
                  <span>{busy ? 'Connecting…' : 'Connect'}</span>
                </button>
              </div>
            </form>
          )}
        </div>
      </div>
    </div>
  );
};
