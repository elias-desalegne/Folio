import React, { useEffect, useMemo, useState } from 'react';
import { listen } from '@tauri-apps/api/event';
import {
  AlertCircle,
  ArrowRight,
  CheckCircle2,
  FileOutput,
  FolderOpen,
  Loader2,
  X,
} from 'lucide-react';
import type {
  ConvertBatchResult,
  ConverterCapabilities,
  ConvertProgressEvent,
  FileEntry,
} from '../types';
import { api } from '../api';
import {
  CONVERTIBLE_EXCEL_EXTS,
  CONVERTIBLE_PPT_EXTS,
  CONVERTIBLE_WORD_EXTS,
  isConvertibleDocument,
} from '../utils/format';

interface ConvertModalProps {
  entries: FileEntry[];
  onClose: () => void;
  onComplete: (result: ConvertBatchResult) => void;
}

interface FormatOption {
  ext: string;
  label: string;
  desc: string;
}

const WORD_TARGETS: FormatOption[] = [
  { ext: 'pdf', label: 'PDF', desc: 'Portable Document' },
  { ext: 'docx', label: 'DOCX', desc: 'Word Document' },
  { ext: 'txt', label: 'TXT', desc: 'Plain Text' },
  { ext: 'html', label: 'HTML', desc: 'Web Page' },
  { ext: 'rtf', label: 'RTF', desc: 'Rich Text' },
  { ext: 'odt', label: 'ODT', desc: 'OpenDocument' },
  { ext: 'doc', label: 'DOC', desc: 'Word 97–2003' },
];

const EXCEL_TARGETS: FormatOption[] = [
  { ext: 'pdf', label: 'PDF', desc: 'Portable Document' },
  { ext: 'xlsx', label: 'XLSX', desc: 'Excel Workbook' },
  { ext: 'csv', label: 'CSV', desc: 'Comma-Separated' },
  { ext: 'html', label: 'HTML', desc: 'Web Page' },
];

const PPT_TARGETS: FormatOption[] = [
  { ext: 'pdf', label: 'PDF', desc: 'Portable Document' },
  { ext: 'pptx', label: 'PPTX', desc: 'PowerPoint' },
];

export const ConvertModal: React.FC<ConvertModalProps> = ({
  entries,
  onClose,
  onComplete,
}) => {
  const convertible = useMemo(
    () => entries.filter((e) => !e.isDir && isConvertibleDocument(e.extension)),
    [entries]
  );
  const skippedCount = entries.length - convertible.length;

  const formatOptions = useMemo<FormatOption[]>(() => {
    const hasWord = convertible.some((e) => CONVERTIBLE_WORD_EXTS.has(e.extension.toLowerCase()));
    const hasExcel = convertible.some((e) => CONVERTIBLE_EXCEL_EXTS.has(e.extension.toLowerCase()));
    const hasPpt = convertible.some((e) => CONVERTIBLE_PPT_EXTS.has(e.extension.toLowerCase()));

    if (hasExcel && !hasWord && !hasPpt) return EXCEL_TARGETS;
    if (hasPpt && !hasWord && !hasExcel) return PPT_TARGETS;
    if (hasWord && !hasExcel && !hasPpt) return WORD_TARGETS;

    // Mixed selection: PDF is universally supported across Word/Excel/PowerPoint
    const merged: FormatOption[] = [WORD_TARGETS[0]];
    if (hasWord) merged.push(...WORD_TARGETS.slice(1));
    return merged;
  }, [convertible]);

  const defaultFormat = useMemo(() => {
    const allPdf =
      convertible.length > 0 &&
      convertible.every((e) => e.extension.toLowerCase() === 'pdf');
    return allPdf ? 'docx' : 'pdf';
  }, [convertible]);

  const [targetFormat, setTargetFormat] = useState<string>(defaultFormat);
  const [useSubfolder, setUseSubfolder] = useState(false);
  const [overwrite, setOverwrite] = useState(false);
  const [caps, setCaps] = useState<ConverterCapabilities | null>(null);
  const [busy, setBusy] = useState(false);
  const [progress, setProgress] = useState<ConvertProgressEvent | null>(null);
  const [fileStatuses, setFileStatuses] = useState<
    Record<string, { status: 'converting' | 'done' | 'error'; error?: string }>
  >({});
  const [result, setResult] = useState<ConvertBatchResult | null>(null);

  useEffect(() => {
    api.getConverterCapabilities().then(setCaps).catch(() => {});
  }, []);

  useEffect(() => {
    if (!formatOptions.some((f) => f.ext === targetFormat)) {
      setTargetFormat(formatOptions[0]?.ext || 'pdf');
    }
  }, [formatOptions, targetFormat]);

  useEffect(() => {
    const unlisten = listen<ConvertProgressEvent>('convert-progress', (ev) => {
      const p = ev.payload;
      setProgress(p);
      setFileStatuses((prev) => ({
        ...prev,
        [p.fileName]: { status: p.status, error: p.error || undefined },
      }));
    });
    return () => {
      unlisten.then((fn) => fn()).catch(() => {});
    };
  }, []);

  const previewItems = useMemo(() => {
    return convertible.map((entry) => {
      const dot = entry.name.lastIndexOf('.');
      const stem = dot > 0 ? entry.name.slice(0, dot) : entry.name;
      const sameFormat = entry.extension.toLowerCase() === targetFormat.toLowerCase();
      return {
        entry,
        outName: `${stem}.${targetFormat}`,
        sameFormat,
      };
    });
  }, [convertible, targetFormat]);

  const actionableItems = useMemo(
    () => previewItems.filter((p) => !p.sameFormat),
    [previewItems]
  );

  const subfolderName = `Converted to ${targetFormat.toUpperCase()}`;

  const engineLabel = useMemo(() => {
    if (!caps) return 'Detecting converters...';
    const list: string[] = [];
    if (caps.wordCom) list.push('Microsoft Word');
    if (caps.excelCom) list.push('Excel');
    if (caps.powerpointCom) list.push('PowerPoint');
    if (caps.libreoffice) list.push('LibreOffice');
    if (list.length === 0 && caps.edge) list.push('Edge PDF');
    return list.length > 0
      ? `Engine: ${list.join(', ')}`
      : 'No Office / LibreOffice detected (TXT/MD/HTML only)';
  }, [caps]);

  const handleConvert = async () => {
    if (actionableItems.length === 0 || busy) return;
    setBusy(true);
    setResult(null);
    setProgress(null);
    setFileStatuses({});
    try {
      const res = await api.convertDocuments(
        actionableItems.map((p) => p.entry.path),
        targetFormat,
        useSubfolder ? subfolderName : null,
        overwrite
      );
      setResult(res);
      onComplete(res);
    } catch (e) {
      setResult({
        succeeded: [],
        failed: actionableItems.map((p) => ({
          sourcePath: p.entry.path,
          error: String(e),
        })),
        engineUsed: 'Error',
      });
    } finally {
      setBusy(false);
    }
  };

  const progressPct =
    progress && progress.total > 0
      ? Math.min(100, Math.round((progress.current / progress.total) * 100))
      : 0;

  return (
    <div className="modal-backdrop" onClick={() => !busy && onClose()}>
      <div className="modal-card convert-modal" onClick={(e) => e.stopPropagation()}>
        <div className="modal-header">
          <div className="modal-title-row">
            <FileOutput size={16} />
            <h3>
              Convert {convertible.length === 1 ? 'Document' : `${convertible.length} Documents`}
            </h3>
          </div>
          <button className="tool-btn" onClick={onClose} disabled={busy}>
            <X size={15} />
          </button>
        </div>

        {skippedCount > 0 && (
          <div className="convert-notice">
            {skippedCount} non-document item{skippedCount === 1 ? '' : 's'} in selection will be
            skipped.
          </div>
        )}

        <div className="convert-section">
          <div className="convert-section-label">
            <span>Convert to format</span>
            <span className="convert-engine-badge">{engineLabel}</span>
          </div>
          <div className="convert-format-grid">
            {formatOptions.map((opt) => (
              <button
                key={opt.ext}
                className={`convert-fmt-pill ${targetFormat === opt.ext ? 'active' : ''}`}
                disabled={busy}
                onClick={() => {
                  setTargetFormat(opt.ext);
                  setResult(null);
                }}
              >
                <span className="cfp-ext">.{opt.label}</span>
                <span className="cfp-desc">{opt.desc}</span>
              </button>
            ))}
          </div>
        </div>

        <div className="convert-options-row">
          <label className="convert-check">
            <input
              type="checkbox"
              checked={useSubfolder}
              disabled={busy}
              onChange={(e) => setUseSubfolder(e.target.checked)}
            />
            <FolderOpen size={13} />
            <span>Save into subfolder ({subfolderName})</span>
          </label>
          <label className="convert-check">
            <input
              type="checkbox"
              checked={overwrite}
              disabled={busy}
              onChange={(e) => setOverwrite(e.target.checked)}
            />
            <span>Overwrite existing files</span>
          </label>
        </div>

        {busy && (
          <div className="convert-progress-wrap">
            <div className="convert-progress-top">
              <span className="convert-progress-label">
                <Loader2 size={13} className="spin" />
                {progress
                  ? `Converting ${progress.current} of ${progress.total}: ${progress.fileName}`
                  : 'Starting converter...'}
              </span>
              <span className="convert-progress-pct">{progressPct}%</span>
            </div>
            <div className="convert-progress-track">
              <div className="convert-progress-fill" style={{ width: `${progressPct}%` }} />
            </div>
          </div>
        )}

        <div className="batch-preview convert-preview">
          {previewItems.map((p) => {
            const st = fileStatuses[p.entry.name];
            const failEntry = result?.failed.find((f) => f.sourcePath === p.entry.path);
            const okEntry = result?.succeeded.find((s) => s.sourcePath === p.entry.path);
            const status = okEntry
              ? 'done'
              : failEntry
              ? 'error'
              : st?.status || (p.sameFormat ? 'skip' : 'idle');

            return (
              <div
                key={p.entry.path}
                className={`batch-preview-row convert-preview-row ${
                  !p.sameFormat ? 'changed' : ''
                } status-${status}`}
                title={failEntry?.error || st?.error || `${p.entry.name} → ${p.outName}`}
              >
                <span className="bp-old">{p.entry.name}</span>
                <ArrowRight size={12} className="bp-arrow" />
                <span className="bp-new">
                  {p.sameFormat ? 'Already this format' : p.outName}
                </span>
                <span className="convert-row-status">
                  {status === 'converting' && <Loader2 size={12} className="spin" />}
                  {status === 'done' && <CheckCircle2 size={13} className="ok-icon" />}
                  {status === 'error' && <AlertCircle size={13} className="err-icon" />}
                </span>
              </div>
            );
          })}
        </div>

        {result && (
          <div className={`convert-summary ${result.failed.length > 0 ? 'has-err' : 'all-ok'}`}>
            <span>
              Converted {result.succeeded.length} of{' '}
              {result.succeeded.length + result.failed.length} file
              {result.succeeded.length + result.failed.length === 1 ? '' : 's'}
              {result.engineUsed && result.engineUsed !== 'None'
                ? ` via ${result.engineUsed}`
                : ''}
              .
            </span>
            {result.failed.length > 0 && result.failed[0].error && (
              <span className="convert-summary-err">{result.failed[0].error}</span>
            )}
          </div>
        )}

        <div className="modal-footer">
          <span className="modal-footnote">
            {actionableItems.length} file{actionableItems.length === 1 ? '' : 's'} ready to convert
          </span>
          <div className="modal-btns">
            <button className="btn-ghost" onClick={onClose} disabled={busy}>
              {result ? 'Close' : 'Cancel'}
            </button>
            {!result && (
              <button
                className="btn-primary"
                onClick={handleConvert}
                disabled={busy || actionableItems.length === 0}
              >
                {busy
                  ? 'Converting...'
                  : `Convert ${actionableItems.length} to .${targetFormat.toUpperCase()}`}
              </button>
            )}
          </div>
        </div>
      </div>
    </div>
  );
};
