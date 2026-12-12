import React, { useEffect, useMemo, useRef, useState } from 'react';
import {
  BellOff,
  Check,
  ChevronDown,
  ChevronUp,
  Copy,
  CornerDownRight,
  ExternalLink,
  Image as ImageIcon,
  MessageSquareReply,
  Send,
  Smartphone,
  X,
} from 'lucide-react';
import type { PhoneNotification } from '../types';
import { api } from '../api';

const WEB_APP_URLS: Record<string, string> = {
  'com.whatsapp': 'https://web.whatsapp.com',
  'com.whatsapp.w4b': 'https://web.whatsapp.com',
  'com.google.android.gm': 'https://mail.google.com',
  'org.telegram.messenger': 'https://web.telegram.org',
  'org.telegram.messenger.web': 'https://web.telegram.org',
  'com.discord': 'https://discord.com/app',
  'com.Slack': 'https://app.slack.com',
  'com.instagram.android': 'https://www.instagram.com/direct/inbox/',
  'com.facebook.orca': 'https://www.messenger.com',
  'com.microsoft.teams': 'https://teams.microsoft.com',
};

const KNOWN_APP_NAMES: Record<string, string> = {
  'com.whatsapp': 'WhatsApp',
  'com.whatsapp.w4b': 'WhatsApp Business',
  'com.google.android.gm': 'Gmail',
  'org.telegram.messenger': 'Telegram',
  'org.telegram.messenger.web': 'Telegram',
  'com.discord': 'Discord',
  'com.Slack': 'Slack',
  'com.instagram.android': 'Instagram',
  'com.facebook.orca': 'Messenger',
  'com.microsoft.teams': 'Microsoft Teams',
  'com.google.android.apps.messaging': 'Messages',
};

export function getWebAppUrl(packageName: string): string | null {
  return WEB_APP_URLS[packageName] || null;
}

export function formatPackageLabel(packageName: string, knownList?: PhoneNotification[]): string {
  if (KNOWN_APP_NAMES[packageName]) return KNOWN_APP_NAMES[packageName];
  if (knownList) {
    const found = knownList.find((n) => n.packageName === packageName && n.appName);
    if (found) return found.appName;
  }
  const seg = packageName.split('.').pop() || packageName;
  return seg.charAt(0).toUpperCase() + seg.slice(1);
}

export function imageDataUrl(b64: string): string {
  const mime = b64.startsWith('iVBOR') ? 'image/png' : 'image/jpeg';
  return `data:${mime};base64,${b64}`;
}

export function formatNotifTime(ms: number): string {
  if (!ms) return '';
  const date = new Date(ms);
  const now = new Date();
  const diffMs = now.getTime() - ms;
  if (diffMs >= 0 && diffMs < 60_000) return 'now';
  if (diffMs >= 60_000 && diffMs < 3_600_000) {
    return `${Math.floor(diffMs / 60_000)}m`;
  }

  const startOfToday = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  const startOfYesterday = startOfToday - 86_400_000;
  const time = date.toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' });

  if (ms >= startOfToday) return time;
  if (ms >= startOfYesterday) return `Yesterday`;

  const sameYear = date.getFullYear() === now.getFullYear();
  return date.toLocaleDateString([], {
    month: 'short',
    day: 'numeric',
    ...(sameYear ? {} : { year: 'numeric' }),
  });
}

function formatLinkHost(url: string): string {
  try {
    return new URL(url).hostname.replace(/^www\./, '');
  } catch {
    return 'Open link';
  }
}

export interface NotificationAppGroup {
  packageName: string;
  appName: string;
  appIconBase64?: string | null;
  items: PhoneNotification[];
}

export function groupNotificationsByApp(list: PhoneNotification[]): NotificationAppGroup[] {
  const groups: NotificationAppGroup[] = [];
  const byPkg = new Map<string, NotificationAppGroup>();

  for (const item of list) {
    const existing = byPkg.get(item.packageName);
    if (existing) {
      existing.items.push(item);
      if (!existing.appIconBase64 && item.appIconBase64) {
        existing.appIconBase64 = item.appIconBase64;
      }
    } else {
      const grp: NotificationAppGroup = {
        packageName: item.packageName,
        appName: item.appName || formatPackageLabel(item.packageName),
        appIconBase64: item.appIconBase64,
        items: [item],
      };
      byPkg.set(item.packageName, grp);
      groups.push(grp);
    }
  }
  return groups;
}

interface NotificationCardProps {
  notif: PhoneNotification;
  twoWayDismiss: boolean;
  autoOpenReply?: boolean;
  highlighted?: boolean;
  showAppContext?: boolean;
  onDismiss: (key: string, alsoOnPhone: boolean) => void;
  onMuteApp: (packageName: string, appName: string) => void;
  onMuteSender?: (packageName: string, senderTitle: string) => void;
  onToast: (msg: string) => void;
  onReplyFocusChange?: (focused: boolean) => void;
}

export const NotificationCard: React.FC<NotificationCardProps> = ({
  notif,
  twoWayDismiss,
  autoOpenReply = false,
  highlighted = false,
  showAppContext = false,
  onDismiss,
  onMuteApp,
  onMuteSender,
  onToast,
  onReplyFocusChange,
}) => {
  const [expanded, setExpanded] = useState(false);
  const [replyOpen, setReplyOpen] = useState(autoOpenReply);
  const [muteMenuOpen, setMuteMenuOpen] = useState(false);
  const [replyText, setReplyText] = useState('');
  const [sending, setSending] = useState(false);
  const [copiedOtp, setCopiedOtp] = useState(false);
  const [exiting, setExiting] = useState(false);
  const cardRef = useRef<HTMLDivElement>(null);
  const replyInputRef = useRef<HTMLInputElement>(null);
  const muteMenuRef = useRef<HTMLDivElement>(null);

  const replyAction = useMemo(
    () => notif.actions.find((a) => a.hasRemoteInput) || null,
    [notif.actions]
  );

  useEffect(() => {
    if (highlighted && cardRef.current) {
      cardRef.current.scrollIntoView({ behavior: 'smooth', block: 'nearest' });
    }
    if (autoOpenReply && replyAction) {
      setReplyOpen(true);
      window.setTimeout(() => replyInputRef.current?.focus(), 60);
    }
  }, [autoOpenReply, highlighted, replyAction]);

  useEffect(() => {
    if (!muteMenuOpen) return;
    const onDown = (e: MouseEvent) => {
      if (muteMenuRef.current && !muteMenuRef.current.contains(e.target as Node)) {
        setMuteMenuOpen(false);
      }
    };
    document.addEventListener('mousedown', onDown);
    return () => document.removeEventListener('mousedown', onDown);
  }, [muteMenuOpen]);

  const regularActions = useMemo(() => {
    const seen = new Set<string>();
    return notif.actions.filter((a) => {
      if (a.hasRemoteInput) return false;
      const norm = a.title.trim().toLowerCase();
      if (!norm || norm === 'mute' || seen.has(norm)) return false;
      seen.add(norm);
      return true;
    });
  }, [notif.actions]);

  const hiddenCount = useMemo(() => {
    if (notif.messages.length > 0) return Math.max(0, notif.messages.length - 3);
    if (notif.lines.length > 0) return Math.max(0, notif.lines.length - 3);
    return 0;
  }, [notif.messages.length, notif.lines.length]);

  const hasTextOverflow = useMemo(() => {
    if (notif.messages.length > 0 || notif.lines.length > 0) return hiddenCount > 0;
    return notif.text.length > 150 || notif.text.split('\n').length > 3;
  }, [notif.messages.length, notif.lines.length, notif.text, hiddenCount]);

  const triggerDismiss = (alsoOnPhone: boolean) => {
    if (exiting) return;
    setExiting(true);
    window.setTimeout(() => {
      onDismiss(notif.key, alsoOnPhone);
    }, 150);
  };

  const handleSendReply = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!replyAction || !replyText.trim() || sending) return;
    setSending(true);
    try {
      const ok = await api.replyPhoneNotification(
        notif.key,
        replyAction.index,
        replyAction.source,
        replyText.trim()
      );
      if (ok) {
        onToast(`Replied via ${notif.appName}`);
        setReplyText('');
        setReplyOpen(false);
        onReplyFocusChange?.(false);
      } else {
        onToast('Notification is no longer active on your phone');
      }
    } catch (err) {
      onToast(String(err));
    } finally {
      setSending(false);
    }
  };

  const handleCopyOtp = () => {
    if (!notif.otpCode) return;
    api
      .copyTextToClipboard(notif.otpCode)
      .then(() => {
        setCopiedOtp(true);
        onToast(`Copied verification code ${notif.otpCode}`);
        window.setTimeout(() => setCopiedOtp(false), 2000);
      })
      .catch((e) => onToast(String(e)));
  };

  const monogram = (notif.title || notif.appName || 'F').trim().charAt(0).toUpperCase();
  const visibleMessages = expanded ? notif.messages : notif.messages.slice(-3);
  const webUrl = getWebAppUrl(notif.packageName);

  return (
      <div
      ref={cardRef}
      className={`fn-card ${highlighted ? 'highlighted' : ''} ${notif.dismissed ? 'is-history' : ''} ${exiting ? 'exiting' : ''} ${notif.otpCode ? 'has-otp' : ''} ${replyOpen ? 'reply-open' : ''}`}
    >
      <div className="fn-card-row">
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
          <div className="fn-card-top">
            <div className="fn-card-title-group">
              {webUrl ? (
                <button
                  className="fn-card-title clickable"
                  onClick={() => api.openFile(webUrl).catch(() => {})}
                  title={`Open ${notif.appName} in browser`}
                >
                  <span>{notif.title || notif.appName}</span>
                  <ExternalLink size={10} className="fn-title-ext" />
                </button>
              ) : (
                <span className="fn-card-title">{notif.title || notif.appName}</span>
              )}
              {showAppContext && notif.appName && notif.title && notif.title !== notif.appName && (
                <span className="fn-card-app-sub">{notif.appName}</span>
              )}
            </div>

            <div className="fn-card-meta">
              <span className="fn-card-time">{formatNotifTime(notif.postTimeMs)}</span>
              <div className="fn-card-hover-btns">
                {!notif.dismissed && replyAction && (
                  <button
                    className={`fn-icon-btn ${replyOpen ? 'active' : ''}`}
                    onClick={() => {
                      setReplyOpen((v) => !v);
                      window.setTimeout(() => replyInputRef.current?.focus(), 40);
                    }}
                    title={replyAction.title || 'Quick reply'}
                  >
                    <MessageSquareReply size={12} />
                  </button>
                )}
                <div className="fn-mute-wrap" ref={muteMenuRef}>
                  <button
                    className={`fn-icon-btn ${muteMenuOpen ? 'active' : ''}`}
                    onClick={() => {
                      if (onMuteSender && notif.title && notif.title !== notif.appName) {
                        setMuteMenuOpen((v) => !v);
                      } else {
                        onMuteApp(notif.packageName, notif.appName);
                      }
                    }}
                    title="Mute notifications"
                  >
                    <BellOff size={12} />
                  </button>
                  {muteMenuOpen && onMuteSender && (
                    <div className="fn-mute-popover">
                      <button
                        onClick={() => {
                          setMuteMenuOpen(false);
                          onMuteSender(notif.packageName, notif.title);
                        }}
                      >
                        Mute &ldquo;{notif.title}&rdquo;
                      </button>
                      <button
                        onClick={() => {
                          setMuteMenuOpen(false);
                          onMuteApp(notif.packageName, notif.appName);
                        }}
                      >
                        Mute all {notif.appName}
                      </button>
                    </div>
                  )}
                </div>
                {!notif.dismissed && (
                  <button
                    className="fn-icon-btn dismiss"
                    onClick={(e) => triggerDismiss(twoWayDismiss || e.shiftKey)}
                    title={
                      twoWayDismiss
                        ? 'Dismiss on PC & phone'
                        : 'Dismiss (Shift+click to also clear on phone)'
                    }
                  >
                    <X size={13} />
                  </button>
                )}
              </div>
            </div>
          </div>

          {hasTextOverflow && notif.messages.length > 0 && (
            <button
              className="fn-expand-link"
              onClick={() => setExpanded((v) => !v)}
            >
              {expanded ? 'Show fewer messages' : `View ${hiddenCount} earlier`}
            </button>
          )}

          {notif.messages.length > 0 ? (
            <div className={`fn-thread ${notif.messages.length > 1 ? 'multi' : 'single'}`}>
              {visibleMessages.map((m, idx) => {
                const showSender =
                  m.sender &&
                  m.sender.trim().toLowerCase() !== (notif.title || '').trim().toLowerCase();
                return (
                  <div key={`${m.timeMs}-${idx}`} className="fn-msg-row">
                    <div className="fn-msg-body">
                      {showSender && <span className="fn-msg-sender">{m.sender}</span>}
                      <span className="fn-msg-text">{m.text}</span>
                    </div>
                  </div>
                );
              })}
            </div>
          ) : notif.lines.length > 0 ? (
            <div className="fn-thread multi">
              {(expanded ? notif.lines : notif.lines.slice(0, 3)).map((line, idx) => (
                <div key={idx} className="fn-msg-row">
                  <span className="fn-msg-text">{line}</span>
                </div>
              ))}
            </div>
          ) : (
            notif.text && (
              <div className={`fn-body-text ${expanded ? 'expanded' : ''}`}>
                {notif.text}
              </div>
            )
          )}

          {hasTextOverflow && notif.messages.length === 0 && (
            <button
              className="fn-expand-link"
              onClick={() => setExpanded((v) => !v)}
            >
              {expanded ? 'Show less' : hiddenCount > 0 ? `+${hiddenCount} more lines` : 'Read more'}
            </button>
          )}

          {notif.imageBase64 && (
            <div className="fn-media-wrap">
              <img
                src={imageDataUrl(notif.imageBase64)}
                alt="Notification attachment"
              />
              <button
                className="fn-media-copy-btn"
                onClick={() =>
                  api
                    .copyBase64ImageToClipboard(notif.imageBase64!)
                    .then(() => onToast('Image copied to clipboard'))
                    .catch((e) => onToast(String(e)))
                }
                title="Copy image to clipboard"
              >
                <ImageIcon size={11} />
                <span>Copy image</span>
              </button>
            </div>
          )}

          {(notif.otpCode ||
            notif.links.length > 0 ||
            (!notif.dismissed && (replyAction || regularActions.length > 0))) && (
            <div className="fn-footer-actions">
              {notif.otpCode && (
                <button
                  className={`fn-act-btn otp ${copiedOtp ? 'copied' : ''}`}
                  onClick={handleCopyOtp}
                  title="Copy verification code"
                >
                  {copiedOtp ? <Check size={11} /> : <Copy size={11} />}
                  <span>{copiedOtp ? 'Copied' : 'Copy'}</span>
                  <strong>{notif.otpCode}</strong>
                </button>
              )}

              {!notif.dismissed && replyAction && (
                <button
                  className={`fn-act-btn primary ${replyOpen ? 'active' : ''}`}
                  onClick={() => {
                    setReplyOpen((v) => !v);
                    window.setTimeout(() => replyInputRef.current?.focus(), 40);
                  }}
                >
                  <CornerDownRight size={11} />
                  <span>{replyAction.title || 'Reply'}</span>
                </button>
              )}

              {!notif.dismissed &&
                regularActions.slice(0, 2).map((act) => (
                  <button
                    key={`${act.source}-${act.index}`}
                    className="fn-act-btn"
                    onClick={() =>
                      api
                        .triggerPhoneNotificationAction(notif.key, act.index, act.source)
                        .then((ok) =>
                          onToast(ok ? `${act.title} sent` : 'Action unavailable on phone')
                        )
                        .catch((e) => onToast(String(e)))
                    }
                  >
                    <span>{act.title}</span>
                  </button>
                ))}

              {notif.links.slice(0, 2).map((url) => (
                <button
                  key={url}
                  className="fn-act-btn"
                  onClick={() => api.openFile(url).catch((e) => onToast(String(e)))}
                  title={url}
                >
                  <ExternalLink size={10.5} />
                  <span>{formatLinkHost(url)}</span>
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
                onFocus={() => onReplyFocusChange?.(true)}
                onBlur={() => onReplyFocusChange?.(false)}
                onKeyDown={(e) => {
                  if (e.key === 'Escape') {
                    e.stopPropagation();
                    setReplyOpen(false);
                    onReplyFocusChange?.(false);
                  }
                }}
                onChange={(e) => setReplyText(e.target.value)}
                placeholder={replyAction.remoteInputLabel || `Reply to ${notif.title}…`}
                autoFocus
              />
              <button type="submit" disabled={sending || !replyText.trim()} title="Send reply (Enter)">
                <Send size={12} />
              </button>
            </form>
          )}
        </div>
      </div>
    </div>
  );
};

interface NotificationGroupListProps {
  items: PhoneNotification[];
  twoWayDismiss: boolean;
  focusedNotif?: { key: string; reply: boolean; seq: number } | null;
  onDismiss: (key: string, alsoOnPhone: boolean) => void;
  onDismissGroup?: (packageName: string, keys: string[], alsoOnPhone: boolean) => void;
  onMuteApp: (packageName: string, appName: string) => void;
  onMuteSender?: (packageName: string, senderTitle: string) => void;
  onToast: (msg: string) => void;
  onReplyFocusChange?: (focused: boolean) => void;
}

export const NotificationGroupList: React.FC<NotificationGroupListProps> = ({
  items,
  twoWayDismiss,
  focusedNotif,
  onDismiss,
  onDismissGroup,
  onMuteApp,
  onMuteSender,
  onToast,
  onReplyFocusChange,
}) => {
  const groups = useMemo(() => groupNotificationsByApp(items), [items]);
  const [expandedApps, setExpandedApps] = useState<Record<string, boolean>>({});

  useEffect(() => {
    if (!focusedNotif?.key) return;
    const match = items.find((i) => i.key === focusedNotif.key);
    if (match) {
      setExpandedApps((prev) => ({ ...prev, [match.packageName]: true }));
    }
  }, [focusedNotif?.key, focusedNotif?.seq, items]);

  const toggleAppStack = (pkg: string, currentlyExpanded: boolean) => {
    setExpandedApps((prev) => ({ ...prev, [pkg]: !currentlyExpanded }));
  };

  const handleClearGroup = (grp: NotificationAppGroup, e: React.MouseEvent) => {
    e.stopPropagation();
    const alsoPhone = twoWayDismiss || e.shiftKey;
    const activeKeys = grp.items.filter((i) => !i.dismissed).map((i) => i.key);
    if (activeKeys.length === 0) return;
    if (onDismissGroup) {
      onDismissGroup(grp.packageName, activeKeys, alsoPhone);
    } else {
      for (const k of activeKeys) {
        onDismiss(k, alsoPhone);
      }
    }
  };

  return (
    <div className="fn-groups">
      {groups.map((grp) => {
        const isCollapsible = grp.items.length > 2;
        const isExpanded = !isCollapsible || expandedApps[grp.packageName] === true;
        const latest = grp.items[0];
        const latestSnippet =
          latest.messages.length > 0
            ? latest.messages[latest.messages.length - 1].text
            : latest.text || latest.lines[0] || '';
        const webUrl = getWebAppUrl(grp.packageName);
        const hasActiveItems = grp.items.some((i) => !i.dismissed);

        return (
          <section key={grp.packageName} className="fn-group">
            <div className="fn-group-header">
              <div className="fn-group-app">
                {grp.appIconBase64 ? (
                  <img
                    className="fn-group-icon"
                    src={imageDataUrl(grp.appIconBase64)}
                    alt={grp.appName}
                  />
                ) : (
                  <span className="fn-group-icon-fallback">
                    <Smartphone size={11} />
                  </span>
                )}
                <span className="fn-group-name">{grp.appName}</span>
                {grp.items.length > 1 && (
                  <span className="fn-group-count">{grp.items.length}</span>
                )}
              </div>
              <div className="fn-group-right">
                {webUrl && (
                  <button
                    className="fn-group-action"
                    onClick={() => api.openFile(webUrl).catch(() => {})}
                    title={`Open ${grp.appName} in browser`}
                  >
                    Open
                  </button>
                )}
                <button
                  className="fn-group-action"
                  onClick={() => onMuteApp(grp.packageName, grp.appName)}
                  title={`Mute ${grp.appName}`}
                >
                  Mute
                </button>
                {hasActiveItems && grp.items.length > 1 && (
                  <button
                    className="fn-group-action"
                    onClick={(e) => handleClearGroup(grp, e)}
                    title={`Clear all ${grp.appName} notifications`}
                  >
                    Clear
                  </button>
                )}
                {isCollapsible && (
                  <button
                    className="fn-group-collapse"
                    onClick={() => toggleAppStack(grp.packageName, isExpanded)}
                  >
                    {isExpanded ? (
                      <>
                        <ChevronUp size={11} />
                        <span>Collapse</span>
                      </>
                    ) : (
                      <>
                        <ChevronDown size={11} />
                        <span>+{grp.items.length - 1} more</span>
                      </>
                    )}
                  </button>
                )}
              </div>
            </div>

            {!isExpanded ? (
              <div
                className="fn-stack-wrap"
                onClick={() => toggleAppStack(grp.packageName, false)}
                role="button"
                tabIndex={0}
                onKeyDown={(e) => {
                  if (e.key === 'Enter' || e.key === ' ') {
                    e.preventDefault();
                    toggleAppStack(grp.packageName, false);
                  }
                }}
              >
                <div className="fn-stack-card">
                  <div className="fn-card-row">
                    <div className="fn-avatar-wrap">
                      {latest.avatarBase64 ? (
                        <>
                          <img
                            className="fn-avatar-img"
                            src={imageDataUrl(latest.avatarBase64)}
                            alt={latest.title}
                          />
                          {latest.appIconBase64 && (
                            <img
                              className="fn-avatar-badge"
                              src={imageDataUrl(latest.appIconBase64)}
                              alt={latest.appName}
                            />
                          )}
                        </>
                      ) : latest.appIconBase64 ? (
                        <img
                          className="fn-avatar-img app-only"
                          src={imageDataUrl(latest.appIconBase64)}
                          alt={latest.appName}
                        />
                      ) : (
                        <div className="fn-avatar-monogram">
                          {(latest.title || latest.appName || 'F').trim().charAt(0).toUpperCase()}
                        </div>
                      )}
                    </div>
                    <div className="fn-card-main">
                      <div className="fn-stack-top">
                        <span className="fn-stack-sender">{latest.title}</span>
                        <span className="fn-card-time">{formatNotifTime(latest.postTimeMs)}</span>
                      </div>
                      <div className="fn-stack-preview">{latestSnippet}</div>
                      <div className="fn-stack-more">
                        <span>Show {grp.items.length} notifications from {grp.appName}</span>
                      </div>
                    </div>
                  </div>
                </div>
              </div>
            ) : (
              <div className="fn-group-cards">
                {grp.items.map((n) => (
                  <NotificationCard
                    key={`${n.key}-${n.postTimeMs}`}
                    notif={n}
                    twoWayDismiss={twoWayDismiss}
                    highlighted={focusedNotif?.key === n.key}
                    autoOpenReply={Boolean(focusedNotif?.key === n.key && focusedNotif?.reply)}
                    onDismiss={onDismiss}
                    onMuteApp={onMuteApp}
                    onMuteSender={onMuteSender}
                    onToast={onToast}
                    onReplyFocusChange={onReplyFocusChange}
                  />
                ))}
              </div>
            )}
          </section>
        );
      })}
    </div>
  );
};
