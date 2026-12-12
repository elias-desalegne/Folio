package com.folio.companion

import android.Manifest
import android.annotation.SuppressLint
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.content.res.ColorStateList
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.media.MediaScannerConnection
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Environment
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.os.StatFs
import android.provider.OpenableColumns
import android.provider.Settings
import android.text.InputFilter
import android.text.InputType
import android.text.TextUtils
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.webkit.MimeTypeMap
import android.widget.Button
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.ProgressBar
import android.widget.ScrollView
import android.widget.TextView
import android.widget.Toast
import androidx.activity.OnBackPressedCallback
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AlertDialog
import androidx.appcompat.app.AppCompatActivity
import androidx.appcompat.widget.SwitchCompat
import androidx.core.app.ActivityCompat
import androidx.core.content.FileProvider
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.net.HttpURLConnection
import java.net.URL
import java.net.URLEncoder
import java.security.MessageDigest
import java.text.DecimalFormat
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.concurrent.thread

/**
 * Folio Companion 2.0 — Polished Material 3 Android experience with instant live tunnel status,
 * 1-tap auto-discovered PC pairing, M3 switch controls, and full two-way PC file browsing.
 */
class MainActivity : AppCompatActivity() {

    private enum class Tab { HOME, PC }

    private data class PcEntry(
        val name: String,
        val path: String,
        val isDir: Boolean,
        val size: Long,
        val modifiedMs: Long
    )

    private lateinit var rootContainer: LinearLayout
    private lateinit var contentHost: FrameLayout
    private lateinit var navBar: LinearLayout
    private lateinit var navHomeBtn: LinearLayout
    private lateinit var navPcBtn: LinearLayout

    private var statusBadgeView: TextView? = null
    private var heroSubStatusView: TextView? = null

    private var activeTab = Tab.HOME
    private var currentPcPath: String? = null
    private val pcHistory = ArrayList<String?>()
    private var pcEntries: List<PcEntry> = emptyList()
    private var pcLoading = false
    private var pcError: String? = null
    private var pendingUploadDestPcPath: String? = null

    private var discoveredOffers: List<FolioSecurity.DiscoveredPcOffer> = emptyList()
    private var scanningOffers = false

    private val uiHandler = Handler(Looper.getMainLooper())
    private var lastPairedFingerprint: String? = null

    private val pickFileLauncher =
        registerForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { uris ->
            val dest = pendingUploadDestPcPath
            pendingUploadDestPcPath = null
            if (uris.isNotEmpty()) {
                pushUrisToPc(uris, dest)
            }
        }

    private val liveStatusListener: () -> Unit = {
        val currentFp = FolioSecurity.loadPairing(this)?.keyFingerprint
        if (currentFp != lastPairedFingerprint) {
            lastPairedFingerprint = currentFp
            renderCurrentScreen()
        } else {
            refreshLiveStatusViews()
        }
    }

    private val pairPollRunnable = object : Runnable {
        override fun run() {
            val current = FolioSecurity.loadPairing(this@MainActivity)?.keyFingerprint
            if (current != lastPairedFingerprint) {
                lastPairedFingerprint = current
                renderCurrentScreen()
            } else {
                refreshLiveStatusViews()
            }
            uiHandler.postDelayed(this, 2500)
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        window.statusBarColor = M3.bg
        window.navigationBarColor = M3.navBar

        rootContainer = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(M3.bg)
            layoutParams = ViewGroup.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT
            )
        }

        contentHost = FrameLayout(this).apply {
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                0,
                1f
            )
        }
        rootContainer.addView(contentHost)

        navBar = buildBottomNavBar()
        rootContainer.addView(navBar)

        setContentView(rootContainer)

        onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() {
                val pairing = FolioSecurity.loadPairing(this@MainActivity)
                if (pairing != null && activeTab == Tab.PC) {
                    if (pcHistory.isNotEmpty()) {
                        val prev = pcHistory.removeAt(pcHistory.size - 1)
                        loadPcDirectory(pairing, prev, pushHistory = false)
                        return
                    }
                    activeTab = Tab.HOME
                    renderCurrentScreen()
                    return
                }
                isEnabled = false
                onBackPressedDispatcher.onBackPressed()
                isEnabled = true
            }
        })

        requestRuntimeMediaPermissions()
        startCompanionService()
        lastPairedFingerprint = FolioSecurity.loadPairing(this)?.keyFingerprint
        renderCurrentScreen()
        if (lastPairedFingerprint == null) {
            scanForNearbyPcs()
        }
        handleIncomingShareIntent(intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        handleIncomingShareIntent(intent)
    }

    override fun onResume() {
        super.onResume()
        FolioDriveService.addStatusListener(liveStatusListener)
        if (FolioSecurity.loadPairing(this) != null) {
            FolioDriveService.requestImmediateReconnect()
        }
        uiHandler.post(pairPollRunnable)
        renderCurrentScreen()
    }

    override fun onPause() {
        super.onPause()
        FolioDriveService.removeStatusListener(liveStatusListener)
        uiHandler.removeCallbacks(pairPollRunnable)
    }

    private fun startCompanionService(reconnectNow: Boolean = false) {
        val svc = Intent(this, FolioDriveService::class.java).apply {
            if (reconnectNow) action = FolioDriveService.ACTION_RECONNECT_NOW
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            startForegroundService(svc)
        } else {
            startService(svc)
        }
    }

    private fun handleIncomingShareIntent(incoming: Intent?) {
        if (incoming == null) return
        val action = incoming.action ?: return
        if (action == Intent.ACTION_PROCESS_TEXT) {
            val text = incoming.getCharSequenceExtra(Intent.EXTRA_PROCESS_TEXT)?.toString()
            if (!text.isNullOrBlank()) {
                pushTextToPcClipboard(text, isSelectionAction = true)
            }
        } else if (action == Intent.ACTION_SEND) {
            @Suppress("DEPRECATION")
            val uri = incoming.getParcelableExtra<Uri>(Intent.EXTRA_STREAM)
            if (uri != null) {
                pushUrisToPc(listOf(uri), null)
            } else {
                val text = incoming.getStringExtra(Intent.EXTRA_TEXT)
                if (!text.isNullOrBlank()) {
                    pushTextToPcClipboard(text, isSelectionAction = false)
                }
            }
        } else if (action == Intent.ACTION_SEND_MULTIPLE) {
            @Suppress("DEPRECATION")
            val uris = incoming.getParcelableArrayListExtra<Uri>(Intent.EXTRA_STREAM)
            if (!uris.isNullOrEmpty()) {
                pushUrisToPc(uris, null)
            }
        }
    }

    private fun renderCurrentScreen() {
        statusBadgeView = null
        heroSubStatusView = null
        val pairing = FolioSecurity.loadPairing(this)
        if (pairing == null) {
            navBar.visibility = View.GONE
            renderOnboardingScreen()
        } else {
            navBar.visibility = View.VISIBLE
            updateNavSelection()
            if (activeTab == Tab.HOME) {
                renderConnectedHomeScreen(pairing)
            } else {
                renderPcBrowserScreen(pairing)
            }
        }
    }

    @SuppressLint("SetTextI18n")
    private fun refreshLiveStatusViews() {
        val badge = statusBadgeView
        val sub = heroSubStatusView
        val svcRunning = FolioDriveService.isRunning.get()
        val pcConn = FolioDriveService.isPcConnected.get()
        val transport = FolioDriveService.activeTransport.get()
        val pcIp = FolioDriveService.activePcIp.get()

        if (badge != null) {
            when {
                !svcRunning -> {
                    badge.text = "Paused"
                    badge.setTextColor(M3.textSecondary)
                    badge.background = GradientDrawable().apply {
                        setColor(M3.surfaceHigh)
                        cornerRadius = dpF(99f)
                    }
                }
                pcConn && transport == "Tailscale" -> {
                    badge.text = "● Connected · Tailscale"
                    badge.setTextColor(M3.indigoFg)
                    badge.background = GradientDrawable().apply {
                        setColor(M3.indigoBg)
                        cornerRadius = dpF(99f)
                    }
                }
                pcConn -> {
                    badge.text = "● Connected · Wi-Fi"
                    badge.setTextColor(M3.greenFg)
                    badge.background = GradientDrawable().apply {
                        setColor(M3.greenBg)
                        cornerRadius = dpF(99f)
                    }
                }
                else -> {
                    badge.text = "↻ Reconnecting…"
                    badge.setTextColor(M3.amberFg)
                    badge.background = GradientDrawable().apply {
                        setColor(M3.amberBg)
                        cornerRadius = dpF(99f)
                    }
                }
            }
        }

        if (sub != null) {
            sub.text = when {
                !svcRunning -> "Background link paused — tap Resume below"
                pcConn && !pcIp.isNullOrEmpty() -> "Live encrypted link via $transport ($pcIp)"
                pcConn -> "Live encrypted link active"
                else -> "Waiting for PC on Wi-Fi or Tailscale — tap pill above to retry"
            }
        }
    }

    // =========================================================================
    // 1. Polished Onboarding / Auto-Discovery Pairing Screen
    // =========================================================================
    private fun scanForNearbyPcs() {
        if (scanningOffers) return
        scanningOffers = true
        if (FolioSecurity.loadPairing(this) == null) renderCurrentScreen()
        thread {
            val found = FolioSecurity.discoverPendingPcOffers()
            runOnUiThread {
                discoveredOffers = found
                scanningOffers = false
                if (FolioSecurity.loadPairing(this) == null) {
                    renderCurrentScreen()
                }
            }
        }
    }

    @SuppressLint("SetTextI18n")
    private fun renderOnboardingScreen() {
        contentHost.removeAllViews()
        val scroll = ScrollView(this).apply {
            layoutParams = FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT
            )
        }
        val col = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(20), dp(28), dp(20), dp(28))
        }
        scroll.addView(col)

        col.addView(TextView(this).apply {
            text = "FOLIO"
            setTextColor(M3.primary)
            textSize = 12f
            letterSpacing = 0.08f
            typeface = Typeface.create("sans-serif-medium", Typeface.BOLD)
        })

        col.addView(TextView(this).apply {
            text = "Connect to your PC"
            setTextColor(M3.textPrimary)
            textSize = 26f
            typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
            setPadding(0, dp(6), 0, dp(6))
        })

        col.addView(TextView(this).apply {
            text = "Browse photos, send files both ways, and mirror notifications natively on Windows."
            setTextColor(M3.textSecondary)
            textSize = 14f
            setLineSpacing(dpF(3f), 1f)
            setPadding(0, 0, 0, dp(20))
        })

        // Nearby Discovered PCs Card (1-tap PIN pairing!)
        val nearbyCard = makeSurfaceCard()
        val nearbyHdr = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(0, 0, 0, dp(10))
        }
        nearbyHdr.addView(TextView(this).apply {
            text = "Nearby computers"
            setTextColor(M3.textPrimary)
            textSize = 15f
            typeface = Typeface.create("sans-serif-medium", Typeface.BOLD)
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
        })
        nearbyHdr.addView(TextView(this).apply {
            text = if (scanningOffers) "Scanning…" else "Scan again"
            setTextColor(M3.primary)
            textSize = 13f
            typeface = Typeface.create("sans-serif-medium", Typeface.BOLD)
            setPadding(dp(8), dp(4), dp(4), dp(4))
            setOnClickListener { scanForNearbyPcs() }
        })
        nearbyCard.addView(nearbyHdr)

        if (discoveredOffers.isEmpty()) {
            nearbyCard.addView(TextView(this).apply {
                text = if (scanningOffers) {
                    "Looking for Folio open in Pairing mode on your Wi-Fi…"
                } else {
                    "Open Folio on your PC and click 'Pair Phone' — it will appear here automatically."
                }
                setTextColor(M3.textSecondary)
                textSize = 13f
                setLineSpacing(dpF(2f), 1f)
            })
        } else {
            for (offer in discoveredOffers) {
                val offerBox = LinearLayout(this).apply {
                    orientation = LinearLayout.VERTICAL
                    background = GradientDrawable().apply {
                        setColor(M3.surfaceHigh)
                        cornerRadius = dpF(16f)
                        setStroke(dp(1), M3.outline)
                    }
                    setPadding(dp(14), dp(12), dp(14), dp(12))
                    val lp = LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT,
                        ViewGroup.LayoutParams.WRAP_CONTENT
                    )
                    lp.topMargin = dp(8)
                    layoutParams = lp
                }
                offerBox.addView(TextView(this).apply {
                    text = offer.laptopName
                    setTextColor(M3.textPrimary)
                    textSize = 16f
                    typeface = Typeface.create("sans-serif-medium", Typeface.BOLD)
                })
                offerBox.addView(TextView(this).apply {
                    text = offer.lanIps.firstOrNull() ?: offer.tailscaleIp ?: "Ready on Wi-Fi"
                    setTextColor(M3.textMuted)
                    textSize = 12f
                    setPadding(0, dp(2), 0, dp(10))
                })

                val pinRow = LinearLayout(this).apply {
                    orientation = LinearLayout.HORIZONTAL
                    gravity = Gravity.CENTER_VERTICAL
                }
                val pinInput = EditText(this).apply {
                    hint = "6-digit PC PIN"
                    setHintTextColor(M3.textMuted)
                    setTextColor(M3.textPrimary)
                    textSize = 15f
                    inputType = InputType.TYPE_CLASS_NUMBER
                    filters = arrayOf(InputFilter.LengthFilter(6))
                    background = GradientDrawable().apply {
                        setColor(M3.bg)
                        cornerRadius = dpF(12f)
                        setStroke(dp(1), M3.outline)
                    }
                    setPadding(dp(14), dp(10), dp(14), dp(10))
                    layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f).apply {
                        rightMargin = dp(10)
                    }
                }
                val connectBtn = Button(this).apply {
                    text = "Pair"
                    isAllCaps = false
                    setTextColor(M3.onPrimary)
                    textSize = 14f
                    typeface = Typeface.create("sans-serif-medium", Typeface.BOLD)
                    background = GradientDrawable().apply {
                        setColor(M3.primary)
                        cornerRadius = dpF(12f)
                    }
                    setPadding(dp(20), dp(10), dp(20), dp(10))
                    setOnClickListener {
                        val enteredPin = pinInput.text.toString().trim()
                        if (enteredPin.length != 6) {
                            Toast.makeText(this@MainActivity, "Enter the 6-digit PIN shown on ${offer.laptopName}", Toast.LENGTH_SHORT).show()
                        } else {
                            completeDiscoveredOfferPairing(offer, enteredPin)
                        }
                    }
                }
                pinRow.addView(pinInput)
                pinRow.addView(connectBtn)
                offerBox.addView(pinRow)
                nearbyCard.addView(offerBox)
            }
        }
        col.addView(nearbyCard)

        // This Phone Card (for pairing initiated from PC)
        val (lanIp, tsIp) = FolioSecurity.discoverPhoneIps()
        val pin = FolioSecurity.getOrCreatePinCode(this)
        val infoCard = makeSurfaceCard()
        addCardTitle(infoCard, "Or pair from your PC")
        infoCard.addView(TextView(this).apply {
            text = "In Folio on your PC, select this phone or enter the details below:"
            setTextColor(M3.textSecondary)
            textSize = 13f
            setPadding(0, 0, 0, dp(8))
        })
        addInfoRow(infoCard, "Phone Wi-Fi IP", if (lanIp.isNotEmpty()) lanIp else "Connect to Wi-Fi") {
            if (lanIp.isNotEmpty()) copyLocalText("Wi-Fi IP", lanIp)
        }
        if (!tsIp.isNullOrEmpty()) {
            addInfoRow(infoCard, "Tailscale IP", tsIp) {
                copyLocalText("Tailscale IP", tsIp)
            }
        }
        addInfoRow(infoCard, "6-Digit PIN", pin, highlight = true) {
            copyLocalText("Pairing PIN", pin)
        }
        infoCard.addView(makePillButton("Paste Pairing Ticket", M3.tonal, M3.onTonal) {
            showPasteTicketDialog()
        })
        col.addView(infoCard)

        // Setup Permissions Card
        val hasAllFiles = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            Environment.isExternalStorageManager()
        } else true
        val pm = getSystemService(PowerManager::class.java)
        val batteryOk = pm.isIgnoringBatteryOptimizations(packageName)

        val permCard = makeSurfaceCard()
        addCardTitle(permCard, "Permissions")
        permCard.addView(
            makePillButton(
                if (hasAllFiles) "✓ Storage access granted" else "Grant storage access",
                if (hasAllFiles) M3.greenBg else M3.primary,
                if (hasAllFiles) M3.greenFg else M3.onPrimary
            ) { requestStoragePermission() }
        )
        permCard.addView(
            makePillButton(
                if (batteryOk) "✓ Unrestricted background sync" else "Allow unrestricted background sync",
                if (batteryOk) M3.greenBg else M3.tonal,
                if (batteryOk) M3.greenFg else M3.onTonal
            ) { requestBatteryExemption() }
        )
        col.addView(permCard)

        contentHost.addView(scroll)
    }

    private fun showPasteTicketDialog() {
        val cm = getSystemService(ClipboardManager::class.java)
        val clip = cm?.primaryClip?.getItemAt(0)?.coerceToText(this)?.toString()?.trim() ?: ""
        val input = EditText(this).apply {
            hint = "Paste Pairing Ticket JSON"
            setText(if (clip.startsWith("{")) clip else "")
            setPadding(dp(18), dp(14), dp(18), dp(14))
        }
        AlertDialog.Builder(this)
            .setTitle("Paste Pairing Ticket")
            .setView(input)
            .setPositiveButton("Connect") { _, _ ->
                completeTicketPairing(input.text.toString().trim())
            }
            .setNegativeButton("Cancel", null)
            .show()
    }

    // =========================================================================
    // 2. Polished Connected Home Screen
    // =========================================================================
    @SuppressLint("SetTextI18n")
    private fun renderConnectedHomeScreen(pairing: FolioSecurity.PairingRecord) {
        contentHost.removeAllViews()
        val scroll = ScrollView(this).apply {
            layoutParams = FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT
            )
        }
        val col = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(18), dp(22), dp(18), dp(24))
        }
        scroll.addView(col)

        // Top App Bar
        val headerRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(2), 0, dp(2), dp(18))
        }
        val titleCol = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
        }
        titleCol.addView(TextView(this).apply {
            text = "Folio"
            setTextColor(M3.textPrimary)
            textSize = 23f
            typeface = Typeface.create("sans-serif-medium", Typeface.BOLD)
        })
        titleCol.addView(TextView(this).apply {
            text = FolioSecurity.deviceModelName()
            setTextColor(M3.textMuted)
            textSize = 12.5f
        })
        headerRow.addView(titleCol)

        val badge = TextView(this).apply {
            textSize = 12f
            typeface = Typeface.create("sans-serif-medium", Typeface.BOLD)
            setPadding(dp(14), dp(7), dp(14), dp(7))
            setOnClickListener {
                if (!FolioDriveService.isRunning.get()) {
                    startCompanionService(reconnectNow = true)
                    Toast.makeText(this@MainActivity, "Resuming Folio link…", Toast.LENGTH_SHORT).show()
                } else {
                    FolioDriveService.forceReconnectNow()
                    Toast.makeText(this@MainActivity, "Reconnecting to ${pairing.laptopName}…", Toast.LENGTH_SHORT).show()
                }
                uiHandler.postDelayed({ refreshLiveStatusViews() }, 250)
            }
        }
        statusBadgeView = badge
        headerRow.addView(badge)
        col.addView(headerRow)

        // Paired Computer Hero Card
        val hero = makeSurfaceCard()
        hero.addView(TextView(this).apply {
            text = "PAIRED COMPUTER"
            setTextColor(M3.textMuted)
            textSize = 11f
            letterSpacing = 0.06f
            typeface = Typeface.create("sans-serif-medium", Typeface.BOLD)
        })
        hero.addView(TextView(this).apply {
            text = pairing.laptopName
            setTextColor(M3.textPrimary)
            textSize = 21f
            typeface = Typeface.create("sans-serif-medium", Typeface.BOLD)
            setPadding(0, dp(4), 0, dp(3))
        })
        val subStatus = TextView(this).apply {
            textSize = 12.5f
            setTextColor(M3.textSecondary)
            setPadding(0, 0, 0, dp(16))
        }
        heroSubStatusView = subStatus
        hero.addView(subStatus)

        hero.addView(makePillButton("Send photos or files to PC", M3.primary, M3.onPrimary, topMarginDp = 0) {
            pendingUploadDestPcPath = null
            pickFileLauncher.launch(arrayOf("*/*"))
        })

        val quickRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            val lp = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            )
            lp.topMargin = dp(10)
            layoutParams = lp
        }
        quickRow.addView(Button(this).apply {
            text = "Send clipboard"
            isAllCaps = false
            setTextColor(M3.onTonal)
            textSize = 13.5f
            typeface = Typeface.create("sans-serif-medium", Typeface.BOLD)
            background = GradientDrawable().apply {
                setColor(M3.tonal)
                cornerRadius = dpF(14f)
            }
            setPadding(dp(12), dp(12), dp(12), dp(12))
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f).apply {
                rightMargin = dp(6)
            }
            setOnClickListener { pushCurrentPhoneClipboardToPc() }
        })
        quickRow.addView(Button(this).apply {
            text = "Browse PC files"
            isAllCaps = false
            setTextColor(M3.onTonal)
            textSize = 13.5f
            typeface = Typeface.create("sans-serif-medium", Typeface.BOLD)
            background = GradientDrawable().apply {
                setColor(M3.tonal)
                cornerRadius = dpF(14f)
            }
            setPadding(dp(12), dp(12), dp(12), dp(12))
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f).apply {
                leftMargin = dp(6)
            }
            setOnClickListener {
                activeTab = Tab.PC
                renderCurrentScreen()
            }
        })
        hero.addView(quickRow)
        col.addView(hero)

        refreshLiveStatusViews()

        // Battery optimization banner ONLY if still restricted
        val pm = getSystemService(PowerManager::class.java)
        if (!pm.isIgnoringBatteryOptimizations(packageName)) {
            val warnCard = makeSurfaceCard()
            addCardTitle(warnCard, "Keep connection instant in background")
            warnCard.addView(TextView(this).apply {
                text = "Allow unrestricted battery usage so Android Doze never pauses your link to ${pairing.laptopName}."
                setTextColor(M3.textSecondary)
                textSize = 13f
                setPadding(0, 0, 0, dp(8))
            })
            warnCard.addView(makePillButton("Allow unrestricted background", M3.primary, M3.onPrimary) {
                requestBatteryExemption()
            })
            col.addView(warnCard)
        }

        // Clean Material 3 Switch Card for Features
        val syncCard = makeSurfaceCard()
        addCardTitle(syncCard, "Features & sync")

        addSwitchRow(
            syncCard,
            title = "Auto-sync screenshots",
            subtitle = "Copy new phone screenshots straight to Windows clipboard",
            checked = FolioSecurity.isAutoScreenshotSyncEnabled(this)
        ) { enabled ->
            FolioSecurity.setAutoScreenshotSyncEnabled(this, enabled)
        }

        val notifGranted = FolioNotificationListenerService.isPermissionGranted(this)
        addSwitchRow(
            syncCard,
            title = "Windows notifications",
            subtitle = if (notifGranted) "Mirroring phone notifications to Windows" else "Tap to grant Notification Access in Settings",
            checked = notifGranted
        ) { _ ->
            try {
                startActivity(Intent("android.settings.ACTION_NOTIFICATION_LISTENER_SETTINGS"))
            } catch (_: Exception) {
                Toast.makeText(this, "Open Settings -> Notification access -> Folio", Toast.LENGTH_LONG).show()
            }
        }

        addSwitchRow(
            syncCard,
            title = "Notification clipboard button",
            subtitle = "Show 'Send Clipboard' shortcut in Folio's ongoing notification",
            checked = FolioSecurity.isNotifClipboardButtonEnabled(this),
            showDivider = true
        ) { enabled ->
            FolioSecurity.setNotifClipboardButtonEnabled(this, enabled)
            if (FolioDriveService.isRunning.get()) {
                startCompanionService()
            }
        }

        val batteryUnrestricted = pm?.isIgnoringBatteryOptimizations(packageName) == true
        addSwitchRow(
            syncCard,
            title = "Unrestricted background link",
            subtitle = if (batteryUnrestricted) "Protected from Android Doze disconnects" else "Tap to prevent Android from dropping link during sleep",
            checked = batteryUnrestricted,
            showDivider = false
        ) { _ ->
            if (!batteryUnrestricted) {
                requestBatteryExemption()
            } else {
                Toast.makeText(this, "Folio background link is already unrestricted", Toast.LENGTH_SHORT).show()
            }
        }
        col.addView(syncCard)

        // Phone Storage & Network Card
        val (lanIp, tsIp) = FolioSecurity.discoverPhoneIps()
        val stat = StatFs(Environment.getExternalStorageDirectory().path)
        val total = stat.totalBytes
        val avail = stat.availableBytes
        val used = (total - avail).coerceAtLeast(0L)
        val pct = if (total > 0) ((used * 100) / total).toInt() else 0

        val statusCard = makeSurfaceCard()
        addCardTitle(statusCard, "Device & connection")
        addInfoRow(statusCard, "Wi-Fi IP", if (lanIp.isNotEmpty()) lanIp else "Offline")
        if (!tsIp.isNullOrEmpty()) {
            addInfoRow(statusCard, "Tailscale IP", tsIp)
        }
        addInfoRow(statusCard, "Storage free", "${formatBytes(avail)} of ${formatBytes(total)}")

        val bar = ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal).apply {
            max = 100
            progress = pct
            progressTintList = ColorStateList.valueOf(M3.primary)
            progressBackgroundTintList = ColorStateList.valueOf(M3.surfaceHigh)
            val lp = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(6))
            lp.topMargin = dp(8)
            lp.bottomMargin = dp(8)
            layoutParams = lp
        }
        statusCard.addView(bar)

        val running = FolioDriveService.isRunning.get()
        statusCard.addView(
            makePillButton(
                if (running) "Pause background sync" else "Resume background sync",
                M3.tonal,
                M3.onTonal
            ) {
                val svc = Intent(this, FolioDriveService::class.java)
                if (FolioDriveService.isRunning.get()) {
                    stopService(svc)
                } else {
                    startCompanionService(reconnectNow = true)
                }
                uiHandler.postDelayed({ renderCurrentScreen() }, 250)
            }
        )
        statusCard.addView(makePillButton("Unpair ${pairing.laptopName}", M3.dangerBg, M3.dangerFg) {
            AlertDialog.Builder(this)
                .setTitle("Unpair ${pairing.laptopName}?")
                .setMessage("This removes the paired encryption key from this phone.")
                .setPositiveButton("Unpair") { _, _ ->
                    FolioSecurity.clearPairing(this)
                    FolioDriveService.forceReconnectNow()
                    lastPairedFingerprint = null
                    activeTab = Tab.HOME
                    currentPcPath = null
                    pcHistory.clear()
                    renderCurrentScreen()
                    scanForNearbyPcs()
                }
                .setNegativeButton("Cancel", null)
                .show()
        })
        col.addView(statusCard)

        contentHost.addView(scroll)
    }

    // =========================================================================
    // 3. Polished "My PC" File Browser Tab
    // =========================================================================
    @SuppressLint("SetTextI18n")
    private fun renderPcBrowserScreen(pairing: FolioSecurity.PairingRecord) {
        contentHost.removeAllViews()
        val wrapper = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT
            )
        }

        val topBar = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setBackgroundColor(M3.bg)
            setPadding(dp(16), dp(18), dp(16), dp(12))
        }

        if (pcHistory.isNotEmpty() || currentPcPath != null) {
            topBar.addView(TextView(this).apply {
                text = "‹ Back"
                setTextColor(M3.primary)
                textSize = 15f
                typeface = Typeface.create("sans-serif-medium", Typeface.BOLD)
                setPadding(dp(4), dp(6), dp(14), dp(6))
                setOnClickListener {
                    if (pcHistory.isNotEmpty()) {
                        val prev = pcHistory.removeAt(pcHistory.size - 1)
                        loadPcDirectory(pairing, prev, pushHistory = false)
                    } else {
                        loadPcDirectory(pairing, null, pushHistory = false)
                    }
                }
            })
        }

        val titleCol = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
        }
        titleCol.addView(TextView(this).apply {
            text = currentPcPath?.trimEnd('\\')?.substringAfterLast('\\')?.ifEmpty { currentPcPath }
                ?: pairing.laptopName
            setTextColor(M3.textPrimary)
            textSize = 19f
            typeface = Typeface.create("sans-serif-medium", Typeface.BOLD)
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.MIDDLE
        })
        if (currentPcPath != null) {
            titleCol.addView(TextView(this).apply {
                text = currentPcPath
                setTextColor(M3.textMuted)
                textSize = 11.5f
                maxLines = 1
                ellipsize = TextUtils.TruncateAt.START
            })
        }
        topBar.addView(titleCol)

        topBar.addView(TextView(this).apply {
            text = "Upload"
            setTextColor(M3.primary)
            textSize = 13.5f
            typeface = Typeface.create("sans-serif-medium", Typeface.BOLD)
            setPadding(dp(10), dp(6), dp(8), dp(6))
            setOnClickListener {
                pendingUploadDestPcPath = currentPcPath
                pickFileLauncher.launch(arrayOf("*/*"))
            }
        })

        topBar.addView(TextView(this).apply {
            text = "↻"
            setTextColor(M3.textSecondary)
            textSize = 17f
            typeface = Typeface.create("sans-serif-medium", Typeface.BOLD)
            setPadding(dp(8), dp(4), dp(4), dp(4))
            setOnClickListener { loadPcDirectory(pairing, currentPcPath, pushHistory = false) }
        })
        wrapper.addView(topBar)

        if (pcEntries.isEmpty() && !pcLoading && pcError == null) {
            loadPcDirectory(pairing, currentPcPath, pushHistory = false)
        }

        val scroll = ScrollView(this).apply {
            layoutParams = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f)
        }
        val listCol = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(16), dp(6), dp(16), dp(24))
        }
        scroll.addView(listCol)

        when {
            pcLoading -> {
                listCol.addView(TextView(this).apply {
                    text = "Connecting to ${pairing.laptopName}…"
                    setTextColor(M3.textSecondary)
                    textSize = 14f
                    gravity = Gravity.CENTER
                    setPadding(0, dp(72), 0, 0)
                })
            }
            pcError != null -> {
                val errCard = makeSurfaceCard()
                addCardTitle(errCard, "Couldn't reach ${pairing.laptopName}")
                errCard.addView(TextView(this).apply {
                    text = pcError
                    setTextColor(M3.textSecondary)
                    textSize = 13f
                    setPadding(0, 0, 0, dp(12))
                })
                errCard.addView(makePillButton("Reconnect & retry", M3.primary, M3.onPrimary) {
                    FolioDriveService.forceReconnectNow()
                    loadPcDirectory(pairing, currentPcPath, pushHistory = false)
                })
                listCol.addView(errCard)
            }
            pcEntries.isEmpty() -> {
                listCol.addView(TextView(this).apply {
                    text = "This folder is empty"
                    setTextColor(M3.textMuted)
                    textSize = 14f
                    gravity = Gravity.CENTER
                    setPadding(0, dp(72), 0, 0)
                })
            }
            else -> {
                val df = SimpleDateFormat("MMM d, yyyy", Locale.getDefault())
                for (item in pcEntries) {
                    val row = LinearLayout(this).apply {
                        orientation = LinearLayout.HORIZONTAL
                        gravity = Gravity.CENTER_VERTICAL
                        background = GradientDrawable().apply {
                            setColor(M3.surface)
                            cornerRadius = dpF(16f)
                        }
                        setPadding(dp(14), dp(12), dp(14), dp(12))
                        val lp = LinearLayout.LayoutParams(
                            ViewGroup.LayoutParams.MATCH_PARENT,
                            ViewGroup.LayoutParams.WRAP_CONTENT
                        )
                        lp.bottomMargin = dp(8)
                        layoutParams = lp
                        setOnClickListener {
                            if (item.isDir) {
                                loadPcDirectory(pairing, item.path, pushHistory = true)
                            } else {
                                downloadPcFileToPhone(pairing, item)
                            }
                        }
                    }

                    val ext = item.name.substringAfterLast('.', "").lowercase()
                    val badgeBg = when {
                        item.isDir -> Color.parseColor("#18324C")
                        ext in listOf("jpg", "jpeg", "png", "webp", "gif", "heic") -> Color.parseColor("#133629")
                        ext in listOf("mp4", "mkv", "mov", "webm") -> Color.parseColor("#351D38")
                        ext in listOf("pdf", "doc", "docx", "ppt", "pptx", "xls", "xlsx") -> Color.parseColor("#362517")
                        else -> M3.surfaceHigh
                    }
                    val badgeTxt = when {
                        item.isDir -> "DIR"
                        ext.isNotEmpty() -> ext.take(4).uppercase()
                        else -> "FILE"
                    }

                    row.addView(TextView(this).apply {
                        text = badgeTxt
                        setTextColor(M3.primary)
                        textSize = 10.5f
                        typeface = Typeface.create("sans-serif-medium", Typeface.BOLD)
                        gravity = Gravity.CENTER
                        background = GradientDrawable().apply {
                            setColor(badgeBg)
                            cornerRadius = dpF(10f)
                        }
                        layoutParams = LinearLayout.LayoutParams(dp(40), dp(40)).apply {
                            rightMargin = dp(12)
                        }
                    })

                    val infoCol = LinearLayout(this).apply {
                        orientation = LinearLayout.VERTICAL
                        layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
                    }
                    infoCol.addView(TextView(this).apply {
                        text = item.name
                        setTextColor(M3.textPrimary)
                        textSize = 14.5f
                        typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
                        maxLines = 1
                        ellipsize = TextUtils.TruncateAt.END
                    })
                    val datePart = if (item.modifiedMs > 0) " · ${df.format(Date(item.modifiedMs))}" else ""
                    infoCol.addView(TextView(this).apply {
                        text = when {
                            item.isDir && item.size > 0 -> "${formatBytes(item.size)} total"
                            item.isDir -> "Folder$datePart"
                            else -> "${formatBytes(item.size)}$datePart"
                        }
                        setTextColor(M3.textMuted)
                        textSize = 12f
                    })
                    row.addView(infoCol)

                    row.addView(TextView(this).apply {
                        text = if (item.isDir) "›" else "↓"
                        setTextColor(M3.textSecondary)
                        textSize = 18f
                        setPadding(dp(8), 0, dp(2), 0)
                    })

                    listCol.addView(row)
                }
            }
        }

        wrapper.addView(scroll)
        contentHost.addView(wrapper)
    }

    private fun pcSignedRequest(
        pairing: FolioSecurity.PairingRecord,
        method: String,
        pathAndQuery: String,
        plainBody: ByteArray = ByteArray(0),
        encryptBody: Boolean = false
    ): ByteArray {
        return FolioSecurity.pcSignedRequest(
            pairing,
            method,
            pathAndQuery,
            plainBody,
            encryptBody,
            ctx = this
        )
    }

    private fun loadPcDirectory(
        pairing: FolioSecurity.PairingRecord,
        path: String?,
        pushHistory: Boolean
    ) {
        if (pushHistory) pcHistory.add(currentPcPath)
        currentPcPath = path
        pcLoading = true
        pcError = null
        if (activeTab == Tab.PC) renderCurrentScreen()

        thread {
            try {
                val route = if (path == null) "/api/v1/pc/roots"
                else "/api/v1/pc/list?path=${URLEncoder.encode(path, "UTF-8")}"
                val bytes = pcSignedRequest(pairing, "GET", route)
                val arr = JSONArray(String(bytes, Charsets.UTF_8))
                val list = ArrayList<PcEntry>(arr.length())
                for (i in 0 until arr.length()) {
                    val o = arr.getJSONObject(i)
                    list.add(
                        PcEntry(
                            name = o.getString("name"),
                            path = o.getString("path"),
                            isDir = o.optBoolean("isDir", false),
                            size = o.optLong("size", 0L),
                            modifiedMs = o.optLong("modifiedMs", 0L)
                        )
                    )
                }
                list.sortWith(compareBy<PcEntry> { !it.isDir }.thenBy { it.name.lowercase() })
                runOnUiThread {
                    pcEntries = list
                    pcLoading = false
                    pcError = null
                    if (activeTab == Tab.PC) renderCurrentScreen()
                }
            } catch (e: Exception) {
                runOnUiThread {
                    pcLoading = false
                    pcError = e.message ?: "Connection failed"
                    if (activeTab == Tab.PC) renderCurrentScreen()
                }
            }
        }
    }

    private fun downloadPcFileToPhone(pairing: FolioSecurity.PairingRecord, item: PcEntry) {
        Toast.makeText(this, "Downloading ${item.name}…", Toast.LENGTH_SHORT).show()
        thread {
            try {
                val route = "/api/v1/pc/download?path=${URLEncoder.encode(item.path, "UTF-8")}"
                val bytes = pcSignedRequest(pairing, "GET", route)
                val destDir = File(
                    Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS),
                    "From Folio PC"
                )
                destDir.mkdirs()
                val outFile = File(destDir, item.name)
                outFile.writeBytes(bytes)
                MediaScannerConnection.scanFile(this, arrayOf(outFile.absolutePath), null, null)
                runOnUiThread {
                    AlertDialog.Builder(this)
                        .setTitle("Downloaded ${item.name}")
                        .setMessage("Saved to Downloads/From Folio PC")
                        .setPositiveButton("Open") { _, _ -> openDownloadedFile(outFile) }
                        .setNegativeButton("Done", null)
                        .show()
                }
            } catch (e: Exception) {
                runOnUiThread {
                    Toast.makeText(this, "Download failed: ${e.message}", Toast.LENGTH_LONG).show()
                }
            }
        }
    }

    private fun openDownloadedFile(file: File) {
        try {
            val uri = FileProvider.getUriForFile(this, "$packageName.fileprovider", file)
            val ext = file.extension.lowercase()
            val mime = MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext) ?: "*/*"
            val viewIntent = Intent(Intent.ACTION_VIEW).apply {
                setDataAndType(uri, mime)
                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            }
            startActivity(Intent.createChooser(viewIntent, "Open ${file.name}"))
        } catch (_: Exception) {
            Toast.makeText(this, "Saved in Downloads/From Folio PC/${file.name}", Toast.LENGTH_SHORT).show()
        }
    }

    private fun pushUrisToPc(uris: List<Uri>, destPcDir: String?) {
        val pairing = FolioSecurity.loadPairing(this)
        if (pairing == null) {
            Toast.makeText(this, "Pair with your PC first", Toast.LENGTH_LONG).show()
            return
        }
        val whereLabel = destPcDir?.substringAfterLast('\\')?.ifEmpty { destPcDir } ?: "Downloads\\From Phone"
        Toast.makeText(this, "Sending ${uris.size} item(s) to $whereLabel…", Toast.LENGTH_SHORT).show()
        thread {
            var sent = 0
            for (uri in uris) {
                try {
                    val name = queryFileName(uri) ?: "file_${System.currentTimeMillis()}"
                    val bytes = contentResolver.openInputStream(uri)?.use { it.readBytes() } ?: continue
                    val destParam = if (!destPcDir.isNullOrBlank()) {
                        "&dest=${URLEncoder.encode(destPcDir, "UTF-8")}"
                    } else ""
                    val route = "/api/v1/pc/upload?name=${URLEncoder.encode(name, "UTF-8")}$destParam"
                    pcSignedRequest(pairing, "POST", route, bytes, encryptBody = true)
                    sent++
                } catch (_: Exception) {
                }
            }
            runOnUiThread {
                val msg = if (sent > 0) {
                    "Sent $sent item(s) to ${pairing.laptopName} ($whereLabel)"
                } else {
                    "Couldn't reach ${pairing.laptopName} — make sure Folio is open"
                }
                Toast.makeText(this, msg, Toast.LENGTH_LONG).show()
                if (sent > 0 && activeTab == Tab.PC && destPcDir != null) {
                    loadPcDirectory(pairing, currentPcPath, pushHistory = false)
                }
            }
        }
    }

    private fun pushCurrentPhoneClipboardToPc() {
        val cm = getSystemService(ClipboardManager::class.java)
        val text = cm?.primaryClip?.getItemAt(0)?.coerceToText(this)?.toString()
        if (text.isNullOrBlank()) {
            startActivity(Intent(this, ClipboardPushActivity::class.java))
            return
        }
        pushTextToPcClipboard(text, isSelectionAction = false)
    }

    private fun pushTextToPcClipboard(text: String, isSelectionAction: Boolean = false) {
        val pairing = FolioSecurity.loadPairing(this)
        if (pairing == null) {
            Toast.makeText(this, "Pair with your PC first", Toast.LENGTH_LONG).show()
            return
        }
        val preview = if (text.length > 35) text.take(35) + "…" else text
        thread {
            try {
                val body = JSONObject().apply {
                    put("type", "text")
                    put("text", text)
                }.toString().toByteArray(Charsets.UTF_8)
                pcSignedRequest(pairing, "POST", "/api/v1/pc/clipboard", body, encryptBody = true)
                runOnUiThread {
                    Toast.makeText(
                        this,
                        "Copied to ${pairing.laptopName}: \"$preview\"",
                        Toast.LENGTH_SHORT
                    ).show()
                    if (isSelectionAction) finish()
                }
            } catch (e: Exception) {
                runOnUiThread {
                    Toast.makeText(
                        this,
                        "Couldn't reach ${pairing.laptopName}: ${e.message}",
                        Toast.LENGTH_SHORT
                    ).show()
                }
            }
        }
    }

    private fun copyLocalText(label: String, value: String) {
        val cm = getSystemService(ClipboardManager::class.java)
        cm?.setPrimaryClip(ClipData.newPlainText(label, value))
        Toast.makeText(this, "Copied $label", Toast.LENGTH_SHORT).show()
    }

    private fun queryFileName(uri: Uri): String? {
        contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
            if (c.moveToFirst()) return c.getString(0)
        }
        return uri.lastPathSegment
    }

    // =========================================================================
    // Pairing Handshake Implementations (Strict HTTP 200 Verification!)
    // =========================================================================
    private fun postPairCompleteParallel(
        candidateIps: List<String>,
        port: Int,
        payload: ByteArray
    ): String? {
        if (candidateIps.isEmpty()) return null
        val winnerHost = java.util.concurrent.atomic.AtomicReference<String?>(null)
        val latch = CountDownLatch(1)
        val done = CountDownLatch(candidateIps.size)
        for (host in candidateIps) {
            thread {
                try {
                    val conn = (URL("http://$host:$port/api/v1/pair/complete").openConnection() as HttpURLConnection).apply {
                        connectTimeout = 2200
                        readTimeout = 3500
                        requestMethod = "POST"
                        doOutput = true
                        setRequestProperty("Content-Type", "application/json")
                    }
                    conn.outputStream.use { it.write(payload) }
                    if (conn.responseCode == 200) {
                        if (winnerHost.compareAndSet(null, host)) {
                            latch.countDown()
                        }
                    }
                } catch (_: Exception) {
                } finally {
                    done.countDown()
                    if (done.count == 0L) latch.countDown()
                }
            }
        }
        try {
            latch.await(2600, TimeUnit.MILLISECONDS)
        } catch (_: InterruptedException) {}
        return winnerHost.get()
    }

    private fun completeDiscoveredOfferPairing(offer: FolioSecurity.DiscoveredPcOffer, pin: String) {
        Toast.makeText(this, "Pairing with ${offer.laptopName}…", Toast.LENGTH_SHORT).show()
        thread {
            try {
                val phoneId = FolioSecurity.getOrCreatePhoneDeviceId(this)
                val (myLan, myTs) = FolioSecurity.discoverPhoneIps()
                val stat = StatFs(Environment.getExternalStorageDirectory().path)

                val md = MessageDigest.getInstance("SHA-256")
                val pinSecretHex = FolioSecurity.bytesToHex(
                    md.digest("FOLIO_PIN_PAIR_V1:${offer.sessionId}:$pin".toByteArray(Charsets.UTF_8))
                )
                val hmacHex = FolioSecurity.computePairCallbackHmac(
                    pinSecretHex,
                    offer.sessionId,
                    pin,
                    phoneId,
                    offer.laptopDeviceId
                )

                val payload = JSONObject().apply {
                    put("sessionId", offer.sessionId)
                    put("pinCode", pin)
                    put("phoneDeviceId", phoneId)
                    put("phoneName", FolioSecurity.deviceModelName())
                    put("phoneModel", FolioSecurity.deviceModelName())
                    put("phoneLanIp", myLan)
                    put("phoneTailscaleIp", myTs)
                    put("phonePort", FolioDriveService.PORT)
                    put("totalSpace", stat.totalBytes)
                    put("availableSpace", stat.availableBytes)
                    put("hmacHex", hmacHex)
                }.toString().toByteArray(Charsets.UTF_8)

                val candidates = ArrayList<String>().apply {
                    addAll(offer.lanIps)
                    offer.tailscaleIp?.let { if (it.isNotBlank() && !contains(it)) add(it) }
                }

                val winHost = postPairCompleteParallel(candidates, offer.callbackPort, payload)
                if (winHost == null) {
                    runOnUiThread {
                        Toast.makeText(
                            this,
                            "Incorrect PIN or couldn't reach ${offer.laptopName}. Check the 6-digit PIN on your PC.",
                            Toast.LENGTH_LONG
                        ).show()
                    }
                    return@thread
                }

                val masterKeyHex = FolioSecurity.deriveMutualMasterKey(pinSecretHex, offer.laptopDeviceId, phoneId)
                val orderedLans = ArrayList<String>().apply {
                    if (!winHost.startsWith("100.")) add(winHost)
                    for (ip in offer.lanIps) if (!ip.startsWith("100.") && !contains(ip)) add(ip)
                }
                FolioSecurity.savePairing(
                    this,
                    offer.laptopDeviceId,
                    offer.laptopName,
                    masterKeyHex,
                    pin,
                    orderedLans,
                    if (winHost.startsWith("100.")) winHost else offer.tailscaleIp
                )
                startCompanionService(reconnectNow = true)

                runOnUiThread {
                    lastPairedFingerprint = FolioSecurity.loadPairing(this)?.keyFingerprint
                    Toast.makeText(this, "Paired with ${offer.laptopName}", Toast.LENGTH_SHORT).show()
                    renderCurrentScreen()
                }
            } catch (e: Exception) {
                runOnUiThread {
                    Toast.makeText(this, "Pairing failed: ${e.message}", Toast.LENGTH_LONG).show()
                }
            }
        }
    }

    private fun completeTicketPairing(raw: String) {
        if (raw.isEmpty() || !raw.startsWith("{")) {
            Toast.makeText(this, "Paste a valid Pairing Ticket JSON from Folio", Toast.LENGTH_SHORT).show()
            return
        }

        thread {
            try {
                val obj = JSONObject(raw)
                val sid = obj.getString("sid")
                val pcId = obj.getString("pcId")
                val pcName = obj.optString("pcName", "Folio PC")
                val secretHex = obj.getString("secret")
                val pin = obj.getString("pin")
                val port = obj.optInt("port", 48211)

                val candidateIps = ArrayList<String>()
                obj.optJSONArray("lanIps")?.let { arr ->
                    for (i in 0 until arr.length()) candidateIps.add(arr.getString(i))
                }
                val tsIp = obj.optString("tsIp", "").takeIf { it.isNotBlank() && it != "null" }
                tsIp?.let { candidateIps.add(it) }

                val phoneId = FolioSecurity.getOrCreatePhoneDeviceId(this)
                val (myLan, myTs) = FolioSecurity.discoverPhoneIps()
                val stat = StatFs(Environment.getExternalStorageDirectory().path)
                val hmacHex = FolioSecurity.computePairCallbackHmac(secretHex, sid, pin, phoneId, pcId)

                val payload = JSONObject().apply {
                    put("sessionId", sid)
                    put("pinCode", pin)
                    put("phoneDeviceId", phoneId)
                    put("phoneName", FolioSecurity.deviceModelName())
                    put("phoneModel", FolioSecurity.deviceModelName())
                    put("phoneLanIp", myLan)
                    put("phoneTailscaleIp", myTs)
                    put("phonePort", FolioDriveService.PORT)
                    put("totalSpace", stat.totalBytes)
                    put("availableSpace", stat.availableBytes)
                    put("hmacHex", hmacHex)
                }.toString().toByteArray(Charsets.UTF_8)

                val winHost = postPairCompleteParallel(candidateIps, port, payload)
                if (winHost == null) {
                    runOnUiThread {
                        Toast.makeText(
                            this,
                            "Couldn't reach $pcName to complete pairing. Keep the Pair modal open on your PC.",
                            Toast.LENGTH_LONG
                        ).show()
                    }
                    return@thread
                }

                val masterKeyHex = FolioSecurity.deriveMutualMasterKey(secretHex, pcId, phoneId)
                val orderedLans = ArrayList<String>().apply {
                    if (!winHost.startsWith("100.")) add(winHost)
                    for (ip in candidateIps) if (!ip.startsWith("100.") && !contains(ip)) add(ip)
                }
                FolioSecurity.savePairing(
                    this,
                    pcId,
                    pcName,
                    masterKeyHex,
                    pin,
                    orderedLans,
                    if (winHost.startsWith("100.")) winHost else tsIp
                )
                startCompanionService(reconnectNow = true)

                runOnUiThread {
                    lastPairedFingerprint = FolioSecurity.loadPairing(this)?.keyFingerprint
                    Toast.makeText(this, "Connected to $pcName", Toast.LENGTH_SHORT).show()
                    renderCurrentScreen()
                }
            } catch (e: Exception) {
                runOnUiThread {
                    Toast.makeText(this, "Pairing error: ${e.message}", Toast.LENGTH_LONG).show()
                }
            }
        }
    }

    // =========================================================================
    // Bottom Navigation & Material 3 Component Builders
    // =========================================================================
    private fun buildBottomNavBar(): LinearLayout {
        val bar = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setBackgroundColor(M3.navBar)
            setPadding(dp(12), dp(8), dp(12), dp(10))
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            )
        }

        navHomeBtn = makeNavItem("Home", "⌂") {
            activeTab = Tab.HOME
            renderCurrentScreen()
        }
        navPcBtn = makeNavItem("My PC", "▭") {
            activeTab = Tab.PC
            renderCurrentScreen()
        }
        bar.addView(navHomeBtn)
        bar.addView(navPcBtn)
        return bar
    }

    private fun makeNavItem(label: String, icon: String, onClick: () -> Unit): LinearLayout {
        return LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER
            setPadding(0, dp(4), 0, dp(4))
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
            addView(TextView(this@MainActivity).apply {
                text = icon
                textSize = 15f
                gravity = Gravity.CENTER
                setPadding(dp(22), dp(4), dp(22), dp(4))
            })
            addView(TextView(this@MainActivity).apply {
                text = label
                textSize = 12f
                typeface = Typeface.create("sans-serif-medium", Typeface.BOLD)
                gravity = Gravity.CENTER
                setPadding(0, dp(3), 0, 0)
            })
            setOnClickListener { onClick() }
        }
    }

    private fun updateNavSelection() {
        val homeActive = activeTab == Tab.HOME
        val homeIcon = navHomeBtn.getChildAt(0) as TextView
        val homeLbl = navHomeBtn.getChildAt(1) as TextView
        val pcIcon = navPcBtn.getChildAt(0) as TextView
        val pcLbl = navPcBtn.getChildAt(1) as TextView

        homeIcon.background = if (homeActive) GradientDrawable().apply {
            setColor(M3.navPill)
            cornerRadius = dpF(99f)
        } else null
        homeIcon.setTextColor(if (homeActive) M3.primary else M3.textSecondary)
        homeLbl.setTextColor(if (homeActive) M3.textPrimary else M3.textMuted)

        pcIcon.background = if (!homeActive) GradientDrawable().apply {
            setColor(M3.navPill)
            cornerRadius = dpF(99f)
        } else null
        pcIcon.setTextColor(if (!homeActive) M3.primary else M3.textSecondary)
        pcLbl.setTextColor(if (!homeActive) M3.textPrimary else M3.textMuted)
    }

    private fun requestStoragePermission() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R && !Environment.isExternalStorageManager()) {
            startActivity(
                Intent(
                    Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION,
                    Uri.parse("package:$packageName")
                )
            )
        }
    }

    @SuppressLint("BatteryLife")
    private fun requestBatteryExemption() {
        val pm = getSystemService(PowerManager::class.java)
        if (!pm.isIgnoringBatteryOptimizations(packageName)) {
            startActivity(
                Intent(
                    Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS,
                    Uri.parse("package:$packageName")
                )
            )
        }
    }

    private fun requestRuntimeMediaPermissions() {
        val perms = mutableListOf<String>()
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            perms.add(Manifest.permission.READ_MEDIA_IMAGES)
            perms.add(Manifest.permission.READ_MEDIA_VIDEO)
            perms.add(Manifest.permission.READ_MEDIA_AUDIO)
            perms.add(Manifest.permission.POST_NOTIFICATIONS)
        } else {
            perms.add(Manifest.permission.READ_EXTERNAL_STORAGE)
            perms.add(Manifest.permission.WRITE_EXTERNAL_STORAGE)
        }
        ActivityCompat.requestPermissions(this, perms.toTypedArray(), 100)
    }
}
