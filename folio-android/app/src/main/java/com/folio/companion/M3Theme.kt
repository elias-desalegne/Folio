package com.folio.companion

import android.content.Context
import android.content.res.ColorStateList
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.Button
import android.widget.LinearLayout
import android.widget.TextView
import androidx.appcompat.widget.SwitchCompat
import java.text.DecimalFormat
import java.util.concurrent.atomic.AtomicBoolean

internal object M3 {
    val bg = Color.parseColor("#111315")
    val surface = Color.parseColor("#1B1D21")
    val surfaceHigh = Color.parseColor("#24272D")
    val navBar = Color.parseColor("#16181C")
    val navPill = Color.parseColor("#004A77")
    val primary = Color.parseColor("#A8C7FA")
    val onPrimary = Color.parseColor("#062E6F")
    val tonal = Color.parseColor("#282B32")
    val onTonal = Color.parseColor("#E3E5E8")
    val textPrimary = Color.parseColor("#ECEEF2")
    val textSecondary = Color.parseColor("#B8BDC6")
    val textMuted = Color.parseColor("#828894")
    val greenBg = Color.parseColor("#0F2D20")
    val greenFg = Color.parseColor("#6DD58C")
    val indigoBg = Color.parseColor("#231D3D")
    val indigoFg = Color.parseColor("#C4B5FD")
    val amberBg = Color.parseColor("#332611")
    val amberFg = Color.parseColor("#FCD34D")
    val dangerBg = Color.parseColor("#3A1A1D")
    val dangerFg = Color.parseColor("#F2B8B5")
    val outline = Color.parseColor("#2E323B")
}

internal fun Context.dp(value: Int): Int = (value * resources.displayMetrics.density).toInt()
internal fun Context.dpF(value: Float): Float = value * resources.displayMetrics.density

internal fun Context.makeSurfaceCard(): LinearLayout {
    return LinearLayout(this).apply {
        orientation = LinearLayout.VERTICAL
        background = GradientDrawable().apply {
            setColor(M3.surface)
            cornerRadius = dpF(22f)
            setStroke(dp(1), M3.outline)
        }
        setPadding(dp(18), dp(16), dp(18), dp(16))
        val lp = LinearLayout.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT,
            ViewGroup.LayoutParams.WRAP_CONTENT
        )
        lp.bottomMargin = dp(14)
        layoutParams = lp
    }
}

internal fun Context.addCardTitle(parent: LinearLayout, title: String) {
    parent.addView(TextView(this).apply {
        text = title
        setTextColor(M3.textPrimary)
        textSize = 15f
        typeface = Typeface.create("sans-serif-medium", Typeface.BOLD)
        setPadding(0, 0, 0, dp(10))
    })
}

internal fun Context.addInfoRow(
    parent: LinearLayout,
    label: String,
    value: String,
    highlight: Boolean = false,
    onClick: (() -> Unit)? = null
) {
    val row = LinearLayout(this).apply {
        orientation = LinearLayout.HORIZONTAL
        gravity = Gravity.CENTER_VERTICAL
        setPadding(0, dp(6), 0, dp(6))
        if (onClick != null) {
            setOnClickListener { onClick() }
        }
    }
    row.addView(TextView(this).apply {
        text = label
        setTextColor(M3.textSecondary)
        textSize = 13.5f
        layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
    })
    row.addView(TextView(this).apply {
        text = value
        setTextColor(if (highlight) M3.primary else M3.textPrimary)
        textSize = if (highlight) 16f else 13.5f
        typeface = if (highlight) Typeface.MONOSPACE else Typeface.DEFAULT_BOLD
    })
    parent.addView(row)
}

internal fun Context.addSwitchRow(
    parent: LinearLayout,
    title: String,
    subtitle: String,
    checked: Boolean,
    showDivider: Boolean = true,
    onToggle: (Boolean) -> Unit
) {
    val guarding = AtomicBoolean(false)
    val row = LinearLayout(this).apply {
        orientation = LinearLayout.HORIZONTAL
        gravity = Gravity.CENTER_VERTICAL
        setPadding(0, dp(10), 0, dp(10))
    }
    val textCol = LinearLayout(this).apply {
        orientation = LinearLayout.VERTICAL
        layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f).apply {
            rightMargin = dp(12)
        }
    }
    textCol.addView(TextView(this).apply {
        text = title
        setTextColor(M3.textPrimary)
        textSize = 14f
        typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
    })
    textCol.addView(TextView(this).apply {
        text = subtitle
        setTextColor(M3.textMuted)
        textSize = 12f
        setPadding(0, dp(2), 0, 0)
    })

    val sw = SwitchCompat(this).apply {
        isChecked = checked
        thumbTintList = ColorStateList(
            arrayOf(intArrayOf(android.R.attr.state_checked), intArrayOf()),
            intArrayOf(M3.primary, M3.textSecondary)
        )
        trackTintList = ColorStateList(
            arrayOf(intArrayOf(android.R.attr.state_checked), intArrayOf()),
            intArrayOf(M3.navPill, M3.surfaceHigh)
        )
        setOnCheckedChangeListener { _, isCheckedNow ->
            if (!guarding.get()) {
                onToggle(isCheckedNow)
            }
        }
    }

    row.setOnClickListener {
        guarding.set(true)
        val next = !sw.isChecked
        sw.isChecked = next
        guarding.set(false)
        onToggle(next)
    }

    row.addView(textCol)
    row.addView(sw)
    parent.addView(row)

    if (showDivider) {
        parent.addView(View(this).apply {
            setBackgroundColor(M3.outline)
            layoutParams = LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(1))
        })
    }
}

internal fun Context.makePillButton(
    textStr: String,
    bgColor: Int,
    fgColor: Int,
    topMarginDp: Int = 10,
    onClick: () -> Unit
): Button {
    return Button(this).apply {
        text = textStr
        isAllCaps = false
        setTextColor(fgColor)
        textSize = 14f
        typeface = Typeface.create("sans-serif-medium", Typeface.BOLD)
        background = GradientDrawable().apply {
            setColor(bgColor)
            cornerRadius = dpF(14f)
        }
        setPadding(dp(16), dp(12), dp(16), dp(12))
        val lp = LinearLayout.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT,
            ViewGroup.LayoutParams.WRAP_CONTENT
        )
        lp.topMargin = dp(topMarginDp)
        layoutParams = lp
        setOnClickListener { onClick() }
    }
}

internal fun formatBytes(bytes: Long): String {
    if (bytes <= 0) return "0 B"
    val units = arrayOf("B", "KB", "MB", "GB", "TB")
    val idx = (Math.log10(bytes.toDouble()) / Math.log10(1024.0)).toInt().coerceIn(0, units.size - 1)
    val valNum = bytes / Math.pow(1024.0, idx.toDouble())
    return "${DecimalFormat("#,##0.#").format(valNum)} ${units[idx]}"
}
