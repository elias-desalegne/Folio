export type FileCategory =
  | 'folder'
  | 'image'
  | 'video'
  | 'audio'
  | 'document'
  | 'archive'
  | 'installer'
  | 'code'
  | 'other';

export interface FileEntry {
  name: string;
  path: string;
  isDir: boolean;
  isHidden: boolean;
  isSymlink: boolean;
  size: number;
  modifiedMs: number;
  createdMs: number;
  extension: string;
  category: FileCategory;
}

export interface DriveInfo {
  name: string;
  mountPoint: string;
  totalSpace: number;
  availableSpace: number;
  isRemovable: boolean;
}

export interface QuickAccessItem {
  name: string;
  path: string;
  icon: string;
}

export interface BatchMoveItem {
  from: string;
  to: string;
}

export interface RecycleBinItem {
  id: string;
  name: string;
  originalPath: string;
  originalParent: string;
  deletedMs: number;
  size: number;
  isDir: boolean;
  extension: string;
  category: FileCategory;
}

export type ViewMode = 'details' | 'compact' | 'medium' | 'large' | 'xlarge';
export type SortField = 'name' | 'modified' | 'size' | 'type';
export type SortDir = 'asc' | 'desc';
export type GroupBy = 'none' | 'date' | 'type';
export type NavDirection = 'in' | 'out' | 'jump';

export interface TabState {
  id: string;
  path: string;
  history: string[];
  historyIndex: number;
  navDirection: NavDirection;
  navVersion: number;
  filter: string;
  categoryFilter: FileCategory | 'all';
  recursiveSearch: boolean;
  viewMode: ViewMode;
  sortField: SortField;
  sortDir: SortDir;
  groupBy: GroupBy;
}

export interface ClipboardState {
  mode: 'copy' | 'cut';
  paths: string[];
}

export interface ContextMenuState {
  x: number;
  y: number;
  entry: FileEntry | null;
  paneId: 'primary' | 'secondary';
}
