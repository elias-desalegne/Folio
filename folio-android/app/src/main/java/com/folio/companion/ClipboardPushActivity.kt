package com.folio.companion

import android.app.Activity
import android.content.ClipboardManager
import android.content.Context
import android.os.Bundle
import android.util.Base64
import android.widget.Toast
import org.json.JSONObject
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.concurrent.thread

/**
 * Translucent, zero-flash activity that briefly takes window focus (~50ms) when triggered
 * from Folio's notification action or Quick Settings tile so Android 10-14 permits reading
 * ClipboardManager.getPrimaryClip(), then pushes text or image to the PC clipboard and finishes.
 */
class ClipboardPushActivity : Activity() {

    private val handled = AtomicBoolean(false)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        @Suppress("DEPRECATION")
        overridePendingTransition(0, 0)
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (!hasFocus || !handled.compareAndSet(false, true)) return

        val pairing = FolioSecurity.loadPairing(this)
        if (pairing == null) {
            Toast.makeText(this, "Pair with your PC in Folio first", Toast.LENGTH_SHORT).show()
            finishSilently()
            return
        }

        val cm = getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
        val clip = cm.primaryClip
        if (clip == null || clip.itemCount == 0) {
            Toast.makeText(this, "Clipboard is empty", Toast.LENGTH_SHORT).show()
            finishSilently()
            return
        }

        val item = clip.getItemAt(0)
        val mimeDesc = clip.description
        val isImageUri = item.uri != null && (0 until mimeDesc.mimeTypeCount).any {
            mimeDesc.getMimeType(it).startsWith("image/")
        }

        if (isImageUri && item.uri != null) {
            val uri = item.uri!!
            Toast.makeText(this, "Sending clipboard image to ${pairing.laptopName}…", Toast.LENGTH_SHORT).show()
            thread {
                try {
                    val bytes = contentResolver.openInputStream(uri)?.use { it.readBytes() }
                    if (bytes == null || bytes.isEmpty()) {
                        runOnUiThread {
                            Toast.makeText(this, "Couldn't read clipboard image", Toast.LENGTH_SHORT).show()
                            finishSilently()
                        }
                        return@thread
                    }
                    val b64 = Base64.encodeToString(bytes, Base64.NO_WRAP)
                    val body = JSONObject().apply {
                        put("type", "image")
                        put("filename", "Clipboard_${System.currentTimeMillis()}.png")
                        put("dataBase64", b64)
                    }.toString().toByteArray(Charsets.UTF_8)
                    FolioSecurity.pcSignedRequest(pairing, "POST", "/api/v1/pc/clipboard", body, encryptBody = true, ctx = this@ClipboardPushActivity)
                    runOnUiThread {
                        Toast.makeText(this, "Image copied to ${pairing.laptopName} clipboard", Toast.LENGTH_SHORT).show()
                        finishSilently()
                    }
                } catch (e: Exception) {
                    runOnUiThread {
                        Toast.makeText(this, "Couldn't reach ${pairing.laptopName}", Toast.LENGTH_SHORT).show()
                        finishSilently()
                    }
                }
            }
            return
        }

        val text = item.coerceToText(this)?.toString()
        if (text.isNullOrEmpty()) {
            Toast.makeText(this, "Clipboard has no text or image", Toast.LENGTH_SHORT).show()
            finishSilently()
            return
        }

        val preview = if (text.length > 35) text.take(35) + "…" else text
        thread {
            try {
                val body = JSONObject().apply {
                    put("type", "text")
                    put("text", text)
                }.toString().toByteArray(Charsets.UTF_8)
                FolioSecurity.pcSignedRequest(pairing, "POST", "/api/v1/pc/clipboard", body, encryptBody = true, ctx = this@ClipboardPushActivity)
                runOnUiThread {
                    Toast.makeText(this, "Copied to ${pairing.laptopName}: \"$preview\"", Toast.LENGTH_SHORT).show()
                    finishSilently()
                }
            } catch (e: Exception) {
                runOnUiThread {
                    Toast.makeText(this, "Couldn't reach ${pairing.laptopName}", Toast.LENGTH_SHORT).show()
                    finishSilently()
                }
            }
        }
    }

    private fun finishSilently() {
        finish()
        @Suppress("DEPRECATION")
        overridePendingTransition(0, 0)
    }
}
