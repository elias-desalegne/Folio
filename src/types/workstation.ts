export interface TextPreview {
  content: string;
  truncated: boolean;
  totalSize: number;
  lineCount: number;
}

export interface ZipEntryInfo {
  name: string;
  size: number;
  compressedSize: number;
  isDir: boolean;
}

export interface FolderSummary {
  fileCount: number;
  dirCount: number;
  immediateSize: number;
  sampleItems: string[];
}

export interface ConverterCapabilities {
  wordCom: boolean;
  excelCom: boolean;
  powerpointCom: boolean;
  libreoffice: boolean;
  edge: boolean;
}

export interface ConvertItemResult {
  sourcePath: string;
  outputPath?: string | null;
  error?: string | null;
}

export interface ConvertBatchResult {
  succeeded: ConvertItemResult[];
  failed: ConvertItemResult[];
  engineUsed: string;
}

export interface ConvertProgressEvent {
  current: number;
  total: number;
  fileName: string;
  status: 'converting' | 'done' | 'error';
  error?: string | null;
}

export interface IconRequest {
  path: string;
  extension: string;
  isDir: boolean;
}

export interface OfficeParagraph {
  text: string;
  heading: boolean;
}

export interface OfficeSheet {
  name: string;
  rows: string[][];
  truncated: boolean;
}

export interface OfficeSlide {
  number: number;
  lines: string[];
}

export interface OfficePreview {
  kind: 'document' | 'spreadsheet' | 'presentation';
  title?: string | null;
  paragraphs: OfficeParagraph[];
  sheets: OfficeSheet[];
  slides: OfficeSlide[];
}

export interface ExecutableInfo {
  architecture: string;
  subsystem: string;
  fileDescription?: string | null;
  productName?: string | null;
  companyName?: string | null;
  fileVersion?: string | null;
  copyright?: string | null;
  shortcutTarget?: string | null;
}
