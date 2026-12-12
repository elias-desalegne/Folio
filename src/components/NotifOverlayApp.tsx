import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { listen } from '@tauri-apps/api/event';
import {
  BellOff,
  CheckCheck,
  Moon,
  Search,
  Smartphone,
  Trash2,
  X,
} from 'lucide-react';
import type { PhoneNotification } from '../types';
import { api } from '../api';
import { formatPackageLabel, imageDataUrl, NotificationGroupList } from './NotificationCard';

export const NotifOverlayApp: React.FC = () => {
  const [active, setActive] = useState<PhoneNotification[]>([]);
  const [history, setHistory] = useState<PhoneNotification[]>([]);
  const [mutedPackages, setMutedPackages] = useState<string[]>([]);
  const [mutedSenders, setMutedSenders] = useState<string[]>([]);
  const [twoWayDismiss, setTwoWayDismiss] = useState(false);
  const [dndEnabled, setDndEnabled] = useState(false);
  const [tab, setTab] = useState<'active' | 'history' | 'muted'>('active');
  const [query, setQuery] = useState('');
  const [searchOpen, setSearchOpen] = useState(false);
  const [drawerSeq, setDrawerSeq] = useState(0);
  const [focusedNotif, setFocusedNotif] = useState<{
    key: string;
    reply: boolean;
    seq: number;
  } | null>(null);
  const [toastMsg, setToastMsg] = useState<string | null>(null);
  const searchInputRef = useRef<HTMLInputElement | null>(null);

  const showToast = useCallback((msg: string) => {
    setToastMsg(msg);
    window.setTimeout(() => {
      setToastMsg((prev) => (prev === msg ? null : prev));
    }, 2200);
  }, []);

  const refreshSnapshot = useCallback(() => {
    api
      .getPhoneNotifications()
      .then((snap) => {
        setActive(snap.active);
        setHistory(snap.history);
        setTwoWayDismiss(snap.twoWayDismiss);
        setMutedPackages(snap.mutedPackages);
        setMutedSenders(snap.mutedSenders || []);
        setDndEnabled(Boolean(snap.dndEnabled));
      })
      .catch(() => {});
  }, []);

  useEffect(() => {
    refreshSnapshot();

    const unlistenNew = listen<PhoneNotification>('phone-notification-received', (ev) => {
      const n = ev.payload;
      setActive((prev) => {
        const filtered = prev.filter((x) => x.key !== n.key);
        return [n, ...filtered].sort((a, b) => b.postTimeMs - a.postTimeMs);
      });
      setHistory((prev) => {
        const filtered = prev.filter((x) => x.key !== n.key);
        return [n, ...filtered].sort((a, b) => b.postTimeMs - a.postTimeMs).slice(0, 150);
      });
    });

    const unlistenRem = listen<{ key: string }>('phone-notification-removed', (ev) => {
      const k = ev.payload.key;
      setActive((prev) => prev.filter((x) => x.key !== k));
      setHistory((prev) => prev.map((x) => (x.key === k ? { ...x, dismissed: true } : x)));
    });

    const unlistenCleared = listen('phone-notifications-cleared', () => {
      setActive([]);
      setHistory((prev) => prev.map((x) => ({ ...x, dismissed: true })));
    });

    const unlistenPrefs = listen<{
      twoWayDismiss: boolean;
      mutedPackages: string[];
      mutedSenders: string[];
      dndEnabled: boolean;
    }>('phone-notification-prefs-changed', (ev) => {
      const p = ev.payload;
      setTwoWayDismiss(p.twoWayDismiss);
      setMutedPackages(p.mutedPackages || []);
      setMutedSenders(p.mutedSenders || []);
      setDndEnabled(Boolean(p.dndEnabled));
    });

    const unlistenOpen = listen<{ key: string; reply: boolean }>(
      'folio-open-notification',
      (ev) => {
        refreshSnapshot();
        setTab('active');
        setFocusedNotif({
          key: ev.payload.key,
          reply: Boolean(ev.payload.reply),
          seq: Date.now(),
        });
      }
    );

    const unlistenDrawerOpened = listen('folio-drawer-opened', () => {
      refreshSnapshot();
      setDrawerSeq((s) => s + 1);
    });

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        api.hideNotifOverlay().catch(() => {});
      } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'f') {
        e.preventDefault();
        setSearchOpen(true);
        window.setTimeout(() => searchInputRef.current?.focus(), 20);
      }
    };
    window.addEventListener('keydown', onKeyDown);

    return () => {
      unlistenNew.then((f) => f()).catch(() => {});
      unlistenRem.then((f) => f()).catch(() => {});
      unlistenCleared.then((f) => f()).catch(() => {});
      unlistenPrefs.then((f) => f()).catch(() => {});
      unlistenOpen.then((f) => f()).catch(() => {});
      unlistenDrawerOpened.then((f) => f()).catch(() => {});
      window.removeEventListener('keydown', onKeyDown);
    };
  }, [refreshSnapshot]);

  const handleDismiss = (key: string, alsoOnPhone: boolean) => {
    setActive((prev) => prev.filter((n) => n.key !== key));
    setHistory((prev) => prev.map((n) => (n.key === key ? { ...n, dismissed: true } : n)));
    api.dismissPhoneNotification(key, alsoOnPhone).catch(() => {});
  };

  const handleClearAll = (alsoPhone = twoWayDismiss) => {
    setActive([]);
    setHistory((prev) => prev.map((n) => ({ ...n, dismissed: true })));
    api.clearAllPhoneNotifications(alsoPhone).catch(() => {});
    showToast('Cleared notifications');
  };

  const handleToggleTwoWay = (next: boolean) => {
    setTwoWayDismiss(next);
    api.setNotificationPreferences(next, mutedPackages, mutedSenders, dndEnabled).catch(() => {});
  };

  const handleToggleDnd = () => {
    const next = !dndEnabled;
    setDndEnabled(next);
    api.setNotificationPreferences(twoWayDismiss, mutedPackages, mutedSenders, next).catch(() => {});
    showToast(next ? 'Focus mode on — popups paused' : 'Focus mode off');
  };

  const handleMuteApp = (pkg: string, appName: string) => {
    const next = Array.from(new Set([...mutedPackages, pkg]));
    setMutedPackages(next);
    setActive((prev) => prev.filter((n) => n.packageName !== pkg));
    api.setNotificationPreferences(twoWayDismiss, next, mutedSenders, dndEnabled).catch(() => {});
    showToast(`Muted ${appName}`);
  };

  const handleMuteSender = (pkg: string, senderTitle: string) => {
    const senderKey = `${pkg}::${senderTitle.trim().toLowerCase()}`;
    const next = Array.from(new Set([...mutedSenders, senderKey]));
    setMutedSenders(next);
    setActive((prev) =>
      prev.filter((n) => `${n.packageName}::${n.title.trim().toLowerCase()}` !== senderKey)
    );
    api.setNotificationPreferences(twoWayDismiss, mutedPackages, next, dndEnabled).catch(() => {});
    showToast(`Muted ${senderTitle}`);
  };

  const handleUnmuteApp = (pkg: string) => {
    const next = mutedPackages.filter((p) => p !== pkg);
    setMutedPackages(next);
    api.setNotificationPreferences(twoWayDismiss, next, mutedSenders, dndEnabled).catch(() => {});
  };

  const handleUnmuteSender = (senderKey: string) => {
    const next = mutedSenders.filter((s) => s !== senderKey);
    setMutedSenders(next);
    api.setNotificationPreferences(twoWayDismiss, mutedPackages, next, dndEnabled).catch(() => {});
  };

  const filteredList = useMemo(() => {
    const base = tab === 'active' ? active : history;
    const q = query.trim().toLowerCase();
    if (!q) return base;
    return base.filter(
      (n) =>
        n.appName.toLowerCase().includes(q) ||
        n.title.toLowerCase().includes(q) ||
        n.text.toLowerCase().includes(q) ||
        n.messages.some(
          (m) => m.text.toLowerCase().includes(q) || m.sender.toLowerCase().includes(q)
        )
    );
  }, [tab, active, history, query]);

  const allKnownNotifs = useMemo(() => [...active, ...history], [active, history]);
  const mutedCount = mutedPackages.length + mutedSenders.length;
  const showSearchRow =
    tab !== 'muted' && (searchOpen || query.length > 0 || active.length > 2 || tab === 'history');

  return (
    <div key={drawerSeq} className="folio-os-center">
      <div className="fn-center-header">
        <div className="fn-center-title">
          <span>Notifications</span>
          {active.length > 0 && <span className="phone-notif-badge">{active.length}</span>}
        </div>
        <div className="phone-notif-header-right">
          <button
            className={`phone-notif-icon-btn ${dndEnabled ? 'is-dnd active' : ''}`}
            onClick={handleToggleDnd}
            title={
              dndEnabled
                ? 'Focus mode ON — popups paused (click to resume)'
                : 'Enable Focus / Do Not Disturb'
            }
          >
            <Moon size={13.5} />
          </button>
          {tab === 'active' && active.length > 0 && (
            <button
              className="phone-notif-icon-btn"
              onClick={(e) => handleClearAll(twoWayDismiss || e.shiftKey)}
              title={
                twoWayDismiss
                  ? 'Clear all on PC & phone'
                  : 'Clear all (Shift+click to clear on phone)'
              }
            >
              <Trash2 size={13.5} />
            </button>
          )}
          {tab !== 'muted' && !showSearchRow && (
            <button
              className={`phone-notif-icon-btn ${searchOpen ? 'active' : ''}`}
              onClick={() => {
                setSearchOpen((v) => !v);
                window.setTimeout(() => searchInputRef.current?.focus(), 20);
              }}
              title="Filter notifications (Ctrl+F)"
            >
              <Search size={13.5} />
            </button>
          )}
          <button
            className="phone-notif-icon-btn"
            onClick={() => api.hideNotifOverlay().catch(() => {})}
            title="Close (Esc)"
          >
            <X size={14} />
          </button>
        </div>
      </div>

      <div className="fn-center-controls">
        <div className="phone-notif-tabs" role="tablist">
          <button
            role="tab"
            aria-selected={tab === 'active'}
            className={tab === 'active' ? 'active' : ''}
            onClick={() => setTab('active')}
          >
            <span>Inbox</span>
            {active.length > 0 && <span className="fn-tab-pill">{active.length}</span>}
          </button>
          <button
            role="tab"
            aria-selected={tab === 'history'}
            className={tab === 'history' ? 'active' : ''}
            onClick={() => setTab('history')}
          >
            <span>History</span>
          </button>
          <button
            role="tab"
            aria-selected={tab === 'muted'}
            className={tab === 'muted' ? 'active' : ''}
            onClick={() => setTab('muted')}
          >
            <span>Muted</span>
            {mutedCount > 0 && <span className="fn-tab-pill">{mutedCount}</span>}
          </button>
        </div>

        <button
          type="button"
          role="switch"
          aria-checked={twoWayDismiss}
          className={`fn-switch-wrap ${twoWayDismiss ? 'on' : ''}`}
          onClick={() => handleToggleTwoWay(!twoWayDismiss)}
          title="Also dismiss notifications on your phone when cleared here"
        >
          <span className="fn-switch-label">Sync phone</span>
          <span className="fn-switch-track">
            <span className="fn-switch-thumb" />
          </span>
        </button>
      </div>

      {showSearchRow && (
        <div className="phone-notif-search">
          <Search size={12.5} className="phone-notif-search-icon" />
          <input
            ref={searchInputRef}
            type="text"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="Filter by app, sender, or message…"
          />
          {query && (
            <button
              className="phone-notif-search-clear"
              onClick={() => setQuery('')}
              title="Clear filter"
            >
              <X size={11} />
            </button>
          )}
        </div>
      )}

      <div className="fn-center-body">
        {tab === 'muted' ? (
          mutedCount === 0 ? (
            <div className="phone-notif-empty">
              <div className="phone-notif-empty-icon">
                <BellOff size={18} />
              </div>
              <strong>No muted apps or chats</strong>
              <p>Hover any notification and click the mute icon to silence an app or conversation.</p>
            </div>
          ) : (
            <div className="phone-notif-muted-list">
              {mutedPackages.map((pkg) => {
                const label = formatPackageLabel(pkg, allKnownNotifs);
                const iconNotif = allKnownNotifs.find(
                  (n) => n.packageName === pkg && n.appIconBase64
                );
                return (
                  <div key={pkg} className="phone-notif-muted-row">
                    <div className="phone-notif-muted-info">
                      {iconNotif?.appIconBase64 ? (
                        <img
                          className="fn-group-icon"
                          src={imageDataUrl(iconNotif.appIconBase64)}
                          alt={label}
                        />
                      ) : (
                        <span className="fn-group-icon-fallback">
                          <Smartphone size={11} />
                        </span>
                      )}
                      <div className="phone-notif-muted-text">
                        <strong>{label}</strong>
                        <span>{pkg}</span>
                      </div>
                    </div>
                    <button onClick={() => handleUnmuteApp(pkg)}>Unmute</button>
                  </div>
                );
              })}
              {mutedSenders.map((sk) => {
                const [pkg, sender] = sk.split('::');
                const appLabel = formatPackageLabel(pkg || '', allKnownNotifs);
                return (
                  <div key={sk} className="phone-notif-muted-row">
                    <div className="phone-notif-muted-info">
                      <span className="fn-group-icon-fallback">
                        <BellOff size={11} />
                      </span>
                      <div className="phone-notif-muted-text">
                        <strong>{sender || sk}</strong>
                        <span>Conversation in {appLabel}</span>
                      </div>
                    </div>
                    <button onClick={() => handleUnmuteSender(sk)}>Unmute</button>
                  </div>
                );
              })}
            </div>
          )
        ) : filteredList.length === 0 ? (
          <div className="phone-notif-empty">
            <div className="phone-notif-empty-icon">
              <CheckCheck size={18} />
            </div>
            <strong>
              {query
                ? 'No matching notifications'
                : tab === 'active'
                ? 'All caught up'
                : 'No notification history'}
            </strong>
            <p>
              {query
                ? `Nothing matched "${query}".`
                : tab === 'active'
                ? 'Incoming messages, verification codes, and alerts from your paired phone appear here.'
                : 'Recent notifications from this session will be archived here.'}
            </p>
            <div className="phone-notif-empty-kbd">
              <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>N</kbd>
              <span>toggles Notification Center</span>
            </div>
          </div>
        ) : (
          <NotificationGroupList
            items={filteredList}
            twoWayDismiss={twoWayDismiss}
            focusedNotif={focusedNotif}
            onDismiss={handleDismiss}
            onMuteApp={handleMuteApp}
            onMuteSender={handleMuteSender}
            onToast={showToast}
          />
        )}
      </div>

      {toastMsg && <div className="folio-os-center-toast">{toastMsg}</div>}
    </div>
  );
};
