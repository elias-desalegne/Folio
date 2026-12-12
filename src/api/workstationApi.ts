import { invoke } from '@tauri-apps/api/core';
import type {
  ConvertBatchResult,
  ConverterCapabilities,
  ExecutableInfo,
  FolderSummary,
  IconRequest,
  OfficePreview,
  TextPreview,
  ZipEntryInfo,
} from '../types';

export const workstationApi = {
  readTextPreview: (path: string, maxBytes = 131072) =>
    invoke<TextPreview>('read_text_preview', { path, maxBytes }),

  inspectZip: (path: string) => invoke<ZipEntryInfo[]>('inspect_zip', { path }),

  extractZip: (path: string) => invoke<string>('extract_zip', { path }),

  compressToZip: (paths: string[], destDir: string, zipName: string) =>
    invoke<string>('compress_to_zip', { paths, destDir, zipName }),

  getFolderSummary: (path: string) => invoke<FolderSummary>('get_folder_summary', { path }),

  getFileIcons: (requests: IconRequest[]) =>
    invoke<Record<string, string>>('get_file_icons', { requests }),

  inspectOfficeDocument: (path: string) =>
    invoke<OfficePreview>('inspect_office_document', { path }),

  inspectExecutable: (path: string) =>
    invoke<ExecutableInfo>('inspect_executable', { path }),

  getConverterCapabilities: () =>
    invoke<ConverterCapabilities>('get_converter_capabilities'),

  convertDocuments: (
    paths: string[],
    targetFormat: string,
    outputSubfolder: string | null,
    overwrite: boolean
  ) =>
    invoke<ConvertBatchResult>('convert_documents', {
      paths,
      targetFormat,
      outputSubfolder,
      overwrite,
    }),
};
