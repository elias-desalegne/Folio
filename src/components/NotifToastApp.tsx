import React, { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { listen } from '@tauri-apps/api/event';
import {
  Check,
  Copy,
  CornerDownRight,
  ExternalLink,
  MessageSquareReply,
  Send,
  Smartphone,
  X,
} from 'lucide-react';
import type { PhoneNotification } from '../types';
import { api } from '../api';
import { formatNotifTime, imageDataUrl } from './NotificationCard';

function getAppAccentRgb(appName?: string, pkg?: string): string {
  const hay = `${appName || ''} ${pkg || ''}`.toLowerCase();
  if (hay.includes('whatsapp')) return '37, 211, 102';
  if (hay.includes('telegram')) return '56, 189, 248';
  if (hay.includes('signal') || hay.includes('messages') || hay.includes('sms')) return '59, 130, 246';
  if (hay.includes('instagram')) return '244, 63, 94';
  if (hay.includes('discord')) return '129, 140, 248';
  if (hay.includes('slack')) return '232, 121, 249';
  if (hay.includes('mail') || hay.includes('gmail') || hay.includes('outlook')) return '248, 113, 113';
  return '124, 196, 250';
}

export const NotifToastApp: React.FC = () => {
  const [notif, setNotif] = useState<PhoneNotification | null>(null);
  const [twoWayDismiss, setTwoWayDismiss] = useState(false);
  const [replyOpen, setReplyOpen] = useState(false);
  const [replyText, setReplyText] = useState('');
  const [sending, setSending] = useState(false);
  const [feedback, setFeedback] = useState<string | null>(null);
  const [copiedOtp, setCopiedOtp] = useState(false);
  const [paused, setPaused] = useState(false);
  const [hovered, setHovered] = useState(false);
  const pausedRef = useRef(false);
  const timerRef = useRef<number | null>(null);
  const stageRef = useRef<HTMLDivElement | null>(null);
  const replyInputRef = useRef<HTMLInputElement | null>(null);
  const lastHeightRef = useRef(0);

  const setPausedState = useCallback((next: boolean) => {
    pausedRef.current = next;
    setPaused(next);
  }, []);

  const hideCleanly = useCallback(() => {
    if (timerRef.current) window.clearTimeout(timerRef.current);
    pausedRef.current = false;
    setPaused(false);
    setHovered(false);
    lastHeightRef.current = 0;
    setNotif(null);
    setReplyOpen(false);
    setReplyText('');
    setFeedback(null);
    setCopiedOtp(false);
    api.hideNotifToast().catch(() => {});
  }, []);

  const scheduleAutoHide = useCallback(() => {
    if (timerRef.current) window.clearTimeout(timerRef.current);
    timerRef.current = window.setTimeout(() => {
      if (pausedRef.current) {
        scheduleAutoHide();
        return;
      }
      hideCleanly();
    }, 5800);
  }, [hideCleanly]);

  useEffect(() => {
    api
      .getPhoneNotifications()
      .then((snap) => {
        setTwoWayDismiss(snap.twoWayDismiss);
        if (snap.active.length > 0 && !notif) {
          const first = snap.active[0];
          setNotif(first);
          setCopiedOtp(Boolean(first.otpCode));
          scheduleAutoHide();
        }
      })
      .catch(() => {});

    const unlistenToast = listen<PhoneNotification>('folio-toast-notification', (ev) => {
      lastHeightRef.current = 0;
      const incoming = ev.payload;
      setNotif(incoming);
      setReplyOpen(false);
      setReplyText('');
      setCopiedOtp(Boolean(incoming.otpCode));
      setFeedback(incoming.otpCode ? `Auto-copied ${incoming.otpCode}` : null);
      scheduleAutoHide();
    });

    const unlistenRem = listen<{ key: string }>('phone-notification-removed', (ev) => {
      setNotif((prev) => {
        if (prev && prev.key === ev.payload.key) {
          hideCleanly();
          return null;
        }
        return prev;
      });
    });

    const unlistenCleared = listen('phone-notifications-cleared', () => {
      hideCleanly();
    });

    const unlistenPrefs = listen<{ twoWayDismiss: boolean }>(
      'phone-notification-prefs-changed',
      (ev) => {
        setTwoWayDismiss(Boolean(ev.payload.twoWayDismiss));
      }
    );

    return () => {
      unlistenToast.then((f) => f()).catch(() => {});
      unlistenRem.then((f) => f()).catch(() => {});
      unlistenCleared.then((f) => f()).catch(() => {});
      unlistenPrefs.then((f) => f()).catch(() => {});
      if (timerRef.current) window.clearTimeout(timerRef.current);
    };
  }, [hideCleanly, scheduleAutoHide]);

  useLayoutEffect(() => {
    const el = stageRef.current;
    if (!el || !notif) return;
    const sync = () => {
      const h = Math.ceil(el.getBoundingClientRect().height);
      if (h > 0 && Math.abs(h - lastHeightRef.current) >= 2) {
        lastHeightRef.current = h;
        api.resizeNotifToast(h).catch(() => {});
      }
    };
    sync();
    const ro = new ResizeObserver(sync);
    ro.observe(el);
    return () => ro.disconnect();
  }, [notif, feedback, replyOpen, hovered]);

  const replyAction = useMemo(
    () => notif?.actions.find((a) => a.hasRemoteInput) || null,
    [notif]
  );

  const regularActions = useMemo(() => {
    if (!notif) return [];
    const seen = new Set<string>();
    return notif.actions.filter((a) => {
      if (a.hasRemoteInput) return false;
      const norm = a.title.trim().toLowerCase();
      if (!norm || norm === 'mute' || seen.has(norm)) return false;
      seen.add(norm);
      return true;
    });
  }, [notif]);

  const handleSendReply = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!notif || !replyAction || !replyText.trim() || sending) return;
    setSending(true);
    try {
      const ok = await api.replyPhoneNotification(
        notif.key,
        replyAction.index,
        replyAction.source,
        replyText.trim()
      );
      if (ok) {
        setReplyText('');
        setReplyOpen(false);
        setFeedback(`Sent via ${notif.appName}`);
        window.setTimeout(() => hideCleanly(), 650);
      } else {
        setFeedback('Notification expired on phone');
      }
    } catch {
      setFeedback('Could not send reply');
    } finally {
      setSending(false);
    }
  };

  if (!notif) return null;

  const monogram = (notif.title || notif.appName || 'F').trim().charAt(0).toUpperCase();
  const latestMsgs = notif.messages.slice(-2);
  const isExpanded = hovered || replyOpen || Boolean(replyText.trim()) || Boolean(feedback);
  const compactPreview =
    latestMsgs.length > 0
      ? latestMsgs[latestMsgs.length - 1].text
      : notif.text || notif.lines[0] || notif.appName;
  const accentRgb = getAppAccentRgb(notif.appName, notif.packageName);

  return (
    <div ref={stageRef} className="folio-island-wrap">
      <div
        key={notif.key}
        className={`folio-acrylic-toast ${isExpanded ? 'is-expanded' : 'is-compact'} ${
          paused ? 'is-paused' : ''
        }`}
        style={{ '--island-accent': accentRgb } as React.CSSProperties}
        onMouseEnter={() => {
          setHovered(true);
          setPausedState(true);
        }}
        onMouseLeave={() => {
          setHovered(false);
          if (!replyOpen && !replyText.trim()) setPausedState(false);
        }}
      >
        <div className="folio-island-aura" aria-hidden="true" />
        {!isExpanded ? (
          <div
            className="folio-island-pill-row"
            onClick={() => {
              api.openNotifOverlay().catch(() => {});
              hideCleanly();
            }}
            title="Hover to expand or reply · Click to open Notification Center"
          >
            <div className="fn-avatar-wrap island-avatar">
              {notif.avatarBase64 ? (
                <>
                  <img
                    className="fn-avatar-img"
                    src={imageDataUrl(notif.avatarBase64)}
                    alt={notif.title}
                  />
                  {notif.appIconBase64 && (
                    <img
                      className="fn-avatar-badge"
                      src={imageDataUrl(notif.appIconBase64)}
                      alt={notif.appName}
                    />
                  )}
                </>
              ) : notif.appIconBase64 ? (
                <img
                  className="fn-avatar-img app-only"
                  src={imageDataUrl(notif.appIconBase64)}
                  alt={notif.appName}
                />
              ) : (
                <div className="fn-avatar-monogram">{monogram}</div>
              )}
              <span className="folio-island-live-dot" aria-hidden="true" />
            </div>

            <div className="folio-island-pill-text">
              <div className="folio-island-pill-top">
                <span className="folio-island-sender">{notif.title || notif.appName}</span>
                <span className="folio-island-app">· {notif.appName}</span>
              </div>
              <div className="folio-island-preview">{compactPreview}</div>
            </div>

            {notif.otpCode ? (
              <button
                className={`fn-act-btn otp island-otp ${copiedOtp ? 'copied' : ''}`}
                onClick={(e) => {
                  e.stopPropagation();
                  api.copyTextToClipboard(notif.otpCode!).catch(() => {});
                  setCopiedOtp(true);
                  setFeedback(`Copied ${notif.otpCode}`);
                }}
              >
                {copiedOtp ? <Check size={11} /> : <Copy size={11} />}
                <strong>{notif.otpCode}</strong>
              </button>
            ) : (
              <div className="folio-island-right-meta">
                <span className="folio-island-time">{formatNotifTime(notif.postTimeMs)}</span>
                <span className="folio-island-bars" aria-hidden="true">
                  <i />
                  <i />
                  <i />
                </span>
              </div>
            )}
          </div>
        ) : (
          <>
            <div className="folio-acrylic-toast-top">
        <button
          className="folio-acrylic-toast-brand"
          onClick={() => {
            api.openNotifOverlay().catch(() => {});
            hideCleanly();
          }}
          title="Open Notification Center"
        >
          {notif.appIconBase64 ? (
            <img src={imageDataUrl(notif.appIconBase64)} alt={notif.appName} />
          ) : (
            <span className="fn-group-icon-fallback">
              <Smartphone size={10.5} />
            </span>
          )}
          <span className="brand-name">{notif.appName}</span>
          {notif.phoneName && (
            <>
              <span className="dot">·</span>
              <span className="phone-lbl">{notif.phoneName}</span>
            </>
          )}
          <span className="dot">·</span>
          <span className="time">{formatNotifTime(notif.postTimeMs)}</span>
        </button>

        <div className="folio-acrylic-toast-winbtns">
          {replyAction && (
            <button
              className={`fn-icon-btn ${replyOpen ? 'active' : ''}`}
              onClick={() => {
                const next = !replyOpen;
                setReplyOpen(next);
                setPausedState(true);
                if (next) {
                  window.setTimeout(() => replyInputRef.current?.focus(), 40);
                }
              }}
              title={replyAction.title || 'Quick reply'}
            >
              <MessageSquareReply size={12} />
            </button>
          )}
          <button
            className="fn-icon-btn"
            onClick={() => {
              api.openNotifOverlay().catch(() => {});
              hideCleanly();
            }}
            title="Open in Notification Center"
          >
            <ExternalLink size={12} />
          </button>
          <button
            className="fn-icon-btn dismiss"
            onClick={(e) => {
              const key = notif.key;
              hideCleanly();
              api.dismissPhoneNotification(key, twoWayDismiss || e.shiftKey).catch(() => {});
            }}
            title={twoWayDismiss ? 'Dismiss on PC & phone' : 'Dismiss'}
          >
            <X size={13} />
          </button>
        </div>
      </div>

      <div
        className="fn-card-row toast-clickable-row"
        onClick={() => {
          api.openNotifOverlay().catch(() => {});
          hideCleanly();
        }}
      >
        <div className="fn-avatar-wrap">
          {notif.avatarBase64 ? (
            <>
              <img
                className="fn-avatar-img"
                src={imageDataUrl(notif.avatarBase64)}
                alt={notif.title}
              />
              {notif.appIconBase64 && (
                <img
                  className="fn-avatar-badge"
                  src={imageDataUrl(notif.appIconBase64)}
                  alt={notif.appName}
                />
              )}
            </>
          ) : notif.appIconBase64 ? (
            <img
              className="fn-avatar-img app-only"
              src={imageDataUrl(notif.appIconBase64)}
              alt={notif.appName}
            />
          ) : (
            <div className="fn-avatar-monogram">{monogram}</div>
          )}
        </div>

        <div className="fn-card-main">
          <div className="fn-card-title">{notif.title || notif.appName}</div>
          {latestMsgs.length > 0 ? (
            <div className={`fn-thread ${latestMsgs.length > 1 ? 'multi' : 'single'}`}>
              {latestMsgs.map((m, i) => {
                const showSender =
                  m.sender &&
                  m.sender.trim().toLowerCase() !== (notif.title || '').trim().toLowerCase();
                return (
                  <div key={i} className="fn-msg-row">
                    <div className="fn-msg-body">
                      {showSender && <span className="fn-msg-sender">{m.sender}</span>}
                      <span className="fn-msg-text">{m.text}</span>
                    </div>
                  </div>
                );
              })}
            </div>
          ) : (
            notif.text && <div className="fn-body-text">{notif.text}</div>
          )}
        </div>
      </div>

      {(notif.otpCode || replyAction || regularActions.length > 0) && !replyOpen && (
        <div className="fn-footer-actions">
          {notif.otpCode && (
            <button
              className={`fn-act-btn otp ${copiedOtp ? 'copied' : ''}`}
              onClick={() => {
                api.copyTextToClipboard(notif.otpCode!).catch(() => {});
                setCopiedOtp(true);
                setFeedback(`Copied ${notif.otpCode}`);
              }}
            >
              {copiedOtp ? <Check size={11} /> : <Copy size={11} />}
              <span>{copiedOtp ? 'Auto-copied' : 'Copy'}</span>
              <strong>{notif.otpCode}</strong>
            </button>
          )}
          {replyAction && (
            <button
              className="fn-act-btn primary"
              onClick={() => {
                setReplyOpen(true);
                setPausedState(true);
                window.setTimeout(() => replyInputRef.current?.focus(), 40);
              }}
            >
              <CornerDownRight size={11} />
              <span>{replyAction.title || 'Reply'}</span>
            </button>
          )}
          {regularActions.slice(0, 1).map((act) => (
            <button
              key={`${act.source}-${act.index}`}
              className="fn-act-btn"
              onClick={() => {
                api
                  .triggerPhoneNotificationAction(notif.key, act.index, act.source)
                  .then((ok) => {
                    setFeedback(ok ? `${act.title} sent` : 'Action unavailable');
                    window.setTimeout(() => hideCleanly(), 650);
                  })
                  .catch(() => {});
              }}
            >
              <span>{act.title}</span>
            </button>
          ))}
        </div>
      )}

      {replyOpen && replyAction && (
        <form className="fn-reply-form" onSubmit={handleSendReply}>
          <input
            ref={replyInputRef}
            type="text"
            value={replyText}
            onFocus={() => setPausedState(true)}
            onBlur={() => {
              if (!replyText.trim()) setPausedState(false);
            }}
            onKeyDown={(e) => {
              if (e.key === 'Escape') {
                e.stopPropagation();
                setReplyOpen(false);
              }
            }}
            onChange={(e) => setReplyText(e.target.value)}
            placeholder={replyAction.remoteInputLabel || `Reply to ${notif.title}…`}
            autoFocus
          />
          <button type="submit" disabled={sending || !replyText.trim()} title="Send (Enter)">
            <Send size={12} />
          </button>
        </form>
      )}

      {!notif.otpCode && feedback && (
        <div className="folio-acrylic-toast-fb">
          <Check size={11} />
          <span>{feedback}</span>
        </div>
      )}
          </>
        )}

      <div className="folio-toast-timer-bar" />
      </div>
    </div>
  );
};
