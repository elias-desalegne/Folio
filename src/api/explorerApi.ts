import { invoke } from '@tauri-apps/api/core';
import type {
  BatchMoveItem,
  DriveInfo,
  FileEntry,
  QuickAccessItem,
  RecycleBinItem,
  WindowEffect,
} from '../types';

export const explorerApi = {
  listDirectory: (path: string, showHidden: boolean) =>
    invoke<FileEntry[]>('list_directory', { path, showHidden }),

  getDrives: () => invoke<DriveInfo[]>('get_drives'),

  getQuickAccess: () => invoke<QuickAccessItem[]>('get_quick_access'),

  getStartupPath: () => invoke<string | null>('get_startup_path'),

  isDefaultFileManager: () => invoke<boolean>('is_default_file_manager'),

  setDefaultFileManager: (enable: boolean) =>
    invoke<boolean>('set_default_file_manager', { enable }),

  isStartupBackgroundEnabled: () => invoke<boolean>('is_startup_background_enabled'),

  setStartupBackgroundEnabled: (enable: boolean) =>
    invoke<boolean>('set_startup_background_enabled', { enable }),

  searchRecursive: (root: string, query: string, maxResults = 300) =>
    invoke<FileEntry[]>('search_recursive', { root, query, maxResults }),

  openFile: (path: string) => invoke<void>('open_file', { path }),

  openWithDialog: (path: string) => invoke<void>('open_with_dialog', { path }),

  revealInExplorer: (path: string) => invoke<void>('reveal_in_explorer', { path }),

  openInTerminal: (path: string) => invoke<void>('open_in_terminal', { path }),

  createFolder: (parent: string, name: string) =>
    invoke<string>('create_folder', { parent, name }),

  createFile: (parent: string, name: string) =>
    invoke<string>('create_file', { parent, name }),

  renameEntry: (oldPath: string, newName: string) =>
    invoke<string>('rename_entry', { oldPath, newName }),

  deleteEntries: (paths: string[], permanent: boolean) =>
    invoke<void>('delete_entries', { paths, permanent }),

  copyEntries: (sources: string[], destDir: string) =>
    invoke<string[]>('copy_entries', { sources, destDir }),

  moveEntries: (sources: string[], destDir: string) =>
    invoke<string[]>('move_entries', { sources, destDir }),

  batchMove: (moves: BatchMoveItem[]) => invoke<BatchMoveItem[]>('batch_move', { moves }),

  watchDirectory: (path: string) => invoke<void>('watch_directory', { path }),

  openSpecialFolder: (target: 'recycle-bin' | 'network') =>
    invoke<void>('open_special_folder', { target }),

  showNativeProperties: (path: string) => invoke<void>('show_native_properties', { path }),

  listGalleryImages: (maxResults = 400) =>
    invoke<FileEntry[]>('list_gallery_images', { maxResults }),

  calculateFolderSize: (path: string) =>
    invoke<number>('calculate_folder_size', { path }),

  setWindowEffect: (effect: WindowEffect) => invoke<void>('set_window_effect', { effect }),

  listSubfolders: (path: string) => invoke<string[]>('list_subfolders', { path }),

  listRecycleBin: () => invoke<RecycleBinItem[]>('list_recycle_bin'),

  restoreRecycleBinItems: (ids: string[]) =>
    invoke<number>('restore_recycle_bin_items', { ids }),

  purgeRecycleBinItems: (ids: string[]) =>
    invoke<number>('purge_recycle_bin_items', { ids }),

  emptyRecycleBin: () => invoke<number>('empty_recycle_bin'),
};
