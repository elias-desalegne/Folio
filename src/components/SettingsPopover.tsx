import React, { useEffect, useRef, useState } from 'react';
import { Check, FolderCog, Hand, Layout, SlidersHorizontal, Sparkles, X } from 'lucide-react';
import type { TouchMode, UiStyle, UserSettings, WindowEffect } from '../types';
import { api } from '../api';

interface SettingsPopoverProps {
  open: boolean;
  windowEffect: WindowEffect;
  showHidden: boolean;
  settings: UserSettings;
  onClose: () => void;
  onSelectEffect: (effect: WindowEffect) => void;
  onToggleHidden: () => void;
  onUpdateSettings: (patch: Partial<UserSettings>) => void;
  onToast: (msg: string) => void;
}

const UI_STYLES: { id: UiStyle; label: string; desc: string }[] = [
  {
    id: 'folio',
    label: 'Folio Modern',
    desc: 'Frosted glass & full Folio tools with Win11 folder continuity',
  },
  {
    id: 'classic-explorer',
    label: 'Windows 11 Chrome',
    desc: 'Classic Explorer tab/toolbar framing with all Folio features',
  },
];

const EFFECTS: { id: WindowEffect; label: string; desc: string; wide?: boolean }[] = [
  { id: 'glass', label: 'Clear Glass', desc: 'Full-window luminous frosted glass slab', wide: true },
  { id: 'acrylic', label: 'Acrylic', desc: 'Frosted obsidian glass' },
  { id: 'mica', label: 'Mica', desc: 'Wallpaper-tinted native' },
  { id: 'tabbed', label: 'Mica Alt', desc: 'Deep translucent layer' },
  { id: 'solid', label: 'Solid', desc: 'Crisp matte obsidian' },
];

const TOUCH_MODES: { id: TouchMode; label: string; desc: string }[] = [
  { id: 'auto', label: 'Auto', desc: 'Adapts on touch' },
  { id: 'on', label: 'Touch', desc: 'Larger tap targets' },
  { id: 'off', label: 'Mouse', desc: 'Compact pointer UI' },
];

export const SettingsPopover: React.FC<SettingsPopoverProps> = ({
  open,
  windowEffect,
  showHidden,
  settings,
  onClose,
  onSelectEffect,
  onToggleHidden,
  onUpdateSettings,
  onToast,
}) => {
  const ref = useRef<HTMLDivElement>(null);
  const [isDefaultFm, setIsDefaultFm] = useState(false);
  const [togglingDefault, setTogglingDefault] = useState(false);
  const [isStartupBg, setIsStartupBg] = useState(false);
  const [togglingStartupBg, setTogglingStartupBg] = useState(false);

  useEffect(() => {
    if (!open) return;
    api.isDefaultFileManager().then(setIsDefaultFm).catch(() => {});
    api.isStartupBackgroundEnabled().then(setIsStartupBg).catch(() => {});
  }, [open]);

  const handleToggleDefaultFm = async () => {
    setTogglingDefault(true);
    try {
      const next = await api.setDefaultFileManager(!isDefaultFm);
      setIsDefaultFm(next);
      onToast(
        next
          ? 'Folio is now your default folder handler (reversible anytime)'
          : 'Restored Windows File Explorer as default'
      );
    } catch (e) {
      onToast(String(e));
    } finally {
      setTogglingDefault(false);
    }
  };

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      const target = e.target as HTMLElement | null;
      if (target?.closest('[data-settings-trigger]')) return;
      if (ref.current && !ref.current.contains(target as Node)) {
        onClose();
      }
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onClose();
    };
    window.addEventListener('mousedown', onDown);
    window.addEventListener('keydown', onKey);
    return () => {
      window.removeEventListener('mousedown', onDown);
      window.removeEventListener('keydown', onKey);
    };
  }, [open, onClose]);

  if (!open) return null;

  return (
    <div className="settings-popover" ref={ref} onClick={(e) => e.stopPropagation()}>
      <div className="settings-header">
        <div className="settings-title">
          <SlidersHorizontal size={14} />
          <span>Appearance &amp; Behavior</span>
        </div>
        <button className="tool-btn" onClick={onClose} title="Close">
          <X size={14} />
        </button>
      </div>

      <div className="settings-section">
        <div className="settings-label">
          <Hand size={12} />
          <span>Touch &amp; Input Mode</span>
        </div>
        <div className="settings-touch-grid">
          {TOUCH_MODES.map((tm) => {
            const active = (settings.touchMode || 'auto') === tm.id;
            return (
              <button
                key={tm.id}
                className={`effect-card ${active ? 'active' : ''}`}
                onClick={() => onUpdateSettings({ touchMode: tm.id })}
              >
                <div className="effect-card-top">
                  <span>{tm.label}</span>
                  {active && <Check size={12} />}
                </div>
                <span className="effect-card-desc">{tm.desc}</span>
              </button>
            );
          })}
        </div>
      </div>

      <div className="settings-divider" />

      <div className="settings-section">
        <div className="settings-label">
          <Layout size={12} />
          <span>Interface Style</span>
        </div>
        <div className="settings-style-grid">
          {UI_STYLES.map((st) => {
            const active = settings.uiStyle === st.id;
            return (
              <button
                key={st.id}
                className={`effect-card ${active ? 'active' : ''}`}
                onClick={() => onUpdateSettings({ uiStyle: st.id })}
              >
                <div className="effect-card-top">
                  <span>{st.label}</span>
                  {active && <Check size={12} />}
                </div>
                <span className="effect-card-desc">{st.desc}</span>
              </button>
            );
          })}
        </div>
      </div>

      <div className="settings-divider" />

      <div className="settings-section">
        <div className="settings-label">
          <Sparkles size={12} />
          <span>Window Material</span>
        </div>
        <div className="settings-effect-grid">
          {EFFECTS.map((ef) => (
            <button
              key={ef.id}
              className={`effect-card ${ef.wide ? 'effect-card-wide' : ''} ${windowEffect === ef.id ? 'active' : ''}`}
              onClick={() => onSelectEffect(ef.id)}
            >
              <div className="effect-card-top">
                <span>{ef.label}</span>
                {windowEffect === ef.id && <Check size={12} />}
              </div>
              <span className="effect-card-desc">{ef.desc}</span>
            </button>
          ))}
        </div>
      </div>

      {windowEffect !== 'solid' && (
        <div className="settings-section">
          <div className="settings-slider-row">
            <span className="settings-label">Glass Tint Depth</span>
            <span className="settings-val">{Math.round(settings.glassOpacity * 100)}%</span>
          </div>
          <input
            type="range"
            min={0.00}
            max={0.72}
            step={0.02}
            value={settings.glassOpacity}
            onChange={(e) => onUpdateSettings({ glassOpacity: parseFloat(e.target.value) })}
            className="settings-slider"
          />
        </div>
      )}

      <div className="settings-divider" />

      <div className="settings-toggles">
        <label className="settings-toggle-row">
          <span>Show hidden files &amp; folders</span>
          <input type="checkbox" checked={showHidden} onChange={onToggleHidden} />
          <span className="fluent-switch" />
        </label>

        <label className="settings-toggle-row">
          <span>Show file extensions</span>
          <input
            type="checkbox"
            checked={settings.showExtensions}
            onChange={(e) => onUpdateSettings({ showExtensions: e.target.checked })}
          />
          <span className="fluent-switch" />
        </label>

        <label className="settings-toggle-row">
          <span>Quick-action buttons on hover</span>
          <input
            type="checkbox"
            checked={settings.showHoverActions}
            onChange={(e) => onUpdateSettings({ showHoverActions: e.target.checked })}
          />
          <span className="fluent-switch" />
        </label>

        <label className="settings-toggle-row">
          <span>Double-click empty space to go back</span>
          <input
            type="checkbox"
            checked={settings.doubleClickEmptyGoesBack}
            onChange={(e) => onUpdateSettings({ doubleClickEmptyGoesBack: e.target.checked })}
          />
          <span className="fluent-switch" />
        </label>
      </div>

      <div className="settings-divider" />

      <div className="settings-section">
        <div className="settings-label">
          <FolderCog size={12} />
          <span>Windows Integration</span>
        </div>
        <label className="settings-toggle-row">
          <span>Set Folio as default file manager</span>
          <input
            type="checkbox"
            checked={isDefaultFm}
            disabled={togglingDefault}
            onChange={handleToggleDefaultFm}
          />
          <span className="fluent-switch" />
        </label>
        <label className="settings-toggle-row">
          <span>Always-on Phone Bridge on startup</span>
          <input
            type="checkbox"
            checked={isStartupBg}
            disabled={togglingStartupBg}
            onChange={async () => {
              setTogglingStartupBg(true);
              try {
                const next = await api.setStartupBackgroundEnabled(!isStartupBg);
                setIsStartupBg(next);
                onToast(
                  next
                    ? 'Folio will start silently in the System Tray on Windows login'
                    : 'Removed Folio from Windows startup'
                );
              } catch (e) {
                onToast(String(e));
              } finally {
                setTogglingStartupBg(false);
              }
            }}
          />
          <span className="fluent-switch" />
        </label>
        <div className="settings-hint">
          Closing Folio minimizes to the System Tray so your phone can send files, sync screenshots, and &ldquo;Copy to PC&rdquo; directly to your Windows clipboard 24/7.
        </div>
      </div>
    </div>
  );
};
