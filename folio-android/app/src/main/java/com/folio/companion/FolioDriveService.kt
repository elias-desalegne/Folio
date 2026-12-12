package com.folio.companion

import android.app.AlarmManager
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.database.ContentObserver
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.media.MediaScannerConnection
import android.media.ThumbnailUtils
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.Network
import android.net.Uri
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Environment
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.PowerManager
import android.os.StatFs
import android.os.SystemClock
import android.provider.MediaStore
import android.util.Size
import android.webkit.MimeTypeMap
import androidx.core.app.NotificationCompat
import androidx.core.content.FileProvider
import org.json.JSONArray
import org.json.JSONObject
import java.io.BufferedInputStream
import java.io.ByteArrayOutputStream
import java.io.DataInputStream
import java.io.EOFException
import java.io.File
import java.io.InputStream
import java.io.OutputStream
import java.nio.ByteBuffer
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.HttpURLConnection
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.ServerSocket
import java.net.Socket
import java.net.SocketTimeoutException
import java.net.URL
import java.net.URLDecoder
import java.security.MessageDigest
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong
import java.util.concurrent.atomic.AtomicReference
import javax.crypto.Mac
import javax.crypto.spec.SecretKeySpec

/**
 * Always-On Foreground Service running the Zero-Trust E2EE Folio Phone Drive server on port 48210
 * AND the Symmetric Multiplexed E2EE Tunnel (`/api/v1/bridge/tunnel` + `/api/v1/pc/tunnel`).
 */
class FolioDriveService : Service() {

    data class TunnelResponse(val status: Int, val body: ByteArray)

    private class PendingTunnelCall {
        val latch = CountDownLatch(1)
        @Volatile
        var response: TunnelResponse? = null
    }

    private class ActiveTunnelHandle(
        val id: Long,
        val socket: Socket,
        val output: OutputStream,
        val masterKeyHex: String,
        val writeLock: Any = Any()
    )

    companion object {
        const val PORT = 48210
        const val CHANNEL_ID = "folio_phone_drive_service"
        const val TRANSFER_CHANNEL_ID = "folio_transfers"
        const val ACTION_RECONNECT_NOW = "com.folio.companion.RECONNECT_NOW"
        private const val MAX_TUNNEL_FRAME_LEN = 64 * 1024 * 1024

        val isRunning = AtomicBoolean(false)
        val isPcConnected = AtomicBoolean(false)
        val activePcIp = AtomicReference<String?>(null)
        val activeTransport = AtomicReference<String>("Offline")

        @Volatile
        private var activeInstance: FolioDriveService? = null
        private val activeTunnelRef = AtomicReference<ActiveTunnelHandle?>(null)
        private val lastTunnelFrameAtMs = AtomicLong(0L)
        private val verifyInFlight = AtomicBoolean(false)
        private val nextTunnelId = AtomicLong(1L)
        private val nextReqId = AtomicLong(1L)
        private val pendingCalls = ConcurrentHashMap<Long, PendingTunnelCall>()
        private val statusListeners = CopyOnWriteArrayList<() -> Unit>()

        fun addStatusListener(listener: () -> Unit) {
            if (!statusListeners.contains(listener)) statusListeners.add(listener)
        }

        fun removeStatusListener(listener: () -> Unit) {
            statusListeners.remove(listener)
        }

        internal fun notifyStatusListeners() {
            val main = Handler(Looper.getMainLooper())
            for (l in statusListeners) {
                main.post {
                    try { l() } catch (_: Exception) {}
                }
            }
        }

        fun requestImmediateReconnect() {
            activeInstance?.verifyOrReconnectImmediate()
        }

        fun forceReconnectNow() {
            activeInstance?.kickNetworkReconnect(force = true)
        }

        private fun writeTunnelFrame(
            handle: ActiveTunnelHandle,
            hdrJson: String,
            body: ByteArray = ByteArray(0)
        ): Boolean {
            return try {
                val hdrBytes = hdrJson.toByteArray(Charsets.UTF_8)
                if (hdrBytes.size > 65535) return false
                val plain = ByteArray(2 + hdrBytes.size + body.size)
                plain[0] = ((hdrBytes.size ushr 8) and 0xFF).toByte()
                plain[1] = (hdrBytes.size and 0xFF).toByte()
                System.arraycopy(hdrBytes, 0, plain, 2, hdrBytes.size)
                if (body.isNotEmpty()) {
                    System.arraycopy(body, 0, plain, 2 + hdrBytes.size, body.size)
                }
                val enc = FolioSecurity.encryptPayload(handle.masterKeyHex, plain)
                if (enc.size > MAX_TUNNEL_FRAME_LEN) return false
                val lenBytes = ByteBuffer.allocate(4).putInt(enc.size).array()
                synchronized(handle.writeLock) {
                    handle.output.write(lenBytes)
                    handle.output.write(enc)
                    handle.output.flush()
                }
                true
            } catch (_: Exception) {
                false
            }
        }

        /**
         * Sends a Phone -> PC RPC request over the already-open E2EE tunnel (0ms TCP handshake,
         * works even when Windows Public Wi-Fi Firewall blocks inbound port 48212!).
         * Returns `null` if no live tunnel is currently established so caller can fall back.
         */
        fun sendTunnelRequest(
            method: String,
            pathAndQuery: String,
            body: ByteArray = ByteArray(0),
            timeoutMs: Long = 20_000L
        ): TunnelResponse? {
            val handle = activeTunnelRef.get() ?: return null
            if (handle.socket.isClosed) return null
            val reqId = nextReqId.getAndIncrement()
            val call = PendingTunnelCall()
            pendingCalls[reqId] = call
            try {
                val hdr = JSONObject().apply {
                    put("t", "req")
                    put("id", reqId)
                    put("m", method.uppercase())
                    put("p", pathAndQuery)
                }.toString()
                if (!writeTunnelFrame(handle, hdr, body)) {
                    try { handle.socket.close() } catch (_: Exception) {}
                    return null
                }
                call.latch.await(timeoutMs, TimeUnit.MILLISECONDS)
                return call.response
            } catch (_: InterruptedException) {
                return null
            } finally {
                pendingCalls.remove(reqId)
            }
        }
    }

    private var serverSocket: ServerSocket? = null
    private var discoverUdpSocket: DatagramSocket? = null
    @Volatile
    private var pcLinkSocket: Socket? = null
    private var wifiLock: WifiManager.WifiLock? = null
    private var networkCallback: ConnectivityManager.NetworkCallback? = null
    private var screenAndPowerReceiver: BroadcastReceiver? = null
    private val serviceAlive = AtomicBoolean(false)
    private val serverLoopStarted = AtomicBoolean(false)
    private val udpLoopStarted = AtomicBoolean(false)
    private val beaconLoopStarted = AtomicBoolean(false)
    private val linkLoopStarted = AtomicBoolean(false)
    private val linkWakeSignal = Object()
    private val lastReconnectKickMs = AtomicLong(0L)
    private val lastKnownLanIp = AtomicReference<String>("")
    private val executor = Executors.newCachedThreadPool()
    private val screenshotObserver by lazy {
        ScreenshotSyncObserver(this, executor) { serviceAlive.get() }
    }

    override fun onCreate() {
        super.onCreate()
        activeInstance = this
        serviceAlive.set(true)
        isRunning.set(true)
        lastKnownLanIp.set(FolioSecurity.discoverPhoneIps().first)
        ensureChannels()
        startForeground(1001, buildNotification())
        acquireWifiLock()
        registerNetworkRoamingCallback()
        registerScreenAndPowerReceiver()
        screenshotObserver.register()
        startServer()
        startUdpDiscoverResponder()
        startRoamingBeaconLoop()
        startPersistentPcLinkLoop()
        notifyStatusListeners()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        activeInstance = this
        serviceAlive.set(true)
        isRunning.set(true)
        startForeground(1001, buildNotification())
        startServer()
        startUdpDiscoverResponder()
        startRoamingBeaconLoop()
        startPersistentPcLinkLoop()
        if (intent?.action == ACTION_RECONNECT_NOW) {
            kickNetworkReconnect(force = true)
        } else if (!isPcConnected.get()) {
            kickNetworkReconnect(force = false)
        }
        notifyStatusListeners()
        return START_STICKY
    }

    override fun onTaskRemoved(rootIntent: Intent?) {
        // On TECNO HiOS / aggressive OEMs, swiping from Recents can kill the process;
        // schedule a 1-second AlarmManager restart so the foreground bridge recovers automatically.
        try {
            val restartIntent = Intent(applicationContext, FolioDriveService::class.java)
            val pi = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                PendingIntent.getForegroundService(
                    applicationContext,
                    1009,
                    restartIntent,
                    PendingIntent.FLAG_ONE_SHOT or PendingIntent.FLAG_IMMUTABLE
                )
            } else {
                PendingIntent.getService(
                    applicationContext,
                    1009,
                    restartIntent,
                    PendingIntent.FLAG_ONE_SHOT or PendingIntent.FLAG_IMMUTABLE
                )
            }
            val am = getSystemService(Context.ALARM_SERVICE) as AlarmManager
            am.set(AlarmManager.ELAPSED_REALTIME_WAKEUP, SystemClock.elapsedRealtime() + 1000L, pi)
        } catch (_: Exception) {
        }
        super.onTaskRemoved(rootIntent)
    }

    override fun onDestroy() {
        if (activeInstance === this) activeInstance = null
        serviceAlive.set(false)
        isRunning.set(false)
        isPcConnected.set(false)
        activePcIp.set(null)
        activeTransport.set("Offline")
        activeTunnelRef.getAndSet(null)?.let {
            try { it.socket.close() } catch (_: Exception) {}
        }
        notifyStatusListeners()
        serverLoopStarted.set(false)
        udpLoopStarted.set(false)
        beaconLoopStarted.set(false)
        linkLoopStarted.set(false)
        wakePersistentLinkLoop()
        try {
            pcLinkSocket?.close()
        } catch (_: Exception) {
        }
        pcLinkSocket = null
        try {
            serverSocket?.close()
        } catch (_: Exception) {
        }
        try {
            discoverUdpSocket?.close()
        } catch (_: Exception) {
        }
        try {
            wifiLock?.let { if (it.isHeld) it.release() }
        } catch (_: Exception) {
        }
        try {
            networkCallback?.let {
                getSystemService(ConnectivityManager::class.java).unregisterNetworkCallback(it)
            }
        } catch (_: Exception) {
        }
        try {
            screenAndPowerReceiver?.let {
                unregisterReceiver(it)
            }
            screenAndPowerReceiver = null
        } catch (_: Exception) {
        }
        screenshotObserver.unregister()
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    private fun ensureChannels() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val nm = getSystemService(NotificationManager::class.java)
            nm.createNotificationChannel(
                NotificationChannel(CHANNEL_ID, "Folio Background Link", NotificationManager.IMPORTANCE_LOW).apply {
                    description = "Zero-Trust encrypted bridge to Folio on your PC"
                    setShowBadge(false)
                }
            )
            nm.createNotificationChannel(
                NotificationChannel(TRANSFER_CHANNEL_ID, "File Transfers", NotificationManager.IMPORTANCE_HIGH).apply {
                    description = "Notifications when files are sent or received"
                }
            )
        }
    }

    private fun acquireWifiLock() {
        try {
            val wm = applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager
            val mode = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                WifiManager.WIFI_MODE_FULL_LOW_LATENCY
            } else {
                @Suppress("DEPRECATION")
                WifiManager.WIFI_MODE_FULL_HIGH_PERF
            }
            wifiLock = wm.createWifiLock(mode, "FolioDriveWifiLock").apply {
                setReferenceCounted(false)
                acquire()
            }
        } catch (_: Exception) {
        }
    }

    private fun acquireBriefWakeLock(durationMs: Long = 10_000L) {
        try {
            val pm = getSystemService(Context.POWER_SERVICE) as PowerManager
            val wl = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "Folio:LinkWake")
            wl.setReferenceCounted(false)
            wl.acquire(durationMs)
        } catch (_: Exception) {
        }
    }

    private fun refreshForegroundNotification() {
        try {
            val nm = getSystemService(NotificationManager::class.java)
            nm.notify(1001, buildNotification())
        } catch (_: Exception) {
        }
    }

    private fun wakePersistentLinkLoop() {
        synchronized(linkWakeSignal) {
            linkWakeSignal.notifyAll()
        }
    }

    /**
     * Called on Screen-On, Unlock, Doze-Exit, and App-Open (`onResume`):
     * - If disconnected, kicks an immediate reconnect + multi-`/24` UDP sweep.
     * - If a tunnel socket is open, actively probes it with a `ping` frame and a 1.4s `pong` deadline
     *   so a half-open dead socket left over from sleep is torn down and replaced immediately instead of
     *   hanging for 25-45 seconds!
     */
    internal fun verifyOrReconnectImmediate() {
        val handle = activeTunnelRef.get()
        if (!isPcConnected.get() || handle == null || handle.socket.isClosed) {
            kickNetworkReconnect(force = false)
            return
        }
        val (curLan, _) = FolioSecurity.discoverPhoneIps()
        val prevLan = lastKnownLanIp.get()
        if (curLan.isNotEmpty() && prevLan.isNotEmpty() && curLan != prevLan) {
            kickNetworkReconnect(force = true)
            return
        }
        val ageMs = SystemClock.elapsedRealtime() - lastTunnelFrameAtMs.get()
        if (ageMs < 2_500L) {
            acquireBriefWakeLock(2_500L)
            return
        }
        if (!verifyInFlight.compareAndSet(false, true)) return
        executor.execute {
            try {
                acquireBriefWakeLock(4_000L)
                if (!writeTunnelFrame(handle, """{"t":"ping"}""")) {
                    kickNetworkReconnect(force = true)
                }
            } finally {
                verifyInFlight.set(false)
            }
        }
    }

    internal fun kickNetworkReconnect(force: Boolean = false) {
        val now = SystemClock.elapsedRealtime()
        val prev = lastReconnectKickMs.get()
        if (!force && now - prev < 450L) return
        lastReconnectKickMs.set(now)

        executor.execute {
            acquireBriefWakeLock(6_000L)
            val (curLan, _) = FolioSecurity.discoverPhoneIps()
            val prevLan = lastKnownLanIp.getAndSet(curLan)
            val ipChanged = curLan.isNotEmpty() && prevLan.isNotEmpty() && curLan != prevLan

            if (force || ipChanged) {
                activeTunnelRef.getAndSet(null)?.let {
                    try { it.socket.close() } catch (_: Exception) {}
                }
                try { pcLinkSocket?.close() } catch (_: Exception) {}
                pcLinkSocket = null
                isPcConnected.set(false)
                notifyStatusListeners()
            }
            refreshForegroundNotification()
            wakePersistentLinkLoop()
            if (!isPcConnected.get()) {
                sendRoamingHeartbeatAndBeacon(allowUnicastSweep = true)
                wakePersistentLinkLoop()
            }
        }
    }

    private fun registerScreenAndPowerReceiver() {
        try {
            val receiver = object : BroadcastReceiver() {
                override fun onReceive(context: Context?, intent: Intent?) {
                    if (!serviceAlive.get()) return
                    val action = intent?.action ?: return
                    if (action == Intent.ACTION_SCREEN_ON ||
                        action == Intent.ACTION_USER_PRESENT ||
                        (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M &&
                            action == PowerManager.ACTION_DEVICE_IDLE_MODE_CHANGED)
                    ) {
                        verifyOrReconnectImmediate()
                    }
                }
            }
            val filter = IntentFilter().apply {
                addAction(Intent.ACTION_SCREEN_ON)
                addAction(Intent.ACTION_USER_PRESENT)
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                    addAction(PowerManager.ACTION_DEVICE_IDLE_MODE_CHANGED)
                }
            }
            screenAndPowerReceiver = receiver
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                registerReceiver(receiver, filter, Context.RECEIVER_NOT_EXPORTED)
            } else {
                registerReceiver(receiver, filter)
            }
        } catch (_: Exception) {
        }
    }

    private fun registerNetworkRoamingCallback() {
        try {
            val cm = getSystemService(ConnectivityManager::class.java)
            val cb = object : ConnectivityManager.NetworkCallback() {
                override fun onAvailable(network: Network) {
                    kickNetworkReconnect(force = false)
                }

                override fun onLinkPropertiesChanged(network: Network, linkProperties: LinkProperties) {
                    // Only tear down the tunnel if our IPv4 actually changed or we are currently disconnected
                    val (curLan, _) = FolioSecurity.discoverPhoneIps()
                    val prevLan = lastKnownLanIp.get()
                    if (!isPcConnected.get() || (curLan.isNotEmpty() && curLan != prevLan)) {
                        kickNetworkReconnect(force = false)
                    }
                }

                override fun onLost(network: Network) {
                    val (curLan, curTs) = FolioSecurity.discoverPhoneIps()
                    if (curLan.isEmpty() && curTs.isNullOrEmpty()) {
                        activeTunnelRef.getAndSet(null)?.let {
                            try { it.socket.close() } catch (_: Exception) {}
                        }
                        try { pcLinkSocket?.close() } catch (_: Exception) {}
                        pcLinkSocket = null
                        isPcConnected.set(false)
                        activeTransport.set("Offline")
                        refreshForegroundNotification()
                        notifyStatusListeners()
                    }
                    wakePersistentLinkLoop()
                }
            }
            networkCallback = cb
            cm.registerDefaultNetworkCallback(cb)
        } catch (_: Exception) {
        }
    }

    private fun startUdpDiscoverResponder() {
        if (!udpLoopStarted.compareAndSet(false, true)) return
        executor.execute {
            while (serviceAlive.get()) {
                try {
                    if (discoverUdpSocket != null && !discoverUdpSocket!!.isClosed) {
                        Thread.sleep(5000)
                        continue
                    }
                    val ds = DatagramSocket(null).apply {
                        reuseAddress = true
                        bind(InetSocketAddress(48214))
                    }
                    discoverUdpSocket = ds
                    val buf = ByteArray(1024)
                    while (serviceAlive.get() && !ds.isClosed) {
                        val pkt = DatagramPacket(buf, buf.size)
                        ds.receive(pkt)
                        val req = try {
                            JSONObject(String(pkt.data, 0, pkt.length, Charsets.UTF_8))
                        } catch (_: Exception) {
                            continue
                        }

                        // Unpaired / Pairing Modal discovery: respond with public device metadata (zero secrets!)
                        if (req.optString("type") == "FOLIO_HELLO") {
                            val (lanIp, tsIp) = FolioSecurity.discoverPhoneIps()
                            val curPair = FolioSecurity.loadPairing(this)
                            val ack = JSONObject().apply {
                                put("type", "FOLIO_HELLO_ACK")
                                put("phoneDeviceId", FolioSecurity.getOrCreatePhoneDeviceId(this@FolioDriveService))
                                put("phoneName", FolioSecurity.deviceModelName())
                                put("phoneModel", FolioSecurity.deviceModelName())
                                put("lanIp", lanIp)
                                put("tailscaleIp", tsIp ?: "")
                                put("port", PORT)
                                put("paired", curPair != null)
                            }.toString().toByteArray(Charsets.UTF_8)
                            try {
                                ds.send(DatagramPacket(ack, ack.size, pkt.address, pkt.port))
                            } catch (_: Exception) {}
                            continue
                        }

                        val pairing = FolioSecurity.loadPairing(this) ?: continue
                        val pcId = req.optString("laptopDeviceId", "")
                        val phId = req.optString("phoneDeviceId", "")
                        val ts = req.optLong("ts", 0L)
                        val sig = req.optString("hmacHex", "")
                        if (pcId != pairing.laptopDeviceId || phId != pairing.phoneDeviceId) continue

                        val mac = Mac.getInstance("HmacSHA256")
                        mac.init(SecretKeySpec(FolioSecurity.hexToBytes(pairing.masterKeyHex), "HmacSHA256"))
                        val expected = FolioSecurity.bytesToHex(
                            mac.doFinal("DISCOVER:$pcId:$phId:$ts".toByteArray(Charsets.UTF_8))
                        )
                        if (!expected.equals(sig, ignoreCase = true)) continue

                        acquireBriefWakeLock(8_000L)
                        val (lanIp, tsIp) = FolioSecurity.discoverPhoneIps()
                        val tsStr = tsIp ?: ""
                        val mac2 = Mac.getInstance("HmacSHA256")
                        mac2.init(SecretKeySpec(FolioSecurity.hexToBytes(pairing.masterKeyHex), "HmacSHA256"))
                        val replySig = FolioSecurity.bytesToHex(
                            mac2.doFinal("HERE:${pairing.phoneDeviceId}:$lanIp:$tsStr".toByteArray(Charsets.UTF_8))
                        )
                        val replyBytes = JSONObject().apply {
                            put("phoneDeviceId", pairing.phoneDeviceId)
                            put("lanIp", lanIp)
                            put("tailscaleIp", tsStr)
                            put("hmacHex", replySig)
                        }.toString().toByteArray(Charsets.UTF_8)
                        ds.send(DatagramPacket(replyBytes, replyBytes.size, pkt.address, pkt.port))

                        // Also learn the laptop's current IP from the UDP discover source!
                        val pcSrcIp = pkt.address?.hostAddress ?: ""
                        if (FolioSecurity.isPrivateLanIpv4(pcSrcIp)) {
                            val updatedLans = ArrayList<String>().apply {
                                add(pcSrcIp)
                                for (old in pairing.laptopLanIps) {
                                    if (old != pcSrcIp && size < 5) add(old)
                                }
                            }
                            if (updatedLans != pairing.laptopLanIps) {
                                FolioSecurity.savePairing(
                                    this,
                                    pairing.laptopDeviceId,
                                    pairing.laptopName,
                                    pairing.masterKeyHex,
                                    pairing.pinCode,
                                    updatedLans,
                                    pairing.laptopTailscaleIp
                                )
                            }
                            wakePersistentLinkLoop()
                        }
                    }
                } catch (_: Exception) {
                    try { discoverUdpSocket?.close() } catch (_: Exception) {}
                    discoverUdpSocket = null
                    try { Thread.sleep(1000) } catch (_: InterruptedException) { break }
                }
            }
            udpLoopStarted.set(false)
        }
    }

    private fun startRoamingBeaconLoop() {
        if (!beaconLoopStarted.compareAndSet(false, true)) return
        executor.execute {
            var tick = 0
            while (serviceAlive.get()) {
                val linkAlive = isPcConnected.get()
                if (!linkAlive) {
                    // Only send periodic beacon/heartbeat when persistent tunnel is down
                    sendRoamingHeartbeatAndBeacon(allowUnicastSweep = (tick % 2 == 0))
                }
                tick++
                try {
                    Thread.sleep(if (linkAlive) 20_000L else 4_000L)
                } catch (_: InterruptedException) {
                    break
                }
            }
            beaconLoopStarted.set(false)
        }
    }

    /**
     * Parallel Happy-Eyeballs TCP connector: races all candidate laptop IPs + Tailscale at once,
     * returning the first connected `(ip, Socket)` immediately without burning 1.2s per dead IP.
     */
    private fun connectFirstCandidateParallel(
        candidates: List<String>,
        port: Int,
        timeoutMs: Int
    ): Pair<String, Socket>? {
        if (candidates.isEmpty()) return null
        if (candidates.size == 1) {
            val ip = candidates[0]
            val sock = Socket()
            return try {
                sock.connect(InetSocketAddress(ip, port), timeoutMs)
                Pair(ip, sock)
            } catch (_: Exception) {
                try { sock.close() } catch (_: Exception) {}
                null
            }
        }
        val winner = AtomicReference<Pair<String, Socket>?>(null)
        val foundLatch = CountDownLatch(1)
        val doneLatch = CountDownLatch(candidates.size)
        for (ip in candidates) {
            executor.execute {
                val sock = Socket()
                try {
                    sock.connect(InetSocketAddress(ip, port), timeoutMs)
                    if (winner.compareAndSet(null, Pair(ip, sock))) {
                        foundLatch.countDown()
                    } else {
                        try { sock.close() } catch (_: Exception) {}
                    }
                } catch (_: Exception) {
                    try { sock.close() } catch (_: Exception) {}
                } finally {
                    doneLatch.countDown()
                    if (doneLatch.count == 0L) foundLatch.countDown()
                }
            }
        }
        try {
            foundLatch.await((timeoutMs + 150).toLong(), TimeUnit.MILLISECONDS)
        } catch (_: InterruptedException) {
        }
        return winner.get()
    }

    private fun mergeWinningPcIp(
        pairing: FolioSecurity.PairingRecord,
        winningIp: String,
        reportedLans: List<String>,
        reportedTs: String?
    ) {
        val mergedLans = ArrayList<String>()
        if (FolioSecurity.isPrivateLanIpv4(winningIp)) {
            mergedLans.add(winningIp)
        }
        for (ip in reportedLans) {
            if (ip.isNotBlank() && !ip.startsWith("100.") && !mergedLans.contains(ip) && mergedLans.size < 6) {
                mergedLans.add(ip)
            }
        }
        for (ip in pairing.laptopLanIps) {
            if (ip.isNotBlank() && !ip.startsWith("100.") && !mergedLans.contains(ip) && mergedLans.size < 6) {
                mergedLans.add(ip)
            }
        }
        val finalTs = when {
            winningIp.startsWith("100.") -> winningIp
            !reportedTs.isNullOrBlank() && reportedTs != "null" -> reportedTs
            else -> pairing.laptopTailscaleIp
        }
        if (mergedLans.isNotEmpty() || finalTs != null) {
            FolioSecurity.savePairing(
                this,
                pairing.laptopDeviceId,
                pairing.laptopName,
                pairing.masterKeyHex,
                pairing.pinCode,
                mergedLans,
                finalTs
            )
        }
    }

    /**
     * Runs the Symmetric Multiplexed E2EE Tunnel session (initiated either outbound to PC:48212
     * or inbound from PC on 48210). Multiplexes Phone -> PC RPC calls and Doze-safe PING/PONG/WAKE.
     */
    private fun runFramedTunnelSession(
        pairing: FolioSecurity.PairingRecord,
        sock: Socket,
        rawInput: InputStream,
        out: OutputStream,
        peerIp: String
    ) {
        val tunnelId = nextTunnelId.getAndIncrement()
        val handle = ActiveTunnelHandle(tunnelId, sock, out, pairing.masterKeyHex)
        val previous = activeTunnelRef.getAndSet(handle)
        if (previous != null && previous.socket !== sock) {
            try { previous.socket.close() } catch (_: Exception) {}
        }

        pcLinkSocket = sock
        lastTunnelFrameAtMs.set(SystemClock.elapsedRealtime())
        isPcConnected.set(true)
        activePcIp.set(peerIp)
        activeTransport.set(if (peerIp.startsWith("100.")) "Tailscale" else "Wi-Fi")
        refreshForegroundNotification()
        notifyStatusListeners()

        val dis = DataInputStream(rawInput)
        var missedPongs = 0
        try {
            sock.keepAlive = true
            sock.tcpNoDelay = true
            sock.soTimeout = 45_000

            while (serviceAlive.get() && !sock.isClosed) {
                try {
                    val frameLen = dis.readInt()
                    if (frameLen <= 0 || frameLen > MAX_TUNNEL_FRAME_LEN) break
                    val enc = ByteArray(frameLen)
                    dis.readFully(enc)

                    lastTunnelFrameAtMs.set(SystemClock.elapsedRealtime())
                    missedPongs = 0
                    sock.soTimeout = 45_000

                    val plain = FolioSecurity.decryptPayload(pairing.masterKeyHex, enc, true)
                    if (plain.size < 2) continue
                    val hdrLen = ((plain[0].toInt() and 0xFF) shl 8) or (plain[1].toInt() and 0xFF)
                    if (plain.size < 2 + hdrLen) continue
                    val hdrObj = JSONObject(String(plain, 2, hdrLen, Charsets.UTF_8))
                    val body = if (plain.size > 2 + hdrLen) {
                        plain.copyOfRange(2 + hdrLen, plain.size)
                    } else {
                        ByteArray(0)
                    }

                    when (hdrObj.optString("t")) {
                        "wake" -> {
                            acquireBriefWakeLock(10_000L)
                            if (!writeTunnelFrame(handle, """{"t":"pong"}""")) break
                        }
                        "ping" -> {
                            acquireBriefWakeLock(3_000L)
                            if (!writeTunnelFrame(handle, """{"t":"pong"}""")) break
                        }
                        "pong" -> {}
                        "res" -> {
                            val reqId = hdrObj.optLong("id", 0L)
                            val status = hdrObj.optInt("s", 500)
                            pendingCalls[reqId]?.let { call ->
                                call.response = TunnelResponse(status, body)
                                call.latch.countDown()
                            }
                        }
                        "req" -> {
                            val reqId = hdrObj.optLong("id", 0L)
                            val fullTarget = hdrObj.optString("p", "/")
                            val qIdx = fullTarget.indexOf('?')
                            val route = if (qIdx >= 0) fullTarget.substring(0, qIdx) else fullTarget
                            val queryStr = if (qIdx >= 0) fullTarget.substring(qIdx + 1) else ""
                            val queryParams = parseQuery(queryStr)
                            executor.execute {
                                val (status, respBytes) = PhoneStorageHandlers.dispatchForTunnel(
                                    this@FolioDriveService,
                                    pairing,
                                    route,
                                    queryParams,
                                    body
                                )
                                val resHdr = JSONObject().apply {
                                    put("t", "res")
                                    put("id", reqId)
                                    put("s", status)
                                }.toString()
                                writeTunnelFrame(handle, resHdr, respBytes)
                            }
                        }
                    }
                } catch (_: SocketTimeoutException) {
                    missedPongs++
                    if (missedPongs > 2) break
                    acquireBriefWakeLock(6_000L)
                    sock.soTimeout = 15_000
                    if (!writeTunnelFrame(handle, """{"t":"ping"}""")) break
                } catch (_: EOFException) {
                    break
                }
            }
        } catch (_: Exception) {
        } finally {
            if (activeTunnelRef.compareAndSet(handle, null)) {
                if (pcLinkSocket === sock) pcLinkSocket = null
                isPcConnected.set(false)
                activeTransport.set("Reconnecting")
                // Wake any blocked RPC callers immediately so they can fall back cleanly
                for ((_, call) in pendingCalls) {
                    call.latch.countDown()
                }
                refreshForegroundNotification()
                notifyStatusListeners()
                wakePersistentLinkLoop()
            }
            try { sock.close() } catch (_: Exception) {}
        }
    }

    /**
     * Persistent authenticated outbound E2EE tunnel (`POST /api/v1/pc/tunnel` on port 48212):
     * Yields peacefully whenever PC has already established an inbound `/api/v1/bridge/tunnel`!
     */
    private fun startPersistentPcLinkLoop() {
        if (!linkLoopStarted.compareAndSet(false, true)) return
        executor.execute {
            var backoffMs = 800L
            var lastUdpSweepAtMs = 0L
            while (serviceAlive.get()) {
                val pairing = FolioSecurity.loadPairing(this)
                if (pairing == null) {
                    isPcConnected.set(false)
                    activeTransport.set("Unpaired")
                    notifyStatusListeners()
                    try { Thread.sleep(2_500L) } catch (_: InterruptedException) { break }
                    continue
                }

                // If PC already dialed `/api/v1/bridge/tunnel` to us, wait quietly without opening a duplicate socket!
                val curTunnel = activeTunnelRef.get()
                if (curTunnel != null && !curTunnel.socket.isClosed) {
                    backoffMs = 800L
                    try {
                        synchronized(linkWakeSignal) {
                            linkWakeSignal.wait(3_000L)
                        }
                    } catch (_: InterruptedException) {
                        break
                    }
                    continue
                }

                acquireBriefWakeLock(5_000L)
                val candidates = ArrayList<String>()
                activePcIp.get()?.let { if (it.isNotBlank()) candidates.add(it) }
                for (ip in pairing.laptopLanIps) {
                    if (ip.isNotBlank() && !candidates.contains(ip)) candidates.add(ip)
                }
                pairing.laptopTailscaleIp?.let { if (it.isNotBlank() && !candidates.contains(it)) candidates.add(it) }

                var established = false
                val connected = connectFirstCandidateParallel(candidates, 48212, 2600)
                if (connected != null && serviceAlive.get()) {
                    val (winIp, winSock) = connected
                    if (runPersistentLinkSession(pairing, winIp, winSock)) {
                        established = true
                        backoffMs = 800L
                    }
                }

                val nowElapsed = SystemClock.elapsedRealtime()
                if (!established && serviceAlive.get() && !isPcConnected.get() && nowElapsed - lastUdpSweepAtMs >= 12_000L) {
                    lastUdpSweepAtMs = nowElapsed
                    // Laptop's DHCP IP may have changed (or split across campus /24 pools) — run rate-limited multi-/24 UDP discovery!
                    val refreshed = FolioSecurity.discoverPcViaUdp(this, pairing)
                    if (refreshed != null && serviceAlive.get() && !isPcConnected.get()) {
                        val freshCandidates = ArrayList<String>()
                        activePcIp.get()?.let { if (it.isNotBlank()) freshCandidates.add(it) }
                        for (ip in refreshed.laptopLanIps) {
                            if (ip.isNotBlank() && !freshCandidates.contains(ip)) freshCandidates.add(ip)
                        }
                        refreshed.laptopTailscaleIp?.let {
                            if (it.isNotBlank() && !freshCandidates.contains(it)) freshCandidates.add(it)
                        }
                        val freshConn = connectFirstCandidateParallel(freshCandidates, 48212, 2600)
                        if (freshConn != null && serviceAlive.get()) {
                            val (winIp, winSock) = freshConn
                            if (runPersistentLinkSession(refreshed, winIp, winSock)) {
                                established = true
                                backoffMs = 800L
                            }
                        }
                    }
                }

                if (!established && serviceAlive.get() && !isPcConnected.get()) {
                    val jitterMs = (Math.random() * 400.0).toLong()
                    try {
                        synchronized(linkWakeSignal) {
                            linkWakeSignal.wait(backoffMs + jitterMs)
                        }
                    } catch (_: InterruptedException) {
                        break
                    }
                    backoffMs = (backoffMs * 2).coerceAtMost(15_000L)
                }
            }
            linkLoopStarted.set(false)
        }
    }

    private fun runPersistentLinkSession(
        pairing: FolioSecurity.PairingRecord,
        laptopIp: String,
        preConnectedSocket: Socket? = null
    ): Boolean {
        val (lanIp, tsIp) = FolioSecurity.discoverPhoneIps()
        val tsStr = tsIp ?: ""
        val route = "/api/v1/pc/tunnel"
        val bodyPlain = JSONObject().apply {
            put("lanIp", lanIp)
            put("tailscaleIp", tsStr)
            put("port", PORT)
        }.toString().toByteArray(Charsets.UTF_8)
        val bodyEnc = FolioSecurity.encryptPayload(pairing.masterKeyHex, bodyPlain)
        val ts = System.currentTimeMillis()
        val nonce = FolioSecurity.randomNonceHex()
        val sig = FolioSecurity.signLaptopRequest(pairing, "POST", route, ts, nonce, bodyEnc)

        val sock = preConnectedSocket ?: Socket()
        return try {
            if (preConnectedSocket == null) {
                sock.connect(InetSocketAddress(laptopIp, 48212), 1100)
            }
            sock.keepAlive = true
            sock.tcpNoDelay = true
            sock.soTimeout = 3_500

            val out = sock.getOutputStream()
            val reqHdr = "POST $route HTTP/1.1\r\n" +
                "Host: $laptopIp:48212\r\n" +
                "Content-Length: ${bodyEnc.size}\r\n" +
                "X-Folio-Device-Id: ${pairing.phoneDeviceId}\r\n" +
                "X-Folio-Target-Id: ${pairing.laptopDeviceId}\r\n" +
                "X-Folio-Timestamp: $ts\r\n" +
                "X-Folio-Nonce: $nonce\r\n" +
                "X-Folio-Signature: $sig\r\n" +
                "X-Folio-Encrypted: 1\r\n" +
                "Connection: keep-alive\r\n\r\n"
            out.write(reqHdr.toByteArray(Charsets.UTF_8))
            out.write(bodyEnc)
            out.flush()

            val input = BufferedInputStream(sock.getInputStream())
            val hdrBytes = readHttpHeaders(input) ?: return false
            val hdrStr = String(hdrBytes, Charsets.UTF_8)
            val lines = hdrStr.split("\r\n")
            if (lines.isEmpty() || !lines[0].contains("200")) return false

            var contentLen = 0
            var isEnc = false
            for (i in 1 until lines.size) {
                val colon = lines[i].indexOf(':')
                if (colon > 0) {
                    val k = lines[i].substring(0, colon).trim().lowercase()
                    val v = lines[i].substring(colon + 1).trim()
                    if (k == "content-length") contentLen = v.toIntOrNull() ?: 0
                    if (k == "x-folio-encrypted") isEnc = (v == "1")
                }
            }
            val respRaw = ByteArray(contentLen)
            var got = 0
            while (got < contentLen) {
                val r = input.read(respRaw, got, contentLen - got)
                if (r <= 0) return false
                got += r
            }
            if (contentLen > 0) {
                try {
                    val plain = FolioSecurity.decryptPayload(pairing.masterKeyHex, respRaw, isEnc)
                    val obj = JSONObject(String(plain, Charsets.UTF_8))
                    val newLans = ArrayList<String>()
                    obj.optJSONArray("laptopLanIps")?.let { arr ->
                        for (i in 0 until arr.length()) newLans.add(arr.getString(i))
                    }
                    val newTs = obj.optString("laptopTailscaleIp", "").takeIf { it.isNotBlank() && it != "null" }
                    mergeWinningPcIp(pairing, laptopIp, newLans, newTs)
                } catch (_: Exception) {
                }
            }

            runFramedTunnelSession(pairing, sock, input, out, laptopIp)
            true
        } catch (_: Exception) {
            false
        } finally {
            try { sock.close() } catch (_: Exception) {}
        }
    }

    /**
     * Sends an HMAC-signed `BEACON` to `255.255.255.255`, directed `a.b.c.255`, AND a unicast `/24`
     * burst (`a.b.c.1..254:48213`) so even on KAIST campus Wi-Fi (which drops broadcasts), the PC
     * receives it and replies with `PC_HERE` containing the laptop's current DHCP IP!
     */
    private fun discoverLaptopViaUnicastBeacon(pairing: FolioSecurity.PairingRecord): Boolean {
        val found = FolioSecurity.discoverPcViaUdp(this, pairing) != null
        if (found) {
            wakePersistentLinkLoop()
        }
        return found
    }

    private fun sendRoamingHeartbeatAndBeacon(allowUnicastSweep: Boolean = false) {
        val pairing = FolioSecurity.loadPairing(this) ?: return
        val (lanIp, tsIp) = FolioSecurity.discoverPhoneIps()
        val tsStr = tsIp ?: ""

        // 1. Authenticated UDP Beacon (with optional unicast /24 sweep to bypass campus AP broadcast drop)
        if (allowUnicastSweep) {
            if (discoverLaptopViaUnicastBeacon(pairing)) {
                return
            }
        } else {
            try {
                val mac = Mac.getInstance("HmacSHA256")
                mac.init(SecretKeySpec(FolioSecurity.hexToBytes(pairing.masterKeyHex), "HmacSHA256"))
                val sig = FolioSecurity.bytesToHex(
                    mac.doFinal("BEACON:${pairing.phoneDeviceId}:$lanIp:$tsStr".toByteArray(Charsets.UTF_8))
                )
                val pktJson = JSONObject().apply {
                    put("phoneDeviceId", pairing.phoneDeviceId)
                    put("lanIp", lanIp)
                    put("tailscaleIp", tsStr)
                    put("hmacHex", sig)
                }.toString().toByteArray(Charsets.UTF_8)
                DatagramSocket().use { ds ->
                    ds.broadcast = true
                    ds.send(DatagramPacket(pktJson, pktJson.size, InetAddress.getByName("255.255.255.255"), 48213))
                }
            } catch (_: Exception) {
            }
        }

        // 2. Direct / Tailscale Heartbeat to laptop port 48212
        val candidates = ArrayList<String>()
        candidates.addAll(pairing.laptopLanIps)
        pairing.laptopTailscaleIp?.let { if (it.isNotBlank()) candidates.add(it) }
        val bodyPlain = JSONObject().apply {
            put("lanIp", lanIp)
            put("tailscaleIp", tsStr)
        }.toString().toByteArray(Charsets.UTF_8)
        val bodyEnc = FolioSecurity.encryptPayload(pairing.masterKeyHex, bodyPlain)
        val ts = System.currentTimeMillis()
        val nonce = FolioSecurity.randomNonceHex()
        val route = "/api/v1/pc/heartbeat"
        val sig = FolioSecurity.signLaptopRequest(pairing, "POST", route, ts, nonce, bodyEnc)

        for (ip in candidates) {
            try {
                val conn = (URL("http://$ip:48212$route").openConnection() as HttpURLConnection).apply {
                    connectTimeout = 900
                    readTimeout = 1500
                    requestMethod = "POST"
                    doOutput = true
                    setRequestProperty("X-Folio-Device-Id", pairing.phoneDeviceId)
                    setRequestProperty("X-Folio-Target-Id", pairing.laptopDeviceId)
                    setRequestProperty("X-Folio-Timestamp", ts.toString())
                    setRequestProperty("X-Folio-Nonce", nonce)
                    setRequestProperty("X-Folio-Signature", sig)
                    setRequestProperty("X-Folio-Encrypted", "1")
                }
                conn.outputStream.use { it.write(bodyEnc) }
                if (conn.responseCode == 200) {
                    val isEnc = conn.getHeaderField("X-Folio-Encrypted") == "1"
                    val respBytes = FolioSecurity.decryptPayload(pairing.masterKeyHex, conn.inputStream.readBytes(), isEnc)
                    val obj = JSONObject(String(respBytes, Charsets.UTF_8))
                    val newLans = ArrayList<String>()
                    obj.optJSONArray("laptopLanIps")?.let { arr ->
                        for (i in 0 until arr.length()) newLans.add(arr.getString(i))
                    }
                    val newTs = obj.optString("laptopTailscaleIp", "").takeIf { it.isNotBlank() && it != "null" }
                    mergeWinningPcIp(pairing, ip, newLans, newTs)
                    break
                }
            } catch (_: Exception) {
            }
        }
    }

    private fun buildNotification(): Notification {
        val (lanIp, tsIp) = FolioSecurity.discoverPhoneIps()
        val pairing = FolioSecurity.loadPairing(this)
        val connected = isPcConnected.get()
        val transport = activeTransport.get()
        val pi = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java),
            PendingIntent.FLAG_IMMUTABLE
        )
        val clipPi = PendingIntent.getActivity(
            this,
            102,
            Intent(this, ClipboardPushActivity::class.java).apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP)
            },
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )
        val title = when {
            pairing != null && connected -> "Connected to ${pairing.laptopName}"
            pairing != null -> "Waiting for ${pairing.laptopName}…"
            else -> "Folio Ready to Pair"
        }
        val sub = when {
            pairing != null && connected -> "Encrypted link active via $transport"
            lanIp.isNotEmpty() -> "Wi-Fi $lanIp${if (!tsIp.isNullOrEmpty()) " · Tailscale" else ""}"
            !tsIp.isNullOrEmpty() -> "Tailscale $tsIp"
            else -> "Connect to Wi-Fi or Tailscale"
        }

        val builder = NotificationCompat.Builder(this, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_qs_folio_drive)
            .setContentTitle(title)
            .setContentText(sub)
            .setOngoing(true)
            .setSilent(true)
            .setContentIntent(pi)

        if (FolioSecurity.isNotifClipboardButtonEnabled(this)) {
            builder.addAction(R.drawable.ic_qs_copy_to_pc, "Send Clipboard", clipPi)
        }
        return builder.build()
    }

    private fun startServer() {
        if (!serverLoopStarted.compareAndSet(false, true)) return
        executor.execute {
            while (serviceAlive.get()) {
                try {
                    if (serverSocket != null && !serverSocket!!.isClosed) {
                        Thread.sleep(5000)
                        continue
                    }
                    val ss = ServerSocket()
                    ss.reuseAddress = true
                    ss.bind(InetSocketAddress("0.0.0.0", PORT))
                    serverSocket = ss
                    isRunning.set(true)
                    while (serviceAlive.get() && !ss.isClosed) {
                        val client = ss.accept()
                        executor.execute { handleClient(client) }
                    }
                } catch (_: Exception) {
                    try { serverSocket?.close() } catch (_: Exception) {}
                    serverSocket = null
                    try { Thread.sleep(800) } catch (_: InterruptedException) { break }
                }
            }
            isRunning.set(false)
            serverLoopStarted.set(false)
        }
    }

    private fun handleClient(socket: Socket) {
        socket.use { sock ->
            sock.soTimeout = 25_000
            sock.tcpNoDelay = true
            val input = BufferedInputStream(sock.getInputStream())
            val output = sock.getOutputStream()

            val headerBytes = readHttpHeaders(input) ?: return
            val headerStr = String(headerBytes, Charsets.UTF_8)
            val lines = headerStr.split("\r\n")
            if (lines.isEmpty()) return

            val reqParts = lines[0].split(" ")
            if (reqParts.size < 2) return
            val method = reqParts[0].uppercase()
            val fullTarget = reqParts[1]

            val headers = HashMap<String, String>()
            for (i in 1 until lines.size) {
                val line = lines[i]
                val colon = line.indexOf(':')
                if (colon > 0) {
                    headers[line.substring(0, colon).trim().lowercase()] =
                        line.substring(colon + 1).trim()
                }
            }

            val contentLength = headers["content-length"]?.toIntOrNull() ?: 0
            val rawBody = ByteArray(contentLength)
            var readTotal = 0
            while (readTotal < contentLength) {
                val r = input.read(rawBody, readTotal, contentLength - readTotal)
                if (r <= 0) break
                readTotal += r
            }

            val qIdx = fullTarget.indexOf('?')
            val route = if (qIdx >= 0) fullTarget.substring(0, qIdx) else fullTarget
            val queryStr = if (qIdx >= 0) fullTarget.substring(qIdx + 1) else ""
            val queryParams = parseQuery(queryStr)

            // 1. Direct Pairing Request endpoint
            if (method == "POST" && route == "/api/v1/pair/request") {
                val peerIp = sock.inetAddress?.hostAddress ?: ""
                handleDirectPairRequest(rawBody, peerIp, output)
                return
            }

            // 2. All other endpoints require Zero-Trust Mutual HMAC + Nonce Replay Check
            val pairing = FolioSecurity.loadPairing(this)
            if (pairing == null) {
                PhoneStorageHandlers.writePlainResponse(output, 403, "Forbidden - Phone not paired yet")
                return
            }

            val laptopId = headers["x-folio-device-id"] ?: ""
            val targetId = headers["x-folio-target-id"] ?: ""
            val tsStr = headers["x-folio-timestamp"] ?: ""
            val nonce = headers["x-folio-nonce"] ?: ""
            val sig = headers["x-folio-signature"] ?: ""
            val isEncReq = headers["x-folio-encrypted"] == "1"

            val verified = FolioSecurity.verifySignedRequest(
                pairing,
                laptopId,
                targetId,
                method,
                fullTarget,
                tsStr,
                nonce,
                sig,
                rawBody
            )
            if (!verified) {
                PhoneStorageHandlers.writePlainResponse(output, 401, "Unauthorized - Zero-Trust HMAC Verification Failed")
                return
            }

            val decryptedBody = try {
                FolioSecurity.decryptPayload(pairing.masterKeyHex, rawBody, isEncReq)
            } catch (_: Exception) {
                PhoneStorageHandlers.writePlainResponse(output, 400, "Bad Request - E2EE Decryption Failed")
                return
            }

            try {
                if (route == "/api/v1/bridge/tunnel") {
                    val peerIp = sock.inetAddress?.hostAddress ?: ""
                    handleBridgeTunnel(pairing, sock, input, output, decryptedBody, peerIp)
                } else {
                    PhoneStorageHandlers.dispatchApiRoute(
                        this,
                        pairing,
                        route,
                        queryParams,
                        decryptedBody,
                        output
                    )
                }
            } catch (e: Exception) {
                PhoneStorageHandlers.writePlainResponse(output, 500, e.message ?: "Internal Error")
            }
        }
    }

    private fun handleDirectPairRequest(rawBody: ByteArray, peerIp: String, output: OutputStream) {
        val req = JSONObject(String(rawBody, Charsets.UTF_8))
        val pinCode = req.optString("pinCode", "").trim()
        val expectedPin = FolioSecurity.getOrCreatePinCode(this)
        if (pinCode != expectedPin) {
            PhoneStorageHandlers.writePlainResponse(output, 403, "Invalid 6-digit Pairing PIN")
            return
        }
        val laptopId = req.optString("laptopDeviceId", "folio-pc")
        val laptopName = req.optString("laptopName", "Folio PC")
        val laptopLanIps = ArrayList<String>()
        val lanArr = req.optJSONArray("laptopLanIps")
        if (lanArr != null) {
            for (i in 0 until lanArr.length()) {
                val ip = lanArr.optString(i, "").trim()
                if (ip.isNotEmpty() && !laptopLanIps.contains(ip)) laptopLanIps.add(ip)
            }
        }
        if (peerIp.isNotEmpty() && !peerIp.startsWith("100.")) {
            laptopLanIps.remove(peerIp)
            laptopLanIps.add(0, peerIp)
        }
        val laptopTsIp = req.optString("laptopTailscaleIp", "").takeIf { it.isNotBlank() && it != "null" }
            ?: if (peerIp.startsWith("100.")) peerIp else null

        val baseSecret = req.optString("pairingSecretHex", "").ifEmpty {
            val md = MessageDigest.getInstance("SHA-256")
            FolioSecurity.bytesToHex(md.digest("FOLIO_PIN_PAIR_V1:$pinCode".toByteArray()))
        }
        val phoneId = FolioSecurity.getOrCreatePhoneDeviceId(this)
        val masterKeyHex = FolioSecurity.deriveMutualMasterKey(baseSecret, laptopId, phoneId)
        val rec = FolioSecurity.savePairing(
            this,
            laptopId,
            laptopName,
            masterKeyHex,
            expectedPin,
            laptopLanIps,
            laptopTsIp
        )

        val (lanIp, tsIp) = FolioSecurity.discoverPhoneIps()
        val (total, avail) = PhoneStorageHandlers.getStorageMetrics()

        val resp = JSONObject().apply {
            put("phoneDeviceId", rec.phoneDeviceId)
            put("phoneName", FolioSecurity.deviceModelName())
            put("phoneModel", FolioSecurity.deviceModelName())
            put("lanIp", lanIp)
            put("tailscaleIp", tsIp ?: "")
            put("masterKeyHex", masterKeyHex)
            put("keyFingerprint", rec.keyFingerprint)
            put("totalSpace", total)
            put("availableSpace", avail)
        }
        val bytes = resp.toString().toByteArray(Charsets.UTF_8)
        val hdr = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: ${bytes.size}\r\nConnection: close\r\n\r\n"
        output.write(hdr.toByteArray())
        output.write(bytes)
        output.flush()
        kickNetworkReconnect(force = true)
    }

    private fun handleBridgeTunnel(
        pairing: FolioSecurity.PairingRecord,
        sock: Socket,
        input: InputStream,
        output: OutputStream,
        decryptedBody: ByteArray,
        peerIp: String
    ) {
        try {
            if (decryptedBody.isNotEmpty()) {
                val obj = JSONObject(String(decryptedBody, Charsets.UTF_8))
                val newLans = ArrayList<String>()
                obj.optJSONArray("laptopLanIps")?.let { arr ->
                    for (i in 0 until arr.length()) newLans.add(arr.getString(i))
                }
                val newTs = obj.optString("laptopTailscaleIp", "").takeIf { it.isNotBlank() && it != "null" }
                mergeWinningPcIp(pairing, peerIp, newLans, newTs)
            }
        } catch (_: Exception) {
        }

        val (lanIp, tsIp) = FolioSecurity.discoverPhoneIps()
        val respPlain = JSONObject().apply {
            put("ok", true)
            put("lanIp", lanIp)
            put("tailscaleIp", tsIp ?: "")
        }.toString().toByteArray(Charsets.UTF_8)
        val enc = FolioSecurity.encryptPayload(pairing.masterKeyHex, respPlain)
        val hdr = "HTTP/1.1 200 OK\r\n" +
            "Content-Type: application/json\r\n" +
            "Content-Length: ${enc.size}\r\n" +
            "X-Folio-Encrypted: 1\r\n" +
            "X-Folio-Tunnel: 1\r\n" +
            "Connection: keep-alive\r\n\r\n"
        output.write(hdr.toByteArray(Charsets.UTF_8))
        output.write(enc)
        output.flush()

        runFramedTunnelSession(pairing, sock, input, output, peerIp)
    }

    private fun readHttpHeaders(input: InputStream): ByteArray? {
        val baos = ByteArrayOutputStream(1024)
        var state = 0
        while (baos.size() < 16384) {
            val b = input.read()
            if (b == -1) return null
            baos.write(b)
            state = when {
                state == 0 && b == '\r'.code -> 1
                state == 1 && b == '\n'.code -> 2
                state == 2 && b == '\r'.code -> 3
                state == 3 && b == '\n'.code -> 4
                b == '\r'.code -> 1
                else -> 0
            }
            if (state == 4) return baos.toByteArray()
        }
        return null
    }

    private fun parseQuery(query: String): Map<String, String> {
        if (query.isBlank()) return emptyMap()
        val map = HashMap<String, String>()
        for (part in query.split("&")) {
            val eq = part.indexOf('=')
            if (eq > 0) {
                val k = URLDecoder.decode(part.substring(0, eq), "UTF-8")
                val v = URLDecoder.decode(part.substring(eq + 1), "UTF-8")
                map[k] = v
            }
        }
        return map
    }
}
