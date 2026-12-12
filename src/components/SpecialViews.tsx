import React, { useEffect, useState } from 'react';
import { ChevronDown, Pin } from 'lucide-react';
import type { DriveInfo, FileEntry, NavDirection, QuickAccessItem, UiStyle } from '../types';
import { api } from '../api';
import { formatBytes, formatDate, getPathBasename, isImagePreviewable } from '../utils/format';
import { FileIcon, FluentFolderIcon } from './FileIcon';
import { Win11DriveIcon } from './Win11Icons';

const useItemCount = (path: string) => {
  const [count, setCount] = useState<number | null>(null);
  useEffect(() => {
    let alive = true;
    api
      .listDirectory(path, false)
      .then((l) => alive && setCount(l.length))
      .catch(() => alive && setCount(null));
    return () => {
      alive = false;
    };
  }, [path]);
  return count;
};

const FolderCard: React.FC<{
  path: string;
  name: string;
  pinned?: boolean;
  index: number;
  onOpen: () => void;
}> = ({ path, name, pinned, index, onOpen }) => {
  const count = useItemCount(path);
  return (
    <button
      className="special-folder-card"
      style={{ animationDelay: `${index * 18}ms` }}
      title={path}
      onClick={onOpen}
    >
      <FluentFolderIcon size={34} />
      <div className="special-card-info">
        <div className="special-card-name">
          {name} {pinned && <Pin size={10} className="inline-pin" />}
        </div>
        <div className="special-card-sub">
          {count === null ? '\u00A0' : `${count} ${count === 1 ? 'item' : 'items'}`}
        </div>
      </div>
    </button>
  );
};

const RecentStrip: React.FC<{
  downloadsPath?: string;
  onQuickLook: (entry: FileEntry) => void;
  onOpenExternal: (entry: FileEntry) => void;
}> = ({ downloadsPath, onQuickLook, onOpenExternal }) => {
  const [items, setItems] = useState<FileEntry[] | null>(null);

  useEffect(() => {
    if (!downloadsPath) return;
    let alive = true;
    api
      .listDirectory(downloadsPath, false)
      .then((list) => {
        if (!alive) return;
        setItems(
          list
            .filter((e) => !e.isDir)
            .sort((a, b) => b.modifiedMs - a.modifiedMs)
            .slice(0, 8),
        );
      })
      .catch(() => alive && setItems([]));
    return () => {
      alive = false;
    };
  }, [downloadsPath]);

  if (!downloadsPath || !items || items.length === 0) return null;

  return (
    <>
      <div className="special-section-title">Recent downloads</div>
      <div className="home-recent-grid">
        {items.map((f, i) => (
          <button
            key={f.path}
            className="home-recent-card"
            style={{ animationDelay: `${i * 22}ms` }}
            title={f.name}
            onClick={() => onQuickLook(f)}
            onDoubleClick={() => onOpenExternal(f)}
          >
            <div className="home-recent-thumb">
              {isImagePreviewable(f.extension) ? (
                <img src={api.toAssetUrl(f.path)} alt="" loading="lazy" decoding="async" />
              ) : (
                <FileIcon category={f.category} extension={f.extension} path={f.path} size={36} />
              )}
            </div>
            <div className="home-recent-name">{f.name}</div>
            <div className="home-recent-meta">
              {formatDate(f.modifiedMs)} Â· {formatBytes(f.size)}
            </div>
          </button>
        ))}
      </div>
    </>
  );
};

interface SpecialViewsProps {
  mode: 'home' | 'this-pc' | 'gallery';
  uiStyle: UiStyle;
  quickAccess: QuickAccessItem[];
  pinnedPaths: string[];
  drives: DriveInfo[];
  navDirection: NavDirection;
  navKey: number;
  onNavigate: (path: string, dir?: NavDirection) => void;
  onQuickLook: (entry: FileEntry) => void;
  onOpenExternal: (entry: FileEntry) => void;
}

export const SpecialViews: React.FC<SpecialViewsProps> = ({
  mode,
  uiStyle,
  quickAccess,
  pinnedPaths,
  drives,
  navDirection,
  navKey,
  onNavigate,
  onQuickLook,
  onOpenExternal,
}) => {
  const [galleryImages, setGalleryImages] = useState<FileEntry[]>([]);
  const [loadingGallery, setLoadingGallery] = useState(false);

  useEffect(() => {
    if (mode !== 'gallery') return;
    setLoadingGallery(true);
    api
      .listGalleryImages(300)
      .then(setGalleryImages)
      .catch(() => setGalleryImages([]))
      .finally(() => setLoadingGallery(false));
  }, [mode]);

  if (mode === 'gallery') {
    return (
      <div className="file-pane active-pane">
        <div className="file-scroll special-scroll">
          <div key={navKey} className={`nav-stage nav-${navDirection}`}>
            <div className="special-section-title">
              Gallery â€” Pictures & Downloads ({galleryImages.length})
            </div>
            {loadingGallery ? (
              <div className="empty-state">
                <div className="spinner" />
                <span>Scanning photos...</span>
              </div>
            ) : galleryImages.length === 0 ? (
              <div className="empty-state">No images found in Pictures or Downloads</div>
            ) : (
              <div className="gallery-grid">
                {galleryImages.map((img) => (
                  <div
                    key={img.path}
                    className="gallery-card"
                    onClick={() => onQuickLook(img)}
                    onDoubleClick={() => onOpenExternal(img)}
                    title={`${img.name} â€” Click for QuickLook`}
                  >
                    <img
                      src={api.toAssetUrl(img.path)}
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
  }

  const normalize = (p: string) => p.replace(/[\\/]+$/, '').toLowerCase();
  const quickFolders = quickAccess.filter((q) => q.name !== 'Home');
  const quickNorms = new Set(quickFolders.map((q) => normalize(q.path)));
  const extraPinned = pinnedPaths.filter((p) => !quickNorms.has(normalize(p)));

  const hour = new Date().getHours();
  const greeting = hour < 5 ? 'Good night' : hour < 12 ? 'Good morning' : hour < 18 ? 'Good afternoon' : 'Good evening';
  const today = new Date().toLocaleDateString(undefined, { weekday: 'long', month: 'long', day: 'numeric' });
  return (
    <div className="file-pane active-pane">
      <div className="file-scroll special-scroll">
        <div key={navKey} className={`nav-stage nav-${navDirection}`}>
          {mode === 'home' && (
            <>
              <header className="home-hero">
                <div className="home-hero-title">{greeting}</div>
                <div className="home-hero-sub">{today}</div>
              </header>
              <div className="special-section-title">Quick access</div>
              <div className="special-folder-grid">
                {quickFolders.map((q, i) => (
                  <FolderCard key={q.path} path={q.path} name={q.name} index={i} onOpen={() => onNavigate(q.path, 'in')} />
                ))}
                {extraPinned.map((p, i) => (
                  <FolderCard key={`pin-${normalize(p)}`} path={p} name={getPathBasename(p)} pinned index={quickFolders.length + i} onOpen={() => onNavigate(p, 'in')} />
                ))}
              </div>
              <RecentStrip
                downloadsPath={quickFolders.find((q) => q.name.toLowerCase() === 'downloads')?.path}
                onQuickLook={onQuickLook}
                onOpenExternal={onOpenExternal}
              />
            </>
          )}

          <div className="special-section-title">
            {uiStyle === 'classic-explorer' ? (
              <span className="classic-section-hdr">
                <ChevronDown size={13} />
                <span>Devices and drives</span>
              </span>
            ) : (
              `Devices and drives (${drives.length})`
            )}
          </div>
          <div className="special-drive-grid">
            {drives.map((d) => {
              const used = Math.max(0, d.totalSpace - d.availableSpace);
              const pct = d.totalSpace > 0 ? Math.min(100, (used / d.totalSpace) * 100) : 0;
              const isOsDrive = d.mountPoint.toUpperCase().startsWith('C:');
              return (
                <button
                  key={d.mountPoint}
                  className="special-drive-card"
                  onClick={() => onNavigate(d.mountPoint, 'in')}
                >
                  <div className="special-drive-icon">
                    <Win11DriveIcon size={40} isOsDrive={isOsDrive} />
                  </div>
                  <div className="special-drive-body">
                    <div className="special-card-name">{d.name}</div>
                    <div className="drive-bar-track lg">
                      <div
                        className={`drive-bar-fill ${pct > 88 ? 'warn' : ''}`}
                        style={{ width: `${pct}%` }}
                      />
                    </div>
                    <div className="special-card-sub">
                      {formatBytes(d.availableSpace)} free of {formatBytes(d.totalSpace)}
                    </div>
                  </div>
                </button>
              );
            })}
          </div>
        </div>
      </div>
    </div>
  );
};

