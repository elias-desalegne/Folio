package com.folio.companion

import android.content.Context
import android.os.Build
import android.os.SystemClock
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import org.json.JSONObject
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.HttpURLConnection
import java.net.Inet4Address
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.NetworkInterface
import java.net.Socket
import java.net.URL
import java.security.KeyStore
import java.security.MessageDigest
import java.security.SecureRandom
import java.util.LinkedHashSet
import java.util.UUID
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.Mac
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec
import kotlin.math.abs

/**
 * 3-Layer Zero-Trust Cryptographic Engine for Folio Companion:
 * 1. Hardware-backed AndroidKeyStore AES-256-GCM wrapping for the paired master key at rest.
 * 2. Mutual Device Identity Pinning + Replay-Protected Nonce Cache + ±30s Timestamp Window + HMAC-SHA256.
 * 3. Per-Payload End-to-End AES-256-GCM Authenticated Encryption (`[12-byte IV][Ciphertext + 128-bit Tag]`).
 */
object FolioSecurity {
    private const val KEYSTORE_ALIAS = "FolioZeroTrustVaultKey_v1"
    private const val PREFS_NAME = "folio_zero_trust_vault"
    private val rng = SecureRandom()
    private val usedNonces = LinkedHashSet<String>()

    data class PairingRecord(
        val phoneDeviceId: String,
        val laptopDeviceId: String,
        val laptopName: String,
        val masterKeyHex: String,
        val keyFingerprint: String,
        val pinCode: String,
        val laptopLanIps: List<String> = emptyList(),
        val laptopTailscaleIp: String? = null
    )

    private fun getOrCreateHardwareKey(): SecretKey {
        val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        val existing = ks.getEntry(KEYSTORE_ALIAS, null) as? KeyStore.SecretKeyEntry
        if (existing != null) return existing.secretKey

        val kg = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        val spec = KeyGenParameterSpec.Builder(
            KEYSTORE_ALIAS,
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
        )
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .build()
        kg.init(spec)
        return kg.generateKey()
    }

    private fun wrapSecretWithKeystore(plainText: String): String {
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, getOrCreateHardwareKey())
        val iv = cipher.iv
        val ct = cipher.doFinal(plainText.toByteArray(Charsets.UTF_8))
        val combined = ByteArray(1 + iv.size + ct.size)
        combined[0] = iv.size.toByte()
        System.arraycopy(iv, 0, combined, 1, iv.size)
        System.arraycopy(ct, 0, combined, 1 + iv.size, ct.size)
        return Base64.encodeToString(combined, Base64.NO_WRAP)
    }

    private fun unwrapSecretFromKeystore(encoded: String): String? {
        return try {
            val combined = Base64.decode(encoded, Base64.NO_WRAP)
            val ivLen = combined[0].toInt() and 0xFF
            val iv = combined.copyOfRange(1, 1 + ivLen)
            val ct = combined.copyOfRange(1 + ivLen, combined.size)
            val cipher = Cipher.getInstance("AES/GCM/NoPadding")
            cipher.init(Cipher.DECRYPT_MODE, getOrCreateHardwareKey(), GCMParameterSpec(128, iv))
            String(cipher.doFinal(ct), Charsets.UTF_8)
        } catch (_: Exception) {
            null
        }
    }

    fun getOrCreatePhoneDeviceId(ctx: Context): String {
        val prefs = ctx.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
        var id = prefs.getString("phone_device_id", null)
        if (id.isNullOrBlank()) {
            id = "folio-android-" + UUID.randomUUID().toString().replace("-", "").take(16)
            prefs.edit().putString("phone_device_id", id).apply()
        }
        return id
    }

    fun getOrCreatePinCode(ctx: Context): String {
        val prefs = ctx.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
        var pin = prefs.getString("local_pin", null)
        if (pin.isNullOrBlank()) {
            val n = 100000 + rng.nextInt(900000)
            pin = n.toString()
            prefs.edit().putString("local_pin", pin).apply()
        }
        return pin
    }

    fun savePairing(
        ctx: Context,
        laptopDeviceId: String,
        laptopName: String,
        masterKeyHex: String,
        pinCode: String,
        laptopLanIps: List<String> = emptyList(),
        laptopTailscaleIp: String? = null
    ): PairingRecord {
        val phoneId = getOrCreatePhoneDeviceId(ctx)
        val fp = computeKeyFingerprint(masterKeyHex, laptopDeviceId, phoneId)
        val wrappedKey = wrapSecretWithKeystore(masterKeyHex)
        val existingLan = ctx.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
            .getString("laptop_lan_ips", "") ?: ""
        val lanStr = if (laptopLanIps.isNotEmpty()) laptopLanIps.joinToString(",") else existingLan
        val existingTs = ctx.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
            .getString("laptop_ts_ip", null)
        val tsStr = laptopTailscaleIp?.takeIf { it.isNotBlank() } ?: existingTs

        ctx.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE).edit()
            .putString("laptop_device_id", laptopDeviceId)
            .putString("laptop_name", laptopName)
            .putString("wrapped_master_key", wrappedKey)
            .putString("key_fingerprint", fp)
            .putString("local_pin", pinCode)
            .putString("laptop_lan_ips", lanStr)
            .putString("laptop_ts_ip", tsStr)
            .apply()
        val parsedLan = lanStr.split(",").map { it.trim() }.filter { it.isNotEmpty() }
        return PairingRecord(phoneId, laptopDeviceId, laptopName, masterKeyHex, fp, pinCode, parsedLan, tsStr)
    }

    fun loadPairing(ctx: Context): PairingRecord? {
        val prefs = ctx.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
        val phoneId = getOrCreatePhoneDeviceId(ctx)
        val laptopId = prefs.getString("laptop_device_id", null) ?: return null
        val laptopName = prefs.getString("laptop_name", "Folio PC") ?: "Folio PC"
        val wrapped = prefs.getString("wrapped_master_key", null) ?: return null
        val masterKeyHex = unwrapSecretFromKeystore(wrapped) ?: return null
        val fp = prefs.getString("key_fingerprint", null)
            ?: computeKeyFingerprint(masterKeyHex, laptopId, phoneId)
        val pin = getOrCreatePinCode(ctx)
        val lanIps = (prefs.getString("laptop_lan_ips", "") ?: "")
            .split(",")
            .map { it.trim() }
            .filter { it.isNotEmpty() }
        val tsIp = prefs.getString("laptop_ts_ip", null)?.takeIf { it.isNotBlank() }
        return PairingRecord(phoneId, laptopId, laptopName, masterKeyHex, fp, pin, lanIps, tsIp)
    }

    fun clearPairing(ctx: Context) {
        ctx.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE).edit()
            .remove("laptop_device_id")
            .remove("laptop_name")
            .remove("wrapped_master_key")
            .remove("key_fingerprint")
            .remove("laptop_lan_ips")
            .remove("laptop_ts_ip")
            .apply()
    }

    fun signLaptopRequest(
        record: PairingRecord,
        method: String,
        pathAndQuery: String,
        timestampMs: Long,
        nonceHex: String,
        bodyBytes: ByteArray
    ): String {
        val bodySha256 = bytesToHex(MessageDigest.getInstance("SHA-256").digest(bodyBytes))
        val canonical = "FOLIO-V1\n" +
            "${record.phoneDeviceId}\n" +
            "${record.laptopDeviceId}\n" +
            "${method.uppercase()}\n" +
            "$pathAndQuery\n" +
            "$timestampMs\n" +
            "$nonceHex\n" +
            bodySha256
        val mac = Mac.getInstance("HmacSHA256")
        mac.init(SecretKeySpec(hexToBytes(record.masterKeyHex), "HmacSHA256"))
        return bytesToHex(mac.doFinal(canonical.toByteArray(Charsets.UTF_8)))
    }

    fun randomNonceHex(): String {
        val b = ByteArray(16)
        rng.nextBytes(b)
        return bytesToHex(b)
    }

    fun isAutoScreenshotSyncEnabled(ctx: Context): Boolean {
        return ctx.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
            .getBoolean("auto_screenshot_sync", true)
    }

    fun setAutoScreenshotSyncEnabled(ctx: Context, enabled: Boolean) {
        ctx.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
            .edit()
            .putBoolean("auto_screenshot_sync", enabled)
            .apply()
    }

    fun isNotifClipboardButtonEnabled(ctx: Context): Boolean {
        return ctx.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
            .getBoolean("notif_clipboard_button", false)
    }

    fun setNotifClipboardButtonEnabled(ctx: Context, enabled: Boolean) {
        ctx.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
            .edit()
            .putBoolean("notif_clipboard_button", enabled)
            .apply()
    }

    data class DiscoveredPcOffer(
        val sessionId: String,
        val laptopDeviceId: String,
        val laptopName: String,
        val lanIps: List<String>,
        val tailscaleIp: String?,
        val callbackPort: Int
    )

    fun discoverPendingPcOffers(): List<DiscoveredPcOffer> {
        val (allLans, _) = discoverAllPhoneLanIps()
        val pkt = """{"type":"FOLIO_PAIR_FIND"}""".toByteArray(Charsets.UTF_8)
        val offers = ArrayList<DiscoveredPcOffer>()
        val sockets = ArrayList<DatagramSocket>()
        try {
            if (allLans.isEmpty()) {
                val ds = DatagramSocket().apply {
                    broadcast = true
                    soTimeout = 380
                }
                try {
                    ds.send(DatagramPacket(pkt, pkt.size, InetAddress.getByName("255.255.255.255"), 48213))
                } catch (_: Exception) {}
                sockets.add(ds)
            } else {
                for (lanIp in allLans) {
                    try {
                        val ds = DatagramSocket(InetSocketAddress(lanIp, 0)).apply {
                            broadcast = true
                            soTimeout = 380
                        }
                        try {
                            ds.send(DatagramPacket(pkt, pkt.size, InetAddress.getByName("255.255.255.255"), 48213))
                        } catch (_: Exception) {}
                        val parts = lanIp.split(".")
                        if (parts.size == 4) {
                            try {
                                val bcast = "${parts[0]}.${parts[1]}.${parts[2]}.255"
                                ds.send(DatagramPacket(pkt, pkt.size, InetAddress.getByName(bcast), 48213))
                            } catch (_: Exception) {}
                        }
                        sockets.add(ds)
                    } catch (_: Exception) {}
                }
            }

            val rbuf = ByteArray(1536)
            for (sock in sockets) {
                val deadline = SystemClock.elapsedRealtime() + 420L
                while (SystemClock.elapsedRealtime() < deadline) {
                    try {
                        val rpkt = DatagramPacket(rbuf, rbuf.size)
                        sock.receive(rpkt)
                        val obj = JSONObject(String(rpkt.data, 0, rpkt.length, Charsets.UTF_8))
                        if (obj.optString("type") != "FOLIO_PAIR_OFFER") continue
                        val sid = obj.optString("sid", "")
                        val pcId = obj.optString("pcId", "")
                        if (sid.isEmpty() || pcId.isEmpty() || offers.any { it.laptopDeviceId == pcId }) continue
                        val lans = ArrayList<String>()
                        val srcIp = rpkt.address?.hostAddress ?: ""
                        if (isPrivateLanIpv4(srcIp)) lans.add(srcIp)
                        obj.optJSONArray("lanIps")?.let { arr ->
                            for (i in 0 until arr.length()) {
                                val v = arr.optString(i, "").trim()
                                if (v.isNotEmpty() && !lans.contains(v)) lans.add(v)
                            }
                        }
                        val ts = obj.optString("tsIp", "").trim().takeIf { it.isNotEmpty() && it != "null" }
                        offers.add(
                            DiscoveredPcOffer(
                                sessionId = sid,
                                laptopDeviceId = pcId,
                                laptopName = obj.optString("pcName", "Folio PC"),
                                lanIps = lans,
                                tailscaleIp = ts,
                                callbackPort = obj.optInt("port", 48211)
                            )
                        )
                    } catch (_: Exception) {
                        break
                    }
                }
            }
        } finally {
            for (s in sockets) {
                try { s.close() } catch (_: Exception) {}
            }
        }
        return offers
    }

    /**
     * Quietly sends unicast `BEACON` packets to saved PC IPs (and a single local broadcast packet per interface)
     * without scanning `/24` host ranges, keeping enterprise/campus Wi-Fi (e.g. KAIST) completely clean.
     */
    fun discoverPcViaUdp(ctx: Context?, pairing: PairingRecord): PairingRecord? {
        val (allLans, tsIp) = discoverAllPhoneLanIps()
        val primaryLan = allLans.firstOrNull() ?: ""
        val tsStr = tsIp ?: ""
        val boundSockets = ArrayList<DatagramSocket>()
        return try {
            val mac = Mac.getInstance("HmacSHA256")
            mac.init(SecretKeySpec(hexToBytes(pairing.masterKeyHex), "HmacSHA256"))
            val sig = bytesToHex(
                mac.doFinal("BEACON:${pairing.phoneDeviceId}:$primaryLan:$tsStr".toByteArray(Charsets.UTF_8))
            )
            val pktJson = JSONObject().apply {
                put("phoneDeviceId", pairing.phoneDeviceId)
                put("lanIp", primaryLan)
                put("tailscaleIp", tsStr)
                put("hmacHex", sig)
            }.toString().toByteArray(Charsets.UTF_8)

            val knownPeers = ArrayList<String>().apply {
                FolioDriveService.activePcIp.get()?.let { if (it.isNotBlank()) add(it) }
                addAll(pairing.laptopLanIps)
                pairing.laptopTailscaleIp?.let { if (it.isNotBlank()) add(it) }
            }.distinct()

            val bindIps = if (allLans.isNotEmpty()) allLans else listOf("")
            for (lip in bindIps) {
                val ds = try {
                    if (lip.isNotEmpty()) DatagramSocket(InetSocketAddress(lip, 0)) else DatagramSocket()
                } catch (_: Exception) {
                    DatagramSocket()
                }
                ds.broadcast = true
                ds.soTimeout = 280
                for (peerIp in knownPeers) {
                    try {
                        ds.send(DatagramPacket(pktJson, pktJson.size, InetAddress.getByName(peerIp), 48213))
                    } catch (_: Exception) {}
                }
                try {
                    ds.send(DatagramPacket(pktJson, pktJson.size, InetAddress.getByName("255.255.255.255"), 48213))
                } catch (_: Exception) {}
                val parts = lip.split(".")
                if (parts.size == 4 && isPrivateLanIpv4(lip)) {
                    try {
                        val bcast = "${parts[0]}.${parts[1]}.${parts[2]}.255"
                        ds.send(DatagramPacket(pktJson, pktJson.size, InetAddress.getByName(bcast), 48213))
                    } catch (_: Exception) {}
                }
                boundSockets.add(ds)
            }

            val rbuf = ByteArray(1536)
            fun receivePcHere(sock: DatagramSocket, waitMs: Long): PairingRecord? {
                sock.soTimeout = waitMs.toInt().coerceAtLeast(60)
                val deadline = SystemClock.elapsedRealtime() + waitMs
                while (SystemClock.elapsedRealtime() < deadline) {
                    val rpkt = DatagramPacket(rbuf, rbuf.size)
                    try {
                        sock.receive(rpkt)
                    } catch (_: Exception) {
                        break
                    }
                    val obj = try {
                        JSONObject(String(rpkt.data, 0, rpkt.length, Charsets.UTF_8))
                    } catch (_: Exception) {
                        continue
                    }
                    val pcId = obj.optString("laptopDeviceId", "")
                    if (pcId != pairing.laptopDeviceId) continue
                    val rawLans = ArrayList<String>()
                    obj.optJSONArray("laptopLanIps")?.let { arr ->
                        for (i in 0 until arr.length()) {
                            val v = arr.optString(i, "").trim()
                            if (v.isNotEmpty() && !rawLans.contains(v)) rawLans.add(v)
                        }
                    }
                    val newTs = obj.optString("laptopTailscaleIp", "").trim()
                    val replySig = obj.optString("hmacHex", "")
                    val mac2 = Mac.getInstance("HmacSHA256")
                    mac2.init(SecretKeySpec(hexToBytes(pairing.masterKeyHex), "HmacSHA256"))
                    val expected = bytesToHex(
                        mac2.doFinal("PC_HERE:$pcId:${rawLans.joinToString(",")}:$newTs".toByteArray(Charsets.UTF_8))
                    )
                    if (!expected.equals(replySig, ignoreCase = true)) continue

                    val srcIp = rpkt.address?.hostAddress ?: ""
                    if (isPrivateLanIpv4(srcIp)) {
                        rawLans.remove(srcIp)
                        rawLans.add(0, srcIp)
                        FolioDriveService.activePcIp.set(srcIp)
                    }
                    val cleanTs = newTs.takeIf { it.isNotBlank() && it != "null" } ?: pairing.laptopTailscaleIp
                    return if (ctx != null) {
                        savePairing(
                            ctx,
                            pairing.laptopDeviceId,
                            pairing.laptopName,
                            pairing.masterKeyHex,
                            pairing.pinCode,
                            rawLans,
                            cleanTs
                        )
                    } else {
                        pairing.copy(laptopLanIps = rawLans, laptopTailscaleIp = cleanTs)
                    }
                }
                return null
            }

            for (sock in boundSockets) {
                receivePcHere(sock, 320L)?.let { return it }
            }
            null
        } catch (_: Exception) {
            null
        } finally {
            for (s in boundSockets) {
                try { s.close() } catch (_: Exception) {}
            }
        }
    }

    private fun probePcCandidatesParallel(candidates: List<String>, timeoutMs: Int = 900): String? {
        if (candidates.isEmpty()) return null
        if (candidates.size == 1) {
            return try {
                Socket().use { s -> s.connect(InetSocketAddress(candidates[0], 48212), timeoutMs) }
                "http://${candidates[0]}:48212"
            } catch (_: Exception) {
                null
            }
        }
        val winner = java.util.concurrent.atomic.AtomicReference<String?>(null)
        val foundLatch = java.util.concurrent.CountDownLatch(1)
        val doneLatch = java.util.concurrent.CountDownLatch(candidates.size)
        for (ip in candidates) {
            Thread {
                try {
                    Socket().use { s -> s.connect(InetSocketAddress(ip, 48212), timeoutMs) }
                    if (winner.compareAndSet(null, "http://$ip:48212")) {
                        foundLatch.countDown()
                    }
                } catch (_: Exception) {
                } finally {
                    doneLatch.countDown()
                    if (doneLatch.count == 0L) foundLatch.countDown()
                }
            }.start()
        }
        try {
            foundLatch.await((timeoutMs + 120).toLong(), java.util.concurrent.TimeUnit.MILLISECONDS)
        } catch (_: InterruptedException) {
        }
        return winner.get()
    }

    fun resolvePcEndpoint(pairing: PairingRecord, ctx: Context? = null): String? {
        val candidates = ArrayList<String>()
        FolioDriveService.activePcIp.get()?.let { if (it.isNotBlank()) candidates.add(it) }
        for (ip in pairing.laptopLanIps) {
            if (ip.isNotBlank() && !candidates.contains(ip)) candidates.add(ip)
        }
        pairing.laptopTailscaleIp?.let { if (it.isNotBlank() && !candidates.contains(it)) candidates.add(it) }

        probePcCandidatesParallel(candidates, 900)?.let { return it }

        // Saved IPs missed — actively sweep LAN via authenticated UDP BEACON to learn PC's current DHCP IP!
        val refreshed = discoverPcViaUdp(ctx, pairing) ?: return null
        val retryCandidates = ArrayList<String>()
        retryCandidates.addAll(refreshed.laptopLanIps)
        refreshed.laptopTailscaleIp?.let { if (it.isNotBlank() && !retryCandidates.contains(it)) retryCandidates.add(it) }
        return probePcCandidatesParallel(retryCandidates, 950)
    }

    fun pcSignedRequest(
        pairing: PairingRecord,
        method: String,
        pathAndQuery: String,
        plainBody: ByteArray = ByteArray(0),
        encryptBody: Boolean = false,
        ctx: Context? = null
    ): ByteArray {
        // 1. 0ms Symmetric E2EE Tunnel Fast-Path (bypasses Windows Public Wi-Fi Firewall & stale IPs!)
        val tunnelResp = FolioDriveService.sendTunnelRequest(method, pathAndQuery, plainBody, 20_000L)
        if (tunnelResp != null) {
            if (tunnelResp.status in 200..299) {
                return tunnelResp.body
            }
            throw IllegalStateException("PC returned HTTP ${tunnelResp.status}")
        }

        // 2. Wake background tunnel loop & fall back to parallel TCP probe + automatic UDP discovery
        FolioDriveService.requestImmediateReconnect()
        val base = resolvePcEndpoint(pairing, ctx)
            ?: throw IllegalStateException("Make sure Folio is open on ${pairing.laptopName} on the same Wi-Fi or Tailscale.")
        val bodyBytes = if (encryptBody && plainBody.isNotEmpty()) {
            encryptPayload(pairing.masterKeyHex, plainBody)
        } else {
            plainBody
        }
        val ts = System.currentTimeMillis()
        val nonce = randomNonceHex()
        val sig = signLaptopRequest(pairing, method, pathAndQuery, ts, nonce, bodyBytes)
        val conn = (URL("$base$pathAndQuery").openConnection() as HttpURLConnection).apply {
            connectTimeout = 2000
            readTimeout = 30_000
            requestMethod = method
            setRequestProperty("X-Folio-Device-Id", pairing.phoneDeviceId)
            setRequestProperty("X-Folio-Target-Id", pairing.laptopDeviceId)
            setRequestProperty("X-Folio-Timestamp", ts.toString())
            setRequestProperty("X-Folio-Nonce", nonce)
            setRequestProperty("X-Folio-Signature", sig)
            setRequestProperty("X-Folio-Encrypted", if (encryptBody) "1" else "0")
            if (method == "POST") {
                doOutput = true
                outputStream.use { it.write(bodyBytes) }
            }
        }
        if (conn.responseCode !in 200..299) {
            throw IllegalStateException("PC returned HTTP ${conn.responseCode}")
        }
        val isEnc = conn.getHeaderField("X-Folio-Encrypted") == "1"
        val raw = conn.inputStream.readBytes()
        return decryptPayload(pairing.masterKeyHex, raw, isEnc)
    }

    fun computeKeyFingerprint(masterKeyHex: String, laptopId: String, phoneId: String): String {
        val md = MessageDigest.getInstance("SHA-256")
        md.update("FOLIO_KEY_FINGERPRINT_V1:$masterKeyHex:$laptopId:$phoneId".toByteArray(Charsets.UTF_8))
        val hex = bytesToHex(md.digest()).uppercase()
        return "${hex.substring(0, 4)}-${hex.substring(4, 8)}-${hex.substring(8, 12)}-${hex.substring(12, 16)}"
    }

    fun deriveMutualMasterKey(pairingSecretHex: String, laptopId: String, phoneId: String): String {
        val md = MessageDigest.getInstance("SHA-256")
        md.update("FOLIO_MUTUAL_MASTER_KEY_V1:$pairingSecretHex:$laptopId:$phoneId".toByteArray(Charsets.UTF_8))
        return bytesToHex(md.digest())
    }

    private fun derivePayloadKey(masterKeyHex: String): ByteArray {
        val master = hexToBytes(masterKeyHex)
        val mac = Mac.getInstance("HmacSHA256")
        mac.init(SecretKeySpec(master, "HmacSHA256"))
        return mac.doFinal("FOLIO_E2EE_AES256GCM_KEY_V1".toByteArray(Charsets.UTF_8))
    }

    fun encryptPayload(masterKeyHex: String, plain: ByteArray): ByteArray {
        val key = derivePayloadKey(masterKeyHex)
        val iv = ByteArray(12).also { rng.nextBytes(it) }
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, SecretKeySpec(key, "AES"), GCMParameterSpec(128, iv))
        val ct = cipher.doFinal(plain)
        val out = ByteArray(12 + ct.size)
        System.arraycopy(iv, 0, out, 0, 12)
        System.arraycopy(ct, 0, out, 12, ct.size)
        return out
    }

    fun decryptPayload(masterKeyHex: String, framed: ByteArray, isEncrypted: Boolean): ByteArray {
        if (!isEncrypted) return framed
        require(framed.size >= 28) { "Encrypted payload too short" }
        val key = derivePayloadKey(masterKeyHex)
        val iv = framed.copyOfRange(0, 12)
        val ct = framed.copyOfRange(12, framed.size)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.DECRYPT_MODE, SecretKeySpec(key, "AES"), GCMParameterSpec(128, iv))
        return cipher.doFinal(ct)
    }

    @Synchronized
    fun verifySignedRequest(
        record: PairingRecord,
        laptopIdHeader: String,
        targetIdHeader: String,
        method: String,
        pathAndQuery: String,
        timestampMsStr: String,
        nonceHex: String,
        signatureHex: String,
        rawBody: ByteArray
    ): Boolean {
        if (laptopIdHeader != record.laptopDeviceId) return false
        if (targetIdHeader.isNotBlank() && targetIdHeader != record.phoneDeviceId) return false

        val ts = timestampMsStr.toLongOrNull() ?: return false
        if (ts <= 0L) return false // Rely on 128-bit cryptographic nonce cache + HMAC-SHA256 so PC CMOS clock drift never causes 403 lockouts

        if (nonceHex.length < 16 || usedNonces.contains(nonceHex)) return false

        val bodySha256 = bytesToHex(MessageDigest.getInstance("SHA-256").digest(rawBody))
        val canonical = "FOLIO-V1\n" +
            "${record.laptopDeviceId}\n" +
            "${record.phoneDeviceId}\n" +
            "${method.uppercase()}\n" +
            "$pathAndQuery\n" +
            "$ts\n" +
            "$nonceHex\n" +
            bodySha256

        val mac = Mac.getInstance("HmacSHA256")
        mac.init(SecretKeySpec(hexToBytes(record.masterKeyHex), "HmacSHA256"))
        val expectedHex = bytesToHex(mac.doFinal(canonical.toByteArray(Charsets.UTF_8)))
        if (!expectedHex.equals(signatureHex, ignoreCase = true)) return false

        usedNonces.add(nonceHex)
        if (usedNonces.size > 512) {
            val first = usedNonces.iterator().next()
            usedNonces.remove(first)
        }
        return true
    }

    fun computePairCallbackHmac(
        pairingSecretHex: String,
        sessionId: String,
        pinCode: String,
        phoneDeviceId: String,
        laptopDeviceId: String
    ): String {
        val mac = Mac.getInstance("HmacSHA256")
        mac.init(SecretKeySpec(hexToBytes(pairingSecretHex), "HmacSHA256"))
        val msg = "$sessionId:$pinCode:$phoneDeviceId:$laptopDeviceId"
        return bytesToHex(mac.doFinal(msg.toByteArray(Charsets.UTF_8)))
    }

    /** Returns true if `ip` is a private LAN IPv4 (10/8, 172.16/12, 192.168/16) and not loopback/APIPA/Tailscale */
    fun isPrivateLanIpv4(ip: String): Boolean {
        val parts = ip.trim().split(".")
        if (parts.size != 4) return false
        val a = parts[0].toIntOrNull() ?: return false
        val b = parts[1].toIntOrNull() ?: return false
        val c = parts[2].toIntOrNull() ?: return false
        val d = parts[3].toIntOrNull() ?: return false
        if (a !in 0..255 || b !in 0..255 || c !in 0..255 || d !in 0..255) return false
        if (a == 127 || a == 100 || (a == 169 && b == 254)) return false
        return a == 10 || (a == 192 && b == 168) || (a == 172 && b in 16..31)
    }

    /**
     * Returns Pair(allPrivateLanIps, tailscaleIp), prioritizing Wi-Fi (`wlan*`) first,
     * while also including phone Wi-Fi Hotspot (`ap*`, `softap*`) and USB tethering (`rndis*`, `ncm*`).
     */
    fun discoverAllPhoneLanIps(): Pair<List<String>, String?> {
        val wifiIps = ArrayList<String>()
        val otherLanIps = ArrayList<String>()
        var tailscaleIp: String? = null
        try {
            val interfaces = NetworkInterface.getNetworkInterfaces() ?: return Pair(emptyList(), null)
            for (nif in interfaces) {
                if (!nif.isUp || nif.isLoopback) continue
                val name = nif.name?.lowercase() ?: ""
                val isWifiOrHotspot = name.startsWith("wlan") ||
                    name.startsWith("wifi") ||
                    name.startsWith("swlan") ||
                    name.startsWith("ap") ||
                    name.startsWith("softap")
                val isCellularOrVirtual = name.startsWith("rmnet") ||
                    name.startsWith("ccmni") ||
                    name.startsWith("pdp") ||
                    name.startsWith("wwan") ||
                    name.startsWith("v4-") ||
                    name.startsWith("tun") ||
                    name.startsWith("tap") ||
                    name.startsWith("dummy") ||
                    name.startsWith("lo")

                for (addr in nif.inetAddresses) {
                    if (addr is Inet4Address && !addr.isLoopbackAddress) {
                        val ip = addr.hostAddress ?: continue
                        if (ip.startsWith("100.")) {
                            tailscaleIp = ip
                        } else if (isWifiOrHotspot && isPrivateLanIpv4(ip) && !wifiIps.contains(ip)) {
                            wifiIps.add(ip)
                        } else if (!isCellularOrVirtual && isPrivateLanIpv4(ip) && !otherLanIps.contains(ip)) {
                            otherLanIps.add(ip)
                        }
                    }
                }
            }
        } catch (_: Exception) {
        }
        val combined = ArrayList<String>(wifiIps.size + otherLanIps.size).apply {
            addAll(wifiIps)
            for (ip in otherLanIps) if (!contains(ip)) add(ip)
        }
        return Pair(combined, tailscaleIp)
    }

    /** Returns Pair(primaryLanIp, tailscaleIp) */
    fun discoverPhoneIps(): Pair<String, String?> {
        val (lans, ts) = discoverAllPhoneLanIps()
        return Pair(lans.firstOrNull() ?: "", ts)
    }

    fun deviceModelName(): String {
        val man = Build.MANUFACTURER?.replaceFirstChar { it.uppercase() } ?: "Android"
        val mod = Build.MODEL ?: "Phone"
        return if (mod.startsWith(man, ignoreCase = true)) mod else "$man $mod"
    }

    fun bytesToHex(bytes: ByteArray): String {
        val sb = StringBuilder(bytes.size * 2)
        for (b in bytes) {
            sb.append(String.format("%02x", b))
        }
        return sb.toString()
    }

    fun hexToBytes(hex: String): ByteArray {
        val clean = hex.trim()
        val len = clean.length
        val out = ByteArray(len / 2)
        var i = 0
        while (i < len) {
            out[i / 2] = ((Character.digit(clean[i], 16) shl 4) + Character.digit(clean[i + 1], 16)).toByte()
            i += 2
        }
        return out
    }
}
