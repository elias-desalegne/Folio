export type FileTagColor = 'red' | 'orange' | 'yellow' | 'green' | 'blue' | 'purple';

export type UiStyle = 'folio' | 'classic-explorer';
export type TouchMode = 'auto' | 'on' | 'off';
export type WindowEffect = 'glass' | 'acrylic' | 'mica' | 'tabbed' | 'solid';

export interface UserSettings {
  uiStyle: UiStyle;
  touchMode: TouchMode;
  glassOpacity: number; // 0.00 to 0.72
  showExtensions: boolean;
  doubleClickEmptyGoesBack: boolean;
  showHoverActions: boolean;
}
