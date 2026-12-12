package com.folio.companion

import android.content.Context
import android.database.ContentObserver
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.provider.MediaStore
import org.json.JSONObject
import java.util.concurrent.ExecutorService
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Watches Android MediaStore for newly captured screenshots and pushes them
 * over the E2EE bridge to the paired PC clipboard automatically.
 */
internal class ScreenshotSyncObserver(
    private val context: Context,
    private val executor: ExecutorService,
    private val isAlive: () -> Boolean
) {
    private var contentObserver: ContentObserver? = null
    @Volatile
    private var lastObservedScreenshotId: Long = 0L
    private val syncInFlight = AtomicBoolean(false)

    fun register() {
        try {
            lastObservedScreenshotId = queryLatestScreenshotId()
            val observer = object : ContentObserver(Handler(Looper.getMainLooper())) {
                override fun onChange(selfChange: Boolean, uri: Uri?) {
                    super.onChange(selfChange, uri)
                    if (!isAlive()) return
                    checkAndSyncNewScreenshot()
                }
            }
            contentObserver = observer
            context.contentResolver.registerContentObserver(
                MediaStore.Images.Media.EXTERNAL_CONTENT_URI,
                true,
                observer
            )
        } catch (_: Exception) {
        }
    }

    fun unregister() {
        try {
            contentObserver?.let {
                context.contentResolver.unregisterContentObserver(it)
            }
            contentObserver = null
        } catch (_: Exception) {
        }
    }

    private fun isScreenshotEntry(fullPath: String?, relPath: String?, name: String?): Boolean {
        val combined = "${fullPath ?: ""} ${relPath ?: ""} ${name ?: ""}".lowercase()
        return combined.contains("screenshot") ||
            combined.contains("screen_shot") ||
            combined.contains("스크린샷")
    }

    private fun queryLatestScreenshotId(): Long {
        return try {
            val cols = ArrayList<String>().apply {
                add(MediaStore.Images.Media._ID)
                add(MediaStore.Images.Media.DATA)
                add(MediaStore.Images.Media.DISPLAY_NAME)
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                    add(MediaStore.Images.Media.RELATIVE_PATH)
                }
            }
            val sortOrder = "${MediaStore.Images.Media._ID} DESC"
            context.contentResolver.query(
                MediaStore.Images.Media.EXTERNAL_CONTENT_URI,
                cols.toTypedArray(),
                null,
                null,
                sortOrder
            )?.use { cursor ->
                val idCol = cursor.getColumnIndexOrThrow(MediaStore.Images.Media._ID)
                val dataCol = cursor.getColumnIndex(MediaStore.Images.Media.DATA)
                val nameCol = cursor.getColumnIndex(MediaStore.Images.Media.DISPLAY_NAME)
                val relCol = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                    cursor.getColumnIndex(MediaStore.Images.Media.RELATIVE_PATH)
                } else -1
                var count = 0
                while (cursor.moveToNext() && count < 25) {
                    count++
                    val fullPath = if (dataCol >= 0) cursor.getString(dataCol) else null
                    val name = if (nameCol >= 0) cursor.getString(nameCol) else null
                    val relPath = if (relCol >= 0) cursor.getString(relCol) else null
                    if (isScreenshotEntry(fullPath, relPath, name)) {
                        return cursor.getLong(idCol)
                    }
                }
            }
            0L
        } catch (_: Exception) {
            0L
        }
    }

    private fun checkAndSyncNewScreenshot() {
        if (!FolioSecurity.isAutoScreenshotSyncEnabled(context)) return
        val pairing = FolioSecurity.loadPairing(context) ?: return
        if (!syncInFlight.compareAndSet(false, true)) return

        executor.execute {
            try {
                val cols = ArrayList<String>().apply {
                    add(MediaStore.Images.Media._ID)
                    add(MediaStore.Images.Media.DATA)
                    add(MediaStore.Images.Media.DISPLAY_NAME)
                    add(MediaStore.Images.Media.SIZE)
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                        add(MediaStore.Images.Media.RELATIVE_PATH)
                        add(MediaStore.Images.Media.IS_PENDING)
                    }
                }
                val sortOrder = "${MediaStore.Images.Media._ID} DESC"

                for (attempt in 0 until 6) {
                    if (!isAlive()) break
                    Thread.sleep(if (attempt == 0) 500L else 450L)

                    var foundPending = false
                    var synced = false

                    context.contentResolver.query(
                        MediaStore.Images.Media.EXTERNAL_CONTENT_URI,
                        cols.toTypedArray(),
                        null,
                        null,
                        sortOrder
                    )?.use { cursor ->
                        val idCol = cursor.getColumnIndexOrThrow(MediaStore.Images.Media._ID)
                        val dataCol = cursor.getColumnIndex(MediaStore.Images.Media.DATA)
                        val nameCol = cursor.getColumnIndex(MediaStore.Images.Media.DISPLAY_NAME)
                        val sizeCol = cursor.getColumnIndex(MediaStore.Images.Media.SIZE)
                        val relCol = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                            cursor.getColumnIndex(MediaStore.Images.Media.RELATIVE_PATH)
                        } else -1
                        val pendCol = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                            cursor.getColumnIndex(MediaStore.Images.Media.IS_PENDING)
                        } else -1

                        var checked = 0
                        while (cursor.moveToNext() && checked < 10) {
                            checked++
                            val id = cursor.getLong(idCol)
                            if (id <= lastObservedScreenshotId) break

                            val fullPath = if (dataCol >= 0) cursor.getString(dataCol) else null
                            val name = if (nameCol >= 0) cursor.getString(nameCol) else "Screenshot.png"
                            val relPath = if (relCol >= 0) cursor.getString(relCol) else null
                            val size = if (sizeCol >= 0) cursor.getLong(sizeCol) else 0L
                            val isPending = if (pendCol >= 0) cursor.getInt(pendCol) != 0 else false

                            if (isScreenshotEntry(fullPath, relPath, name)) {
                                if (isPending || size <= 0L) {
                                    foundPending = true
                                    break
                                }
                                val imageUri = Uri.withAppendedPath(
                                    MediaStore.Images.Media.EXTERNAL_CONTENT_URI,
                                    id.toString()
                                )
                                val bytes = context.contentResolver.openInputStream(imageUri)?.use { it.readBytes() }
                                if (bytes != null && bytes.isNotEmpty()) {
                                    lastObservedScreenshotId = id
                                    syncScreenshotToPcClipboard(pairing, name ?: "Screenshot.png", bytes)
                                    synced = true
                                } else {
                                    foundPending = true
                                }
                                break
                            }
                        }
                    }

                    if (synced || !foundPending) break
                }
            } catch (_: Exception) {
            } finally {
                syncInFlight.set(false)
            }
        }
    }

    private fun syncScreenshotToPcClipboard(
        pairing: FolioSecurity.PairingRecord,
        filename: String,
        bytes: ByteArray
    ) {
        try {
            val route = "/api/v1/pc/clipboard"
            val b64 = android.util.Base64.encodeToString(bytes, android.util.Base64.NO_WRAP)
            val json = JSONObject().apply {
                put("type", "image")
                put("filename", filename)
                put("dataBase64", b64)
            }.toString().toByteArray(Charsets.UTF_8)
            FolioSecurity.pcSignedRequest(pairing, "POST", route, json, encryptBody = true, ctx = context)
        } catch (_: Exception) {
        }
    }
}
