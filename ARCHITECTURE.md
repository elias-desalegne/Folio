# Folio Architecture

Folio is a **Unified Windows 11 Desktop Super-App & Cross-Device Hub** designed around a strict **UX Surface Separation** principle: the File Manager window stays 100% focused on fast, distraction-free file & device exploration, while system-wide notifications and live popups operate as independent, non-minimizable OS shell surfaces.

---

## 1. Product Pillars & UX Surfaces

| Surface | Entrypoint | Purpose & UX Behavior |
| :--- | :--- | :--- |
| **Folio Files (Main Window)** | `index.html` → `App.tsx` | Pure multi-tab, split-pane Windows 11 Explorer (`C:\`, `velo://home`, `velo://gallery`, `velo://recycle-bin`) plus seamless `phone://` filesystem mounts (`phone://home`, `phone://photos`, `phone://downloads`, `phone://storage`) and right-click `"Send to Phone"` / `"Convert..."`. No notification bell or notification clutter in the File Manager chrome. |
| **OS Notification Center Drawer** | `index.html?overlay=notif` → `NotifOverlayApp.tsx` | **Full-Height Right-Edge Glass Drawer** triggered globally via `Ctrl+Shift+N` or the System Tray menu. Non-minimizable (`WS_EX_TOOLWINDOW`, no `WS_MINIMIZEBOX`), non-draggable, auto-hides on click-outside (`Focused(false)`) or `Esc`. |
| **Live Notification Island HUD** | `index.html?overlay=toast` → `NotifToastApp.tsx` | **Top-Center Dynamic Island Pill** for incoming phone notifications. Starts compact (avatar/app badge + sender + preview + OTP chip) and expands smoothly on hover or Reply click. Non-minimizable, never steals focus. |
| **Android Companion** | `folio-android/` | Always-on foreground service (`FolioDriveService`), Zero-Trust E2EE server/tunnel, MediaStore photo index, notification mirroring listener, screenshot clipboard sync, and two-way Remote PC browser. |

---

## 2. Backend Module Map (`src-tauri/src/`)

```text
src-tauri/src/
├── main.rs                         # Binary entry
├── lib.rs                          # Tauri builder, tray icon, single-instance, command registration
├── fs/                             # File System & Virtual Views
│   ├── mod.rs                      # Module exports
│   ├── types.rs                    # FileEntry, DriveInfo, QuickAccessItem, RecycleBinItem, etc.
│   ├── operations.rs               # Directory listing, CRUD, copy/move, recursive search, folder size
│   ├── archive.rs                  # ZIP inspect, extract, compress
│   ├── recycle_bin.rs              # In-app Recycle Bin list, restore, purge, empty
│   └── watcher.rs                  # OS directory watcher with background pause/resume
├── system/                         # Windows OS Integration
│   ├── mod.rs
│   ├── shell_integration.rs        # HKCU default file manager, --background startup, native open/properties
│   ├── window_effects.rs           # DWM Acrylic, Mica, Tabbed vibrancy
│   └── power.rs                    # Windows 11 EcoQoS efficiency mode & working-set trim
├── convert.rs                      # Multi-engine bulk document converter (Office COM, LibreOffice, Edge)
├── preview.rs                      # Office XML reader, PE executable inspector, subfolder listing
├── icons.rs                        # Native 48x48 Windows Shell icon extractor & cache
└── phone/                          # Zero-Trust Cross-Device Phone Bridge & OS Overlays
    ├── mod.rs                      # PhoneEngine singleton, pairing lifecycle, core Tauri commands
    ├── types.rs                    # Pairing, Status, Notification, and Tunnel types + port constants
    ├── crypto.rs                   # Machine-bound DPAPI/AES vault, AES-256-GCM E2EE, HMAC-SHA256 signing
    ├── discovery.rs                # Local IP cache, Happy-Eyeballs TCP prober, multi-/24 UDP sweep, roaming beacons
    ├── tunnel.rs                   # Symmetric multiplexed E2EE TCP tunnel (keep-alive, wake/ping/req/res frames)
    ├── pc_server.rs                # Bidirectional Phone -> PC server (48212), pairing callback (48211), /api/v1/pc/* RPC
    ├── remote_fs.rs                # phone:// VFS operations, MediaStore delta sync, SSD cache
    ├── media_proxy.rs              # Loopback HTTP proxy (127.0.0.1) serving thumbnails & files to WebView2
    ├── notifications.rs            # WinRT silent Action Center sync, folio:// protocol handler, clipboard, notif commands
    ├── overlay_windows.rs          # Right-edge drawer & Top-center Dynamic Island window lifecycle + Ctrl+Shift+N hotkey
    └── tests.rs                    # Unit & integration tests
```

---

## 3. Frontend Module Map (`src/`)

```text
src/
├── main.tsx                        # Multi-window router (Main vs ?overlay=notif vs ?overlay=toast)
├── App.tsx                         # Main File Manager workspace shell
├── types/                          # Domain-split TypeScript interfaces
│   ├── index.ts
│   ├── explorer.ts
│   ├── workstation.ts
│   ├── phone.ts
│   └── settings.ts
├── api/                            # Domain-split Tauri IPC clients
│   ├── index.ts
│   ├── explorerApi.ts
│   ├── workstationApi.ts
│   └── phoneApi.ts
├── hooks/                          # Domain state & controller hooks
│   ├── useWorkspaceSettings.ts     # Pinned/recent paths, tags, folder prefs, theme, touch mode
│   ├── usePhoneBridge.ts           # PhoneStatus events/polling, pairing modal, transfer/clipboard events
│   ├── useFileOperations.ts        # File/folder CRUD, rename/batch rename, ZIP, undo stack, tidy & convert
│   └── useGlobalShortcuts.ts       # QuickLook, tab/pane/explorer hotkeys, type-ahead jump & mouse buttons
├── components/                     # UI components (Explorer, Workstation, Phone, Notification HUDs)
├── utils/                          # Formatting & icon cache helpers
└── styles/                         # Modular CSS imported via app.css
    ├── app.css                     # Master cascade import
    ├── tokens.css                  # Design tokens, reset, scrollbars, keyframes
    ├── shell.css                   # App shell, TitleBar, Toolbar, CommandBar, Sidebar, StatusBar, Settings
    ├── explorer.css                # FilePane, Details/Grid views, SpecialViews, Recycle Bin, Multi-select bar
    ├── workstation.css             # QuickLook viewers, PreviewPane, Convert, Tidy & BatchRename modals
    ├── classic-theme.css           # Classic Windows 11 File Explorer overrides
    ├── phone.css                   # PhoneHomeView, PhonePhotosView, Pairing Modal, Transfer toast
    └── notifications.css           # Right-Edge Glass Drawer, Top-Center Dynamic Island HUD, Cards
```

---

## 4. Network Ports & E2EE Protocol

| Port | Protocol | Direction | Purpose |
| :--- | :--- | :--- | :--- |
| **48210** | TCP (HTTP + Framed E2EE Tunnel) | PC → Phone | Primary Phone Drive API, MediaStore sync, `/api/v1/bridge/tunnel` |
| **48211** | TCP (HTTP) | Phone → PC | QR / 1-tap pairing completion callback (`/api/v1/pair/complete`) |
| **48212** | TCP (HTTP + Framed E2EE Tunnel) | Phone → PC | Bidirectional PC browsing, upload, clipboard, notification push (`/api/v1/pc/*`) |
| **48213** | UDP | Phone → PC | Authenticated roaming `BEACON` & pairing offer listener (`FOLIO_PAIR_FIND`) |
| **48214** | UDP | PC → Phone | Active LAN & multi-`/24` campus Wi-Fi `DISCOVER` / `FOLIO_HELLO` sweep |

All payloads across the bridge are encrypted with **AES-256-GCM** (`[12-byte IV][ciphertext + 16-byte GCM tag]`) and authenticated using **HMAC-SHA256** (`FOLIO-V1` canonical signatures with timestamp & nonce replay protection).

---

## 5. Android Companion Map (`folio-android/app/src/main/java/com/folio/companion/`)

```text
com/folio/companion/
├── MainActivity.kt                     # Activity lifecycle, permission launchers, Onboarding, Home & My PC browser tabs
├── M3Theme.kt                          # Material 3 color palette & reusable card/row/switch/pill builders
├── FolioDriveService.kt                # Always-on foreground service, E2EE tunnel, UDP roaming & HTTP socket server
├── PhoneStorageHandlers.kt             # /api/v1/status, /media/*, /fs/*, /notifications/* & /app/update handlers
├── ScreenshotSyncObserver.kt           # MediaStore ContentObserver pushing new screenshots to PC clipboard
├── FolioSecurity.kt                    # AES-256-GCM, HMAC-SHA256, nonce replay protection & Keystore PairingRecord
├── FolioNotificationListenerService.kt # Android notification mirroring & remote reply/action dispatcher
└── BootReceiver.kt / ClipboardPushActivity.kt / ClipboardTileService.kt / FolioTileService.kt
```

