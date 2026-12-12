package com.folio.companion

import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.media.MediaScannerConnection
import android.media.ThumbnailUtils
import android.os.Build
import android.os.Environment
import android.os.StatFs
import android.provider.MediaStore
import android.util.Size
import android.webkit.MimeTypeMap
import androidx.core.app.NotificationCompat
import androidx.core.content.FileProvider
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.OutputStream

/**
 * Handles encrypted status, media, filesystem, notification action/dismiss,
 * and app update HTTP endpoints for the phone server.
 */
internal object PhoneStorageHandlers {

    internal class TunnelCapture {
        var status: Int = 200
        var body: ByteArray = ByteArray(0)
    }

    private val tunnelCapture = ThreadLocal<TunnelCapture?>()
    private val dummyOutput = object : OutputStream() {
        override fun write(b: Int) {}
        override fun write(b: ByteArray, off: Int, len: Int) {}
    }

    fun dispatchForTunnel(
        ctx: Context,
        pairing: FolioSecurity.PairingRecord,
        route: String,
        queryParams: Map<String, String>,
        decryptedBody: ByteArray
    ): Pair<Int, ByteArray> {
        val cap = TunnelCapture()
        tunnelCapture.set(cap)
        return try {
            dispatchApiRoute(ctx, pairing, route, queryParams, decryptedBody, dummyOutput)
            Pair(cap.status, cap.body)
        } catch (e: Exception) {
            Pair(500, (e.message ?: "Internal Error").toByteArray(Charsets.UTF_8))
        } finally {
            tunnelCapture.remove()
        }
    }

    fun dispatchApiRoute(
        ctx: Context,
        pairing: FolioSecurity.PairingRecord,
        route: String,
        queryParams: Map<String, String>,
        decryptedBody: ByteArray,
        output: OutputStream
    ) {
        when (route) {
            "/api/v1/status" -> handleStatus(pairing, output)
            "/api/v1/media/photos" -> {
                val sinceMs = queryParams["since"]?.toLongOrNull() ?: 0L
                handleMediaPhotos(ctx, pairing, sinceMs, output)
            }
            "/api/v1/media/thumb" -> {
                val relPath = queryParams["path"] ?: ""
                handleMediaThumb(pairing, relPath, output)
            }
            "/api/v1/fs/list" -> {
                val relPath = queryParams["path"] ?: ""
                handleFsList(pairing, relPath, output)
            }
            "/api/v1/fs/search" -> {
                val rootRel = queryParams["root"] ?: ""
                val q = queryParams["q"] ?: ""
                val limit = queryParams["limit"]?.toIntOrNull() ?: 250
                handleFsSearch(pairing, rootRel, q, limit, output)
            }
            "/api/v1/fs/download" -> {
                val relPath = queryParams["path"] ?: ""
                handleFsDownload(pairing, relPath, output)
            }
            "/api/v1/fs/upload" -> {
                val relPath = queryParams["path"] ?: ""
                handleFsUpload(ctx, pairing, relPath, decryptedBody, output)
            }
            "/api/v1/fs/mkdir" -> handleFsMkdir(pairing, decryptedBody, output)
            "/api/v1/fs/rename" -> handleFsRename(ctx, pairing, decryptedBody, output)
            "/api/v1/fs/copy" -> handleFsCopy(ctx, pairing, decryptedBody, output)
            "/api/v1/fs/delete" -> handleFsDelete(ctx, pairing, decryptedBody, output)
            "/api/v1/notifications/action" -> handleNotificationAction(ctx, pairing, decryptedBody, output)
            "/api/v1/notifications/dismiss" -> handleNotificationDismiss(pairing, decryptedBody, output)
            "/api/v1/app/update" -> handleAppUpdate(ctx, pairing, decryptedBody, output)
            else -> writePlainResponse(output, 404, "Not Found")
        }
    }

    fun handleStatus(pairing: FolioSecurity.PairingRecord, output: OutputStream) {
        val (lanIp, tsIp) = FolioSecurity.discoverPhoneIps()
        val (total, avail) = getStorageMetrics()
        val json = JSONObject().apply {
            put("deviceId", pairing.phoneDeviceId)
            put("deviceName", FolioSecurity.deviceModelName())
            put("deviceModel", FolioSecurity.deviceModelName())
            put("totalSpace", total)
            put("availableSpace", avail)
            put("photoCount", 0)
            put("lanIp", lanIp)
            put("tailscaleIp", tsIp ?: "")
        }
        writeEncryptedResponse(pairing, output, "application/json", json.toString().toByteArray(Charsets.UTF_8))
    }

    fun handleMediaPhotos(
        ctx: Context,
        pairing: FolioSecurity.PairingRecord,
        sinceMs: Long,
        output: OutputStream
    ) {
        val rootPath = Environment.getExternalStorageDirectory().absolutePath
        val arr = JSONArray()
        val uri = MediaStore.Files.getContentUri("external")
        val projection = arrayOf(
            MediaStore.Files.FileColumns._ID,
            MediaStore.Files.FileColumns.DISPLAY_NAME,
            MediaStore.Files.FileColumns.DATA,
            MediaStore.Files.FileColumns.SIZE,
            MediaStore.Files.FileColumns.DATE_MODIFIED,
            MediaStore.Files.FileColumns.DATE_ADDED,
            MediaStore.Files.FileColumns.MIME_TYPE,
            MediaStore.Files.FileColumns.MEDIA_TYPE
        )
        val sinceSec = if (sinceMs > 1000L) (sinceMs / 1000L) else 0L
        val selection = "(${MediaStore.Files.FileColumns.MEDIA_TYPE}=? OR ${MediaStore.Files.FileColumns.MEDIA_TYPE}=?) AND ${MediaStore.Files.FileColumns.DATE_MODIFIED}>=?"
        val selectionArgs = arrayOf(
            MediaStore.Files.FileColumns.MEDIA_TYPE_IMAGE.toString(),
            MediaStore.Files.FileColumns.MEDIA_TYPE_VIDEO.toString(),
            sinceSec.toString()
        )
        val sortOrder = "${MediaStore.Files.FileColumns.DATE_MODIFIED} DESC"

        ctx.contentResolver.query(uri, projection, selection, selectionArgs, sortOrder)?.use { cursor ->
            val idCol = cursor.getColumnIndexOrThrow(MediaStore.Files.FileColumns._ID)
            val nameCol = cursor.getColumnIndexOrThrow(MediaStore.Files.FileColumns.DISPLAY_NAME)
            val dataCol = cursor.getColumnIndexOrThrow(MediaStore.Files.FileColumns.DATA)
            val sizeCol = cursor.getColumnIndexOrThrow(MediaStore.Files.FileColumns.SIZE)
            val modCol = cursor.getColumnIndexOrThrow(MediaStore.Files.FileColumns.DATE_MODIFIED)
            val addCol = cursor.getColumnIndexOrThrow(MediaStore.Files.FileColumns.DATE_ADDED)
            val mimeCol = cursor.getColumnIndexOrThrow(MediaStore.Files.FileColumns.MIME_TYPE)

            var count = 0
            while (cursor.moveToNext() && count < 5000) {
                val fullPath = cursor.getString(dataCol) ?: continue
                val relPath = fullPath.removePrefix(rootPath).trimStart('/')
                val name = cursor.getString(nameCol) ?: File(fullPath).name
                val size = cursor.getLong(sizeCol)
                val modMs = cursor.getLong(modCol) * 1000L
                val addMs = cursor.getLong(addCol) * 1000L
                val mime = cursor.getString(mimeCol) ?: "image/jpeg"
                val id = cursor.getLong(idCol)

                val item = JSONObject().apply {
                    put("name", name)
                    put("remotePath", relPath)
                    put("isDir", false)
                    put("isHidden", name.startsWith("."))
                    put("size", size)
                    put("modifiedMs", modMs)
                    put("createdMs", if (addMs > 0) addMs else modMs)
                    put("mimeType", mime)
                    put("mediaId", id)
                }
                arr.put(item)
                count++
            }
        }
        writeEncryptedResponse(pairing, output, "application/json", arr.toString().toByteArray(Charsets.UTF_8))
    }

    fun handleMediaThumb(
        pairing: FolioSecurity.PairingRecord,
        relPath: String,
        output: OutputStream
    ) {
        val file = resolveSafeFile(relPath)
        if (!file.exists() || !file.isFile) {
            writePlainResponse(output, 404, "Not Found")
            return
        }
        val ext = file.extension.lowercase()
        val isVideo = ext in setOf("mp4", "mkv", "mov", "webm", "m4v", "avi")
        val bmp: Bitmap? = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            if (isVideo) {
                ThumbnailUtils.createVideoThumbnail(file, Size(256, 256), null)
            } else {
                ThumbnailUtils.createImageThumbnail(file, Size(256, 256), null)
            }
        } else {
            val opts = BitmapFactory.Options().apply { inSampleSize = 4 }
            BitmapFactory.decodeFile(file.absolutePath, opts)
        }

        if (bmp == null) {
            writePlainResponse(output, 404, "Could not decode thumbnail")
            return
        }
        val baos = ByteArrayOutputStream(16384)
        @Suppress("DEPRECATION")
        val fmt = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            Bitmap.CompressFormat.WEBP_LOSSY
        } else {
            Bitmap.CompressFormat.WEBP
        }
        bmp.compress(fmt, 80, baos)
        bmp.recycle()
        writeEncryptedResponse(pairing, output, "image/webp", baos.toByteArray())
    }

    fun handleFsList(
        pairing: FolioSecurity.PairingRecord,
        relPath: String,
        output: OutputStream
    ) {
        val root = Environment.getExternalStorageDirectory()
        val dir = resolveSafeFile(relPath)
        if (!dir.exists() || !dir.isDirectory) {
            writePlainResponse(output, 404, "Directory not found")
            return
        }
        val arr = JSONArray()
        val children = dir.listFiles() ?: emptyArray()
        for (f in children) {
            val rel = f.absolutePath.removePrefix(root.absolutePath).trimStart('/')
            val obj = JSONObject().apply {
                put("name", f.name)
                put("remotePath", rel)
                put("isDir", f.isDirectory)
                put("isHidden", f.isHidden || f.name.startsWith("."))
                put("size", if (f.isDirectory) 0L else f.length())
                put("modifiedMs", f.lastModified())
                put("createdMs", f.lastModified())
            }
            arr.put(obj)
        }
        writeEncryptedResponse(pairing, output, "application/json", arr.toString().toByteArray(Charsets.UTF_8))
    }

    fun handleFsSearch(
        pairing: FolioSecurity.PairingRecord,
        rootRel: String,
        query: String,
        limit: Int,
        output: OutputStream
    ) {
        val rootStorage = Environment.getExternalStorageDirectory()
        val startDir = resolveSafeFile(rootRel)
        val q = query.lowercase()
        val arr = JSONArray()

        fun walk(dir: File, depth: Int) {
            if (depth > 6 || arr.length() >= limit) return
            val list = dir.listFiles() ?: return
            for (f in list) {
                if (arr.length() >= limit) return
                if (f.name.lowercase().contains(q)) {
                    val rel = f.absolutePath.removePrefix(rootStorage.absolutePath).trimStart('/')
                    arr.put(JSONObject().apply {
                        put("name", f.name)
                        put("remotePath", rel)
                        put("isDir", f.isDirectory)
                        put("isHidden", f.name.startsWith("."))
                        put("size", if (f.isDirectory) 0L else f.length())
                        put("modifiedMs", f.lastModified())
                        put("createdMs", f.lastModified())
                    })
                }
                if (f.isDirectory && !f.name.startsWith(".")) {
                    walk(f, depth + 1)
                }
            }
        }
        if (startDir.exists()) walk(startDir, 0)
        writeEncryptedResponse(pairing, output, "application/json", arr.toString().toByteArray(Charsets.UTF_8))
    }

    fun handleFsDownload(
        pairing: FolioSecurity.PairingRecord,
        relPath: String,
        output: OutputStream
    ) {
        val file = resolveSafeFile(relPath)
        if (!file.exists() || !file.isFile) {
            writePlainResponse(output, 404, "File not found")
            return
        }
        if (file.length() > 60L * 1024L * 1024L) {
            writePlainResponse(output, 413, "File exceeds 60 MB single-frame limit")
            return
        }
        val bytes = file.readBytes()
        writeEncryptedResponse(pairing, output, "application/octet-stream", bytes)
    }

    fun handleFsUpload(
        ctx: Context,
        pairing: FolioSecurity.PairingRecord,
        relPath: String,
        fileBytes: ByteArray,
        output: OutputStream
    ) {
        val target = resolveSafeFile(relPath)
        target.parentFile?.mkdirs()
        target.writeBytes(fileBytes)
        MediaScannerConnection.scanFile(ctx, arrayOf(target.absolutePath), null, null)
        notifyFileReceived(ctx, pairing.laptopName, target)
        val ok = JSONObject().put("ok", true).toString().toByteArray(Charsets.UTF_8)
        writeEncryptedResponse(pairing, output, "application/json", ok)
    }

    fun handleAppUpdate(
        ctx: Context,
        pairing: FolioSecurity.PairingRecord,
        apkBytes: ByteArray,
        output: OutputStream
    ) {
        val apkFile = File(ctx.cacheDir, "FolioCompanion-update.apk")
        apkFile.writeBytes(apkBytes)
        val ok = JSONObject().put("ok", true).toString().toByteArray(Charsets.UTF_8)
        writeEncryptedResponse(pairing, output, "application/json", ok)

        try {
            val uri = FileProvider.getUriForFile(ctx, "${ctx.packageName}.fileprovider", apkFile)
            val installIntent = Intent(Intent.ACTION_VIEW).apply {
                setDataAndType(uri, "application/vnd.android.package-archive")
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_GRANT_READ_URI_PERMISSION)
            }
            val pi = PendingIntent.getActivity(ctx, 2002, installIntent, PendingIntent.FLAG_IMMUTABLE)
            val nm = ctx.getSystemService(NotificationManager::class.java)
            val notif = NotificationCompat.Builder(ctx, FolioDriveService.TRANSFER_CHANNEL_ID)
                .setSmallIcon(android.R.drawable.stat_sys_download_done)
                .setContentTitle("Folio Update Ready")
                .setContentText("Tap to install the latest Folio app from ${pairing.laptopName}")
                .setAutoCancel(true)
                .setContentIntent(pi)
                .build()
            nm.notify(2002, notif)
            ctx.startActivity(installIntent)
        } catch (_: Exception) {
        }
    }

    private fun notifyFileReceived(ctx: Context, laptopName: String, file: File) {
        if (file.length() == 0L) return
        try {
            val uri = FileProvider.getUriForFile(ctx, "${ctx.packageName}.fileprovider", file)
            val ext = file.extension.lowercase()
            val mime = MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext) ?: "*/*"
            val openIntent = Intent(Intent.ACTION_VIEW).apply {
                setDataAndType(uri, mime)
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_GRANT_READ_URI_PERMISSION)
            }
            val pi = PendingIntent.getActivity(
                ctx,
                file.name.hashCode(),
                openIntent,
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
            )
            val nm = ctx.getSystemService(NotificationManager::class.java)
            val notif = NotificationCompat.Builder(ctx, FolioDriveService.TRANSFER_CHANNEL_ID)
                .setSmallIcon(android.R.drawable.stat_sys_download_done)
                .setContentTitle("Received from $laptopName")
                .setContentText("${file.name} • Tap to open")
                .setAutoCancel(true)
                .setContentIntent(pi)
                .build()
            nm.notify((System.currentTimeMillis() and 0x7FFF).toInt(), notif)
        } catch (_: Exception) {
        }
    }

    fun handleNotificationAction(
        ctx: Context,
        pairing: FolioSecurity.PairingRecord,
        body: ByteArray,
        output: OutputStream
    ) {
        val obj = JSONObject(String(body, Charsets.UTF_8))
        val key = obj.optString("key", "")
        val actionIndex = obj.optInt("actionIndex", 0)
        val source = obj.optString("source", "main")
        val replyText = if (obj.has("replyText") && !obj.isNull("replyText")) obj.getString("replyText") else null
        val ok = FolioNotificationListenerService.performAction(ctx, key, actionIndex, source, replyText)
        val resp = JSONObject().put("ok", ok).toString().toByteArray(Charsets.UTF_8)
        writeEncryptedResponse(pairing, output, "application/json", resp)
    }

    fun handleNotificationDismiss(
        pairing: FolioSecurity.PairingRecord,
        body: ByteArray,
        output: OutputStream
    ) {
        val obj = JSONObject(String(body, Charsets.UTF_8))
        val key = obj.optString("key", "")
        val ok = FolioNotificationListenerService.dismissByKey(key)
        val resp = JSONObject().put("ok", ok).toString().toByteArray(Charsets.UTF_8)
        writeEncryptedResponse(pairing, output, "application/json", resp)
    }

    fun handleFsMkdir(
        pairing: FolioSecurity.PairingRecord,
        body: ByteArray,
        output: OutputStream
    ) {
        val obj = JSONObject(String(body, Charsets.UTF_8))
        val target = resolveSafeFile(obj.getString("path"))
        target.mkdirs()
        val ok = JSONObject().put("ok", true).toString().toByteArray(Charsets.UTF_8)
        writeEncryptedResponse(pairing, output, "application/json", ok)
    }

    fun handleFsRename(
        ctx: Context,
        pairing: FolioSecurity.PairingRecord,
        body: ByteArray,
        output: OutputStream
    ) {
        val obj = JSONObject(String(body, Charsets.UTF_8))
        val from = resolveSafeFile(obj.getString("from"))
        val to = resolveSafeFile(obj.getString("to"))
        to.parentFile?.mkdirs()
        from.renameTo(to)
        MediaScannerConnection.scanFile(ctx, arrayOf(from.absolutePath, to.absolutePath), null, null)
        val ok = JSONObject().put("ok", true).toString().toByteArray(Charsets.UTF_8)
        writeEncryptedResponse(pairing, output, "application/json", ok)
    }

    fun handleFsCopy(
        ctx: Context,
        pairing: FolioSecurity.PairingRecord,
        body: ByteArray,
        output: OutputStream
    ) {
        val obj = JSONObject(String(body, Charsets.UTF_8))
        val from = resolveSafeFile(obj.getString("from"))
        val to = resolveSafeFile(obj.getString("to"))
        from.copyRecursively(to, overwrite = true)
        MediaScannerConnection.scanFile(ctx, arrayOf(to.absolutePath), null, null)
        val ok = JSONObject().put("ok", true).toString().toByteArray(Charsets.UTF_8)
        writeEncryptedResponse(pairing, output, "application/json", ok)
    }

    fun handleFsDelete(
        ctx: Context,
        pairing: FolioSecurity.PairingRecord,
        body: ByteArray,
        output: OutputStream
    ) {
        val obj = JSONObject(String(body, Charsets.UTF_8))
        val paths = obj.getJSONArray("paths")
        for (i in 0 until paths.length()) {
            val target = resolveSafeFile(paths.getString(i))
            if (target.exists()) {
                target.deleteRecursively()
                MediaScannerConnection.scanFile(ctx, arrayOf(target.absolutePath), null, null)
            }
        }
        val ok = JSONObject().put("ok", true).toString().toByteArray(Charsets.UTF_8)
        writeEncryptedResponse(pairing, output, "application/json", ok)
    }

    fun resolveSafeFile(relPath: String): File {
        val root = Environment.getExternalStorageDirectory().canonicalFile
        val clean = relPath.trim().trimStart('/')
        val candidate = if (clean.isEmpty()) root else File(root, clean).canonicalFile
        require(candidate.path.startsWith(root.path)) { "Path traversal blocked" }
        return candidate
    }

    fun getStorageMetrics(): Pair<Long, Long> {
        return try {
            val stat = StatFs(Environment.getExternalStorageDirectory().path)
            Pair(stat.totalBytes, stat.availableBytes)
        } catch (_: Exception) {
            Pair(128_000_000_000L, 64_000_000_000L)
        }
    }

    fun writeEncryptedResponse(
        pairing: FolioSecurity.PairingRecord,
        output: OutputStream,
        contentType: String,
        plainPayload: ByteArray
    ) {
        val cap = tunnelCapture.get()
        if (cap != null) {
            cap.status = 200
            cap.body = plainPayload
            return
        }
        val encrypted = FolioSecurity.encryptPayload(pairing.masterKeyHex, plainPayload)
        val header = "HTTP/1.1 200 OK\r\n" +
            "Content-Type: $contentType\r\n" +
            "Content-Length: ${encrypted.size}\r\n" +
            "X-Folio-Encrypted: 1\r\n" +
            "Connection: close\r\n\r\n"
        output.write(header.toByteArray(Charsets.UTF_8))
        output.write(encrypted)
        output.flush()
    }

    fun writePlainResponse(output: OutputStream, status: Int, msg: String) {
        val cap = tunnelCapture.get()
        if (cap != null) {
            cap.status = status
            cap.body = msg.toByteArray(Charsets.UTF_8)
            return
        }
        val bytes = msg.toByteArray(Charsets.UTF_8)
        val hdr = "HTTP/1.1 $status $msg\r\nContent-Type: text/plain\r\nContent-Length: ${bytes.size}\r\nConnection: close\r\n\r\n"
        output.write(hdr.toByteArray(Charsets.UTF_8))
        output.write(bytes)
        output.flush()
    }
}
