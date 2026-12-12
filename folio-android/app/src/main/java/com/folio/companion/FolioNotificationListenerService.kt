package com.folio.companion

import android.app.Notification
import android.app.PendingIntent
import android.app.RemoteInput
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.drawable.BitmapDrawable
import android.graphics.drawable.Drawable
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import android.service.notification.NotificationListenerService
import android.service.notification.StatusBarNotification
import android.util.Base64
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors

/**
 * Full-fidelity E2EE Notification Mirroring Service:
 * Extracts untruncated BIG_TEXT, MessagingStyle chat history, InboxStyle lines,
 * inline images, URLs, OTP codes, and both standard + WearableExtender actions/replies.
 */
class FolioNotificationListenerService : NotificationListenerService() {

    companion object {
        @Volatile
        var instance: FolioNotificationListenerService? = null
        private val activeMap = ConcurrentHashMap<String, StatusBarNotification>()
        private val iconCache = ConcurrentHashMap<String, String>()
        private val lastSentSignature = ConcurrentHashMap<String, String>()
        private val executor = Executors.newSingleThreadExecutor()

        fun isPermissionGranted(ctx: Context): Boolean {
            val flat = Settings.Secure.getString(
                ctx.contentResolver,
                "enabled_notification_listeners"
            ) ?: return false
            return flat.split(":").any { it.contains(ctx.packageName) }
        }

        fun performAction(
            ctx: Context,
            key: String,
            actionIndex: Int,
            source: String,
            replyText: String?
        ): Boolean {
            val sbn = activeMap[key] ?: return false
            val notif = sbn.notification ?: return false
            val action: Notification.Action? = if (source == "wearable") {
                Notification.WearableExtender(notif).actions.getOrNull(actionIndex)
            } else {
                notif.actions?.getOrNull(actionIndex)
            }
            val pi: PendingIntent = action?.actionIntent ?: return false
            return try {
                val remotes = action.remoteInputs
                if (replyText != null && remotes != null && remotes.isNotEmpty()) {
                    val fillIntent = Intent()
                    val results = Bundle()
                    for (ri in remotes) {
                        results.putCharSequence(ri.resultKey, replyText)
                    }
                    RemoteInput.addResultsToIntent(remotes, fillIntent, results)
                    pi.send(ctx, 0, fillIntent)
                } else {
                    pi.send()
                }
                true
            } catch (_: Exception) {
                false
            }
        }

        fun dismissByKey(key: String): Boolean {
            val svc = instance ?: return false
            return try {
                svc.cancelNotification(key)
                activeMap.remove(key)
                true
            } catch (_: Exception) {
                false
            }
        }
    }

    override fun onListenerConnected() {
        super.onListenerConnected()
        instance = this
    }

    override fun onListenerDisconnected() {
        instance = null
        super.onListenerDisconnected()
    }

    override fun onNotificationPosted(sbn: StatusBarNotification?) {
        if (sbn == null) return
        val pkg = sbn.packageName ?: return
        if (pkg == applicationContext.packageName) return

        val notif = sbn.notification ?: return
        // Skip persistent background/media/system status notifications
        if ((notif.flags and Notification.FLAG_ONGOING_EVENT) != 0 ||
            (notif.flags and Notification.FLAG_FOREGROUND_SERVICE) != 0
        ) {
            return
        }

        val extras = notif.extras ?: Bundle.EMPTY
        val isSummary = (notif.flags and Notification.FLAG_GROUP_SUMMARY) != 0
        val groupKey = sbn.groupKey ?: ""
        val hasLines = extras.getCharSequenceArray(Notification.EXTRA_TEXT_LINES)?.isNotEmpty() == true
        val hasMsgs = getParcelableBundleArray(extras, Notification.EXTRA_MESSAGES)?.isNotEmpty() == true
        // Skip empty group summaries that don't carry InboxStyle lines or MessagingStyle messages
        if (isSummary && !hasLines && !hasMsgs) return
        // Also skip group summaries when the app already has individual child notifications in the same group
        if (isSummary) {
            val hasChildInGroup = try {
                activeNotifications?.any { other ->
                    other.key != sbn.key &&
                        other.packageName == pkg &&
                        (other.notification.flags and Notification.FLAG_GROUP_SUMMARY) == 0 &&
                        (groupKey.isEmpty() || other.groupKey == groupKey)
                } == true
            } catch (_: Exception) {
                false
            }
            if (hasChildInGroup) return
        }

        activeMap[sbn.key] = sbn

        val pairing = FolioSecurity.loadPairing(this) ?: return

        val appName = try {
            val ai = packageManager.getApplicationInfo(pkg, 0)
            packageManager.getApplicationLabel(ai).toString()
        } catch (_: Exception) {
            pkg.substringAfterLast('.')
        }

        val convTitle = extras.getCharSequence(Notification.EXTRA_CONVERSATION_TITLE)?.toString()?.trim()
        val rawTitle = extras.getCharSequence(Notification.EXTRA_TITLE)?.toString()?.trim() ?: ""
        val title = if (!convTitle.isNullOrEmpty() && !rawTitle.contains(convTitle)) {
            "$convTitle · $rawTitle".trimEnd(' ', '·')
        } else {
            rawTitle.ifEmpty { appName }
        }

        val bigText = extras.getCharSequence(Notification.EXTRA_BIG_TEXT)?.toString()?.trim()
        val shortText = extras.getCharSequence(Notification.EXTRA_TEXT)?.toString()?.trim()
        val subText = extras.getCharSequence(Notification.EXTRA_SUB_TEXT)?.toString()?.trim()
        val fullText = when {
            !bigText.isNullOrEmpty() && bigText.length >= (shortText?.length ?: 0) -> bigText
            !shortText.isNullOrEmpty() -> shortText
            !subText.isNullOrEmpty() -> subText
            else -> ""
        }

        val messagesArr = JSONArray()
        var latestMsgTimeMs = 0L
        val msgBundles = getParcelableBundleArray(extras, Notification.EXTRA_MESSAGES)
        val combinedTextForParse = StringBuilder().append(title).append('\n').append(fullText)
        if (msgBundles != null) {
            for (b in msgBundles) {
                val sender = extractSender(b)
                val body = b.getCharSequence("text")?.toString()?.trim() ?: ""
                val timeMs = b.getLong("time", sbn.postTime)
                if (body.isNotEmpty()) {
                    if (timeMs > latestMsgTimeMs) latestMsgTimeMs = timeMs
                    messagesArr.put(JSONObject().apply {
                        put("sender", sender)
                        put("text", body)
                        put("timeMs", timeMs)
                    })
                    combinedTextForParse.append('\n').append(body)
                }
            }
        }

        val linesArr = JSONArray()
        extras.getCharSequenceArray(Notification.EXTRA_TEXT_LINES)?.forEach { cs ->
            val line = cs?.toString()?.trim()
            if (!line.isNullOrEmpty()) {
                linesArr.put(line)
                combinedTextForParse.append('\n').append(line)
            }
        }

        val allSearchText = combinedTextForParse.toString()
        if (fullText.isEmpty() && messagesArr.length() == 0 && linesArr.length() == 0) {
            return
        }

        val otpCode = extractOtpCode(allSearchText)
        val effectivePostTimeMs = if (latestMsgTimeMs > 0L) latestMsgTimeMs else sbn.postTime
        val contentSig = "$title|$fullText|${messagesArr}|${linesArr}|${otpCode ?: ""}"
        if (lastSentSignature[sbn.key] == contentSig) {
            return
        }
        lastSentSignature[sbn.key] = contentSig
        val linksArr = JSONArray()
        extractLinks(allSearchText).forEach { linksArr.put(it) }

        val imageB64 = extractImageBase64(extras)
        val avatarB64 = extractAvatarBase64(notif, extras)
        val appIconB64 = iconCache[pkg] ?: extractAppIconBase64(pkg, notif)?.also {
            iconCache[pkg] = it
        }

        val actionsArr = JSONArray()
        val seenActionTitles = HashSet<String>()
        notif.actions?.forEachIndexed { idx, act ->
            val actTitle = act.title?.toString()?.trim()
            if (!actTitle.isNullOrEmpty() && seenActionTitles.add(actTitle.lowercase())) {
                val ri = act.remoteInputs?.firstOrNull()
                actionsArr.put(JSONObject().apply {
                    put("index", idx)
                    put("source", "main")
                    put("title", actTitle)
                    put("hasRemoteInput", ri != null)
                    put("remoteInputLabel", ri?.label?.toString() ?: "Reply")
                })
            }
        }
        Notification.WearableExtender(notif).actions.forEachIndexed { idx, act ->
            val actTitle = act.title?.toString()?.trim()
            if (!actTitle.isNullOrEmpty() && seenActionTitles.add(actTitle.lowercase())) {
                val ri = act.remoteInputs?.firstOrNull()
                actionsArr.put(JSONObject().apply {
                    put("index", idx)
                    put("source", "wearable")
                    put("title", actTitle)
                    put("hasRemoteInput", ri != null)
                    put("remoteInputLabel", ri?.label?.toString() ?: "Reply")
                })
            }
        }

        val payload = JSONObject().apply {
            put("key", sbn.key)
            put("packageName", pkg)
            put("appName", appName)
            put("title", title)
            put("text", fullText)
            put("postTimeMs", effectivePostTimeMs)
            put("isGroupSummary", isSummary)
            put("groupKey", groupKey)
            put("messages", messagesArr)
            put("lines", linesArr)
            put("links", linksArr)
            if (otpCode != null) put("otpCode", otpCode)
            if (imageB64 != null) put("imageBase64", imageB64)
            if (avatarB64 != null) put("avatarBase64", avatarB64)
            if (appIconB64 != null) put("appIconBase64", appIconB64)
            put("actions", actionsArr)
        }.toString().toByteArray(Charsets.UTF_8)

        executor.execute {
            try {
                FolioSecurity.pcSignedRequest(
                    pairing,
                    "POST",
                    "/api/v1/pc/notification",
                    payload,
                    encryptBody = true,
                    ctx = this@FolioNotificationListenerService
                )
            } catch (_: Exception) {
            }
        }
    }

    override fun onNotificationRemoved(sbn: StatusBarNotification?) {
        if (sbn == null) return
        val key = sbn.key
        activeMap.remove(key)
        lastSentSignature.remove(key)
        val pairing = FolioSecurity.loadPairing(this) ?: return
        val payload = JSONObject().put("key", key).toString().toByteArray(Charsets.UTF_8)
        executor.execute {
            try {
                FolioSecurity.pcSignedRequest(
                    pairing,
                    "POST",
                    "/api/v1/pc/notification/removed",
                    payload,
                    encryptBody = true,
                    ctx = this@FolioNotificationListenerService
                )
            } catch (_: Exception) {
            }
        }
    }

    @Suppress("DEPRECATION")
    private fun getParcelableBundleArray(extras: Bundle, key: String): Array<Bundle>? {
        return try {
            val arr = extras.getParcelableArray(key) ?: return null
            arr.mapNotNull { it as? Bundle }.toTypedArray()
        } catch (_: Exception) {
            null
        }
    }

    private fun extractSender(b: Bundle): String {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            try {
                @Suppress("DEPRECATION")
                val p = b.getParcelable<android.app.Person>("sender_person")
                val name = p?.name?.toString()?.trim()
                if (!name.isNullOrEmpty()) return name
            } catch (_: Exception) {
            }
        }
        return b.getCharSequence("sender")?.toString()?.trim() ?: ""
    }

    private fun drawableToBase64Png(drawable: Drawable, size: Int): String? {
        return try {
            val bmp = if (drawable is BitmapDrawable && drawable.bitmap != null) {
                Bitmap.createScaledBitmap(drawable.bitmap, size, size, true)
            } else {
                val b = Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888)
                val canvas = Canvas(b)
                drawable.setBounds(0, 0, size, size)
                drawable.draw(canvas)
                b
            }
            val out = ByteArrayOutputStream()
            bmp.compress(Bitmap.CompressFormat.PNG, 90, out)
            Base64.encodeToString(out.toByteArray(), Base64.NO_WRAP)
        } catch (_: Exception) {
            null
        }
    }

    private fun extractAppIconBase64(pkg: String, notif: Notification): String? {
        try {
            val drawable: Drawable = packageManager.getApplicationIcon(pkg)
            drawableToBase64Png(drawable, 96)?.let { return it }
        } catch (_: Exception) {
        }
        return try {
            val small = notif.smallIcon?.loadDrawable(this) ?: return null
            drawableToBase64Png(small, 72)
        } catch (_: Exception) {
            null
        }
    }

    private fun extractAvatarBase64(notif: Notification, extras: Bundle): String? {
        return try {
            val largeIcon = notif.getLargeIcon()
            val drawable = largeIcon?.loadDrawable(this)
            val bmp: Bitmap? = when {
                drawable is BitmapDrawable && drawable.bitmap != null -> drawable.bitmap
                drawable != null -> {
                    val b = Bitmap.createBitmap(96, 96, Bitmap.Config.ARGB_8888)
                    val c = Canvas(b)
                    drawable.setBounds(0, 0, 96, 96)
                    drawable.draw(c)
                    b
                }
                else -> {
                    @Suppress("DEPRECATION")
                    extras.getParcelable(Notification.EXTRA_LARGE_ICON)
                }
            }
            if (bmp == null || bmp.width <= 0 || bmp.height <= 0) return null
            val scaled = Bitmap.createScaledBitmap(bmp, 96, 96, true)
            val out = ByteArrayOutputStream()
            scaled.compress(Bitmap.CompressFormat.PNG, 90, out)
            Base64.encodeToString(out.toByteArray(), Base64.NO_WRAP)
        } catch (_: Exception) {
            null
        }
    }

    private fun extractImageBase64(extras: Bundle): String? {
        return try {
            @Suppress("DEPRECATION")
            val bmp = extras.getParcelable<Bitmap>(Notification.EXTRA_PICTURE) ?: return null
            val maxDim = maxOf(bmp.width, bmp.height)
            val scaled = if (maxDim > 512) {
                val scale = 512f / maxDim.toFloat()
                Bitmap.createScaledBitmap(
                    bmp,
                    (bmp.width * scale).toInt().coerceAtLeast(1),
                    (bmp.height * scale).toInt().coerceAtLeast(1),
                    true
                )
            } else {
                bmp
            }
            val out = ByteArrayOutputStream()
            scaled.compress(Bitmap.CompressFormat.JPEG, 78, out)
            Base64.encodeToString(out.toByteArray(), Base64.NO_WRAP)
        } catch (_: Exception) {
            null
        }
    }

    private fun extractOtpCode(text: String): String? {
        val lower = text.lowercase()
        val hasOtpContext = listOf(
            "otp", "code", "verif", "pin", "passcode", "auth", "2fa", "login",
            "인증", "확인코드", "보안코드", "비밀번호"
        ).any { lower.contains(it) }
        if (!hasOtpContext) return null
        val m = Regex("""(?<!\d)(\d{4,8})(?!\d)""").find(text) ?: return null
        return m.groupValues[1]
    }

    private fun extractLinks(text: String): List<String> {
        val out = LinkedHashSet<String>()
        val regex = Regex("""https?://[^\s<>"{}|\\^`\[\]]+""")
        for (m in regex.findAll(text)) {
            val cleaned = m.value.trimEnd('.', ',', ')', ']', ';')
            if (cleaned.isNotEmpty()) out.add(cleaned)
            if (out.size >= 5) break
        }
        return out.toList()
    }
}
