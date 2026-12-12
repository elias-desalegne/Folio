import React, { useMemo, useState } from 'react';
import {
  Camera,
  Check,
  Download,
  Eye,
  Film,
  Image,
  Monitor,
  RefreshCw,
  Sparkles,
} from 'lucide-react';
import type { FileEntry, NavDirection, PhoneStatus } from '../types';
import { api } from '../api';
import { formatBytes } from '../utils/format';

interface PhonePhotosViewProps {
  entries: FileEntry[];
  loading: boolean;
  status: PhoneStatus | null;
  selectedPaths: Set<string>;
  navDirection: NavDirection;
  navKey: number;
  onSelect: (paths: Set<string>) => void;
  onQuickLook: (entry: FileEntry) => void;
  onOpenExternal: (entry: FileEntry) => void;
  onSaveToPc: (entries: FileEntry[]) => void;
  onSyncNow: () => void;
  isTouchActive?: boolean;
}

type AlbumFilter = 'all' | 'camera' | 'screenshots' | 'videos';
type GridDensity = 'compact' | 'comfortable' | 'large';

function formatPhotoDateGroup(ms: number): string {
  if (!ms) return 'Earlier';
  const d = new Date(ms);
  const now = new Date();
  const startToday = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  const day = 86_400_000;
  if (ms >= startToday) return 'Today';
  if (ms >= startToday - day) return 'Yesterday';
  if (ms >= startToday - 7 * day) return 'Earlier This Week';
  return d.toLocaleDateString([], { month: 'long', year: 'numeric' });
}

export const PhonePhotosView: React.FC<PhonePhotosViewProps> = ({
  entries,
  loading,
  status,
  selectedPaths,
  navDirection,
  navKey,
  onSelect,
  onQuickLook,
  onOpenExternal,
  onSaveToPc,
  onSyncNow,
  isTouchActive = false,
}) => {
  const [album, setAlbum] = useState<AlbumFilter>('all');
  const [density, setDensity] = useState<GridDensity>('comfortable');
  const [renderLimit, setRenderLimit] = useState(240);
  const lastPointerTypeRef = React.useRef<string>('mouse');

  const filtered = useMemo(() => {
    return entries.filter((e) => {
      if (album === 'videos') return e.category === 'video';
      if (album === 'screenshots') {
        const low = e.path.toLowerCase();
        return low.includes('screenshot') || e.name.toLowerCase().startsWith('screenshot');
      }
      if (album === 'camera') {
        return e.path.toLowerCase().includes('/dcim/camera/');
      }
      return true;
    });
  }, [entries, album]);

  const counts = useMemo(() => {
    let camera = 0;
    let screenshots = 0;
    let videos = 0;
    for (const e of entries) {
      if (e.category === 'video') videos++;
      const low = e.path.toLowerCase();
      if (low.includes('/dcim/camera/')) camera++;
      if (low.includes('screenshot') || e.name.toLowerCase().startsWith('screenshot')) screenshots++;
    }
    return { all: entries.length, camera, screenshots, videos };
  }, [entries]);

  const visibleSlice = useMemo(() => filtered.slice(0, renderLimit), [filtered, renderLimit]);

  const dateGroups = useMemo(() => {
    const groups: { label: string; items: FileEntry[] }[] = [];
    const map = new Map<string, FileEntry[]>();
    for (const item of visibleSlice) {
      const label = formatPhotoDateGroup(item.modifiedMs);
      let list = map.get(label);
      if (!list) {
        list = [];
        map.set(label, list);
        groups.push({ label, items: list });
      }
      list.push(item);
    }
    return groups;
  }, [visibleSlice]);

  const tileMinWidth =
    density === 'compact' ? 116 : density === 'large' ? 210 : 156;

  const toggleSelect = (e: React.MouseEvent, item: FileEntry) => {
    e.stopPropagation();
    const next = new Set(selectedPaths);
    if (e.ctrlKey || e.metaKey || selectedPaths.size > 0) {
      if (next.has(item.path)) next.delete(item.path);
      else next.add(item.path);
    } else {
      next.add(item.path);
    }
    onSelect(next);
  };

  const selectedItems = useMemo(
    () => entries.filter((e) => selectedPaths.has(e.path)),
    [entries, selectedPaths]
  );

  return (
    <div className="file-pane active-pane" onClick={() => onSelect(new Set())}>
      {/* Clean Apple/Google Photos style top bar */}
      <div className="pp-header-bar" onClick={(e) => e.stopPropagation()}>
        <div className="pp-pills">
          <button
            className={`pp-pill ${album === 'all' ? 'active' : ''}`}
            onClick={() => setAlbum('all')}
          >
            <Sparkles size={13} />
            <span>All Photos</span>
            <span className="pp-pill-count">{counts.all}</span>
          </button>
          <button
            className={`pp-pill ${album === 'camera' ? 'active' : ''}`}
            onClick={() => setAlbum('camera')}
          >
            <Camera size={13} />
            <span>Camera</span>
            <span className="pp-pill-count">{counts.camera}</span>
          </button>
          <button
            className={`pp-pill ${album === 'screenshots' ? 'active' : ''}`}
            onClick={() => setAlbum('screenshots')}
          >
            <Monitor size={13} />
            <span>Screenshots</span>
            <span className="pp-pill-count">{counts.screenshots}</span>
          </button>
          <button
            className={`pp-pill ${album === 'videos' ? 'active' : ''}`}
            onClick={() => setAlbum('videos')}
          >
            <Film size={13} />
            <span>Videos</span>
            <span className="pp-pill-count">{counts.videos}</span>
          </button>
        </div>

        <div className="pp-right-controls">
          {selectedItems.length > 0 && (
            <button
              className="pp-save-btn"
              onClick={() => onSaveToPc(selectedItems)}
              title="Copy selected photos to your PC Downloads folder"
            >
              <Download size={13} />
              <span>Copy {selectedItems.length} to PC</span>
            </button>
          )}
          <div className="pp-density-group" title="Thumbnail grid size">
            {(['compact', 'comfortable', 'large'] as GridDensity[]).map((d) => (
              <button
                key={d}
                className={`pp-density-btn ${density === d ? 'active' : ''}`}
                onClick={() => setDensity(d)}
              >
                {d === 'compact' ? 'S' : d === 'comfortable' ? 'M' : 'L'}
              </button>
            ))}
          </div>
          <button
            className="pp-sync-btn"
            onClick={onSyncNow}
            title={`Refresh photos from ${status?.phoneName || 'Phone'}`}
          >
            <RefreshCw size={13} className={loading ? 'spin' : ''} />
          </button>
        </div>
      </div>

      <div className="file-scroll pp-scroll">
        <div key={navKey} className={`nav-stage nav-${navDirection}`}>
          {loading && entries.length === 0 ? (
            <div className="empty-state">
              <div className="spinner" />
              <span>Syncing MediaStore roll from {status?.phoneName || 'Phone'}...</span>
            </div>
          ) : dateGroups.length === 0 ? (
            <div className="empty-state">
              <Image size={32} style={{ opacity: 0.45 }} />
              <span>No photos in this album yet</span>
            </div>
          ) : (
            <>
              {dateGroups.map((group) => (
                <section key={group.label} className="pp-date-section">
                  <div className="pp-date-header">
                    <span className="pp-date-title">{group.label}</span>
                    <span className="pp-date-count">{group.items.length}</span>
                  </div>
                  <div
                    className="pp-masonry-grid"
                    style={{
                      gridTemplateColumns: `repeat(auto-fill, minmax(${tileMinWidth}px, 1fr))`,
                    }}
                  >
                    {group.items.map((item) => {
                      const isSel = selectedPaths.has(item.path);
                      const isVid = item.category === 'video';
                      return (
                        <div
                          key={item.path}
                          className={`pp-tile ${isSel ? 'selected' : ''}`}
                          draggable
                          onDragStart={(e) => {
                            const paths =
                              selectedPaths.has(item.path) && selectedPaths.size > 1
                                ? Array.from(selectedPaths)
                                : [item.path];
                            e.dataTransfer.setData(
                              'application/x-velo-paths',
                              JSON.stringify(paths)
                            );
                            e.dataTransfer.effectAllowed = 'copy';
                          }}
                          onPointerDown={(e) => {
                            lastPointerTypeRef.current = e.pointerType || 'mouse';
                          }}
                          onClick={(e) => {
                            e.stopPropagation();
                            const isTouchTap =
                              isTouchActive || lastPointerTypeRef.current === 'touch';
                            if (isTouchTap && !e.ctrlKey && !e.metaKey && !e.shiftKey) {
                              if (selectedPaths.size > 0) {
                                toggleSelect(e, item);
                              } else {
                                onSelect(new Set([item.path]));
                                onQuickLook(item);
                              }
                              return;
                            }
                            if (e.ctrlKey || e.metaKey || e.shiftKey) {
                              toggleSelect(e, item);
                            } else {
                              onSelect(new Set([item.path]));
                            }
                          }}
                          onDoubleClick={(e) => {
                            e.stopPropagation();
                            onOpenExternal(item);
                          }}
                          title={`${item.name} (${formatBytes(item.size)}) — Click to select, Space for QuickLook, Double-click to open`}
                        >
                          <img
                            src={api.toAssetUrl(item.path, false)}
                            alt={item.name}
                            loading="lazy"
                            decoding="async"
                          />

                          {isVid && (
                            <span className="pp-video-badge">
                              <Film size={10} />
                              <span>VIDEO</span>
                            </span>
                          )}

                          <button
                            className={`pp-check ${isSel ? 'checked' : ''}`}
                            onClick={(e) => toggleSelect(e, item)}
                            title="Select"
                          >
                            {isSel && <Check size={11} strokeWidth={3} />}
                          </button>

                          <div className="pp-tile-hover">
                            <button
                              className="pp-tile-act"
                              onClick={(e) => {
                                e.stopPropagation();
                                onQuickLook(item);
                              }}
                              title="QuickLook (Space)"
                            >
                              <Eye size={13} />
                            </button>
                            <button
                              className="pp-tile-act"
                              onClick={(e) => {
                                e.stopPropagation();
                                onSaveToPc([item]);
                              }}
                              title="Copy to PC Downloads"
                            >
                              <Download size={13} />
                            </button>
                          </div>
                        </div>
                      );
                    })}
                  </div>
                </section>
              ))}

              {filtered.length > renderLimit && (
                <div className="pp-load-more-wrap">
                  <button
                    className="pp-load-more-btn"
                    onClick={(e) => {
                      e.stopPropagation();
                      setRenderLimit((n) => n + 300);
                    }}
                  >
                    Load more ({filtered.length - renderLimit} remaining)
                  </button>
                </div>
              )}
            </>
          )}
        </div>
      </div>
    </div>
  );
};
