import React, { useCallback, useEffect, useMemo, useState } from 'react';
import { Check, RefreshCw, RotateCcw, Trash2 } from 'lucide-react';
import type { NavDirection, RecycleBinItem } from '../types';
import { api } from '../api';
import { formatBytes, formatDate } from '../utils/format';
import { FileIcon } from './FileIcon';

interface RecycleBinViewProps {
  filter: string;
  navDirection: NavDirection;
  navKey: number;
  refreshTrigger: number;
  onToast: (msg: string) => void;
  onCountChange?: (total: number, visible: number, selected: number, selectedSize: number) => void;
}

export const RecycleBinView: React.FC<RecycleBinViewProps> = ({
  filter,
  navDirection,
  navKey,
  refreshTrigger,
  onToast,
  onCountChange,
}) => {
  const [items, setItems] = useState<RecycleBinItem[]>([]);
  const [loading, setLoading] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [selectedIds, setSelectedIds] = useState<Set<string>>(new Set());
  const [anchorId, setAnchorId] = useState<string | null>(null);

  const loadBin = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const res = await api.listRecycleBin();
      setItems(res);
      setSelectedIds((prev) => {
        const valid = new Set(res.map((r) => r.id));
        const next = new Set<string>();
        prev.forEach((id) => {
          if (valid.has(id)) next.add(id);
        });
        return next;
      });
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    loadBin();
  }, [loadBin, refreshTrigger]);

  const visibleItems = useMemo(() => {
    const q = filter.trim().toLowerCase();
    if (!q) return items;
    return items.filter(
      (it) =>
        it.name.toLowerCase().includes(q) || it.originalParent.toLowerCase().includes(q)
    );
  }, [items, filter]);

  const totalSize = useMemo(
    () => items.reduce((acc, it) => acc + (it.isDir ? 0 : it.size), 0),
    [items]
  );

  const selectedSize = useMemo(
    () =>
      visibleItems
        .filter((it) => selectedIds.has(it.id))
        .reduce((acc, it) => acc + (it.isDir ? 0 : it.size), 0),
    [visibleItems, selectedIds]
  );

  useEffect(() => {
    onCountChange?.(items.length, visibleItems.length, selectedIds.size, selectedSize);
  }, [items.length, visibleItems.length, selectedIds.size, selectedSize, onCountChange]);

  const allSelected =
    visibleItems.length > 0 && visibleItems.every((it) => selectedIds.has(it.id));

  const handleRowClick = (e: React.MouseEvent, item: RecycleBinItem) => {
    e.stopPropagation();
    if (e.ctrlKey || e.metaKey) {
      const next = new Set(selectedIds);
      if (next.has(item.id)) next.delete(item.id);
      else next.add(item.id);
      setAnchorId(item.id);
      setSelectedIds(next);
    } else if (e.shiftKey && anchorId) {
      const start = visibleItems.findIndex((x) => x.id === anchorId);
      const end = visibleItems.findIndex((x) => x.id === item.id);
      if (start !== -1 && end !== -1) {
        const [lo, hi] = start < end ? [start, end] : [end, start];
        setSelectedIds(new Set(visibleItems.slice(lo, hi + 1).map((x) => x.id)));
        return;
      }
      setSelectedIds(new Set([item.id]));
    } else {
      setAnchorId(item.id);
      setSelectedIds(new Set([item.id]));
    }
  };

  const toggleCheckbox = (e: React.MouseEvent, item: RecycleBinItem) => {
    e.stopPropagation();
    const next = new Set(selectedIds);
    if (next.has(item.id)) next.delete(item.id);
    else next.add(item.id);
    setAnchorId(item.id);
    setSelectedIds(next);
  };

  const handleRestore = async (ids: string[]) => {
    if (ids.length === 0 || busy) return;
    setBusy(true);
    try {
      const count = await api.restoreRecycleBinItems(ids);
      onToast(`Restored ${count} item${count === 1 ? '' : 's'} to original location`);
      setSelectedIds(new Set());
      await loadBin();
    } catch (e) {
      onToast(String(e));
    } finally {
      setBusy(false);
    }
  };

  const handlePurge = async (ids: string[]) => {
    if (ids.length === 0 || busy) return;
    const ok = window.confirm(
      `Permanently delete ${ids.length} item${ids.length === 1 ? '' : 's'} from Recycle Bin? This cannot be undone.`
    );
    if (!ok) return;
    setBusy(true);
    try {
      const count = await api.purgeRecycleBinItems(ids);
      onToast(`Permanently deleted ${count} item${count === 1 ? '' : 's'}`);
      setSelectedIds(new Set());
      await loadBin();
    } catch (e) {
      onToast(String(e));
    } finally {
      setBusy(false);
    }
  };

  const handleEmpty = async () => {
    if (items.length === 0 || busy) return;
    const ok = window.confirm(
      `Empty Recycle Bin (${items.length} item${items.length === 1 ? '' : 's'})? This cannot be undone.`
    );
    if (!ok) return;
    setBusy(true);
    try {
      const count = await api.emptyRecycleBin();
      onToast(`Emptied Recycle Bin (${count} item${count === 1 ? '' : 's'} removed)`);
      setSelectedIds(new Set());
      await loadBin();
    } catch (e) {
      onToast(String(e));
    } finally {
      setBusy(false);
    }
  };

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      if (
        target &&
        (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA' || target.isContentEditable)
      ) {
        return;
      }
      if (e.ctrlKey && e.key.toLowerCase() === 'a') {
        e.preventDefault();
        setSelectedIds(new Set(visibleItems.map((it) => it.id)));
      } else if (e.key === 'Delete' && selectedIds.size > 0) {
        e.preventDefault();
        handlePurge(Array.from(selectedIds));
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [visibleItems, selectedIds, busy]);

  return (
    <div className="file-pane active-pane recycle-pane">
      <div className="recycle-header">
        <div className="recycle-header-left">
          <Trash2 size={16} className="recycle-header-icon" />
          <span className="recycle-title">Recycle Bin</span>
          <span className="recycle-meta">
            {items.length} item{items.length === 1 ? '' : 's'}
            {totalSize > 0 ? ` · ${formatBytes(totalSize)}` : ''}
          </span>
        </div>
        <div className="recycle-header-actions">
          {selectedIds.size > 0 ? (
            <>
              <button
                className="recycle-act-btn primary"
                disabled={busy}
                onClick={() => handleRestore(Array.from(selectedIds))}
              >
                <RotateCcw size={13} />
                <span>Restore ({selectedIds.size})</span>
              </button>
              <button
                className="recycle-act-btn danger"
                disabled={busy}
                onClick={() => handlePurge(Array.from(selectedIds))}
              >
                <Trash2 size={13} />
                <span>Delete Permanently</span>
              </button>
            </>
          ) : (
            <>
              <button
                className="recycle-act-btn"
                disabled={busy || items.length === 0}
                onClick={() => handleRestore(items.map((it) => it.id))}
              >
                <RotateCcw size={13} />
                <span>Restore All</span>
              </button>
              <button
                className="recycle-act-btn danger"
                disabled={busy || items.length === 0}
                onClick={handleEmpty}
              >
                <Trash2 size={13} />
                <span>Empty Recycle Bin</span>
              </button>
            </>
          )}
          <button
            className="recycle-act-btn icon-only"
            disabled={loading || busy}
            onClick={loadBin}
            title="Refresh Recycle Bin"
          >
            <RefreshCw size={13} className={loading ? 'spin' : ''} />
          </button>
        </div>
      </div>

      <div className="list-header recycle-list-header">
        <div className="col-check-hdr">
          <button
            className={`row-checkbox header-cb ${allSelected ? 'checked' : ''}`}
            onClick={(e) => {
              e.stopPropagation();
              if (allSelected) setSelectedIds(new Set());
              else setSelectedIds(new Set(visibleItems.map((x) => x.id)));
            }}
            title={allSelected ? 'Deselect all' : 'Select all'}
          >
            {allSelected && <Check size={10} strokeWidth={3} />}
          </button>
        </div>
        <div className="col-name">Name</div>
        <div className="col-orig-loc">Original Location</div>
        <div className="col-date">Date Deleted</div>
        <div className="col-size">Size</div>
      </div>

      <div className="file-scroll" onClick={() => setSelectedIds(new Set())}>
        <div key={navKey} className={`nav-stage nav-${navDirection}`}>
          {error ? (
            <div className="empty-state error">
              <p>{error}</p>
            </div>
          ) : loading && items.length === 0 ? (
            <div className="empty-state">
              <div className="spinner" />
              <span>Loading Recycle Bin...</span>
            </div>
          ) : visibleItems.length === 0 ? (
            <div className="empty-state">
              <Trash2 size={36} className="empty-icon" />
              <span>{items.length === 0 ? 'Recycle Bin is empty' : 'No matching items'}</span>
            </div>
          ) : (
            <div className="recycle-list">
              {visibleItems.map((item) => {
                const selected = selectedIds.has(item.id);
                return (
                  <div
                    key={item.id}
                    className={`file-row recycle-row ${selected ? 'selected' : ''}`}
                    onClick={(e) => handleRowClick(e, item)}
                    onDoubleClick={(e) => {
                      e.stopPropagation();
                      handleRestore([item.id]);
                    }}
                    title="Double-click to restore to original location"
                  >
                    <div className="col-check">
                      <button
                        className={`row-checkbox ${selected ? 'checked' : ''}`}
                        onClick={(e) => toggleCheckbox(e, item)}
                        tabIndex={-1}
                      >
                        {selected && <Check size={10} strokeWidth={3} />}
                      </button>
                    </div>
                    <div className="col-name cell-name">
                      <FileIcon
                        category={item.category}
                        extension={item.extension}
                        path={item.originalPath}
                        isDir={item.isDir}
                        size={19}
                      />
                      <span className="entry-name" title={item.name}>
                        {item.name}
                      </span>
                    </div>
                    <div className="col-orig-loc cell-muted" title={item.originalParent}>
                      {item.originalParent}
                    </div>
                    <div className="col-date cell-muted">{formatDate(item.deletedMs)}</div>
                    <div className="col-size cell-muted">
                      {item.isDir ? 'Folder' : formatBytes(item.size)}
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </div>
      </div>
    </div>
  );
};
