package com.folio.companion

import android.content.Intent
import android.graphics.drawable.Icon
import android.os.Build
import android.service.quicksettings.Tile
import android.service.quicksettings.TileService

class FolioTileService : TileService() {
    override fun onStartListening() {
        super.onStartListening()
        syncTile()
    }

    override fun onClick() {
        super.onClick()
        val svc = Intent(this, FolioDriveService::class.java)
        if (FolioDriveService.isRunning.get()) {
            stopService(svc)
        } else {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                startForegroundService(svc)
            } else {
                startService(svc)
            }
        }
        syncTile()
    }

    private fun syncTile() {
        val tile = qsTile ?: return
        val active = FolioDriveService.isRunning.get()
        tile.state = if (active) Tile.STATE_ACTIVE else Tile.STATE_INACTIVE
        tile.label = if (active) "Folio Drive On" else "Folio Drive Off"
        tile.icon = Icon.createWithResource(this, R.drawable.ic_qs_folio_drive)
        tile.updateTile()
    }
}
