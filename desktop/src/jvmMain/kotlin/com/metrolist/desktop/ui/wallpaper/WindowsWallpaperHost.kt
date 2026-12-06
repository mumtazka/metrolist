package com.metrolist.desktop.ui.wallpaper

import com.sun.jna.Native
import com.sun.jna.Pointer
import com.sun.jna.platform.win32.User32
import com.sun.jna.platform.win32.WinDef.DWORDByReference
import com.sun.jna.platform.win32.WinDef.HWND
import com.sun.jna.platform.win32.WinDef.LPARAM
import com.sun.jna.platform.win32.WinDef.RECT
import com.sun.jna.platform.win32.WinDef.WPARAM
import com.sun.jna.platform.win32.WinUser
import java.awt.Window

internal object WindowsWallpaperHost {
    private const val requestWallWorker = 0x052C
    private const val noActivate = 0x08000000
    private const val toolWindow = 0x00000080
    private val bottom = HWND(Pointer.createConstant(1))

    fun attach(window: Window): Boolean {
        val api = User32.INSTANCE
        val host = findWorker(api) ?: return false
        if (!window.isDisplayable) window.addNotify()
        val child = HWND(Native.getWindowPointer(window))
        val style = api.GetWindowLong(child, WinUser.GWL_STYLE)
        val exStyle = api.GetWindowLong(child, WinUser.GWL_EXSTYLE)
        api.SetWindowLong(child, WinUser.GWL_STYLE, (style and WinUser.WS_POPUP.inv()) or WinUser.WS_CHILD)
        api.SetWindowLong(child, WinUser.GWL_EXSTYLE, exStyle or WinUser.WS_EX_TRANSPARENT or noActivate or toolWindow)
        api.SetParent(child, host)
        if (api.GetParent(child) != host) {
            api.SetWindowLong(child, WinUser.GWL_STYLE, style)
            api.SetWindowLong(child, WinUser.GWL_EXSTYLE, exStyle)
            return false
        }
        val rect = RECT()
        return api.GetClientRect(host, rect) &&
            api.SetWindowPos(
                child, bottom, 0, 0, rect.right, rect.bottom,
                WinUser.SWP_NOACTIVATE or WinUser.SWP_FRAMECHANGED,
            )
    }

    private fun findWorker(api: User32): HWND? {
        val progman = api.FindWindow("Progman", null) ?: return null
        fun existingWorker(): HWND? {
            // Raised desktop versions host the wallpaper beneath the icon view in Progman.
            api.FindWindowEx(progman, null, "WorkerW", null)?.let { return it }
            var found: HWND? = null
            api.EnumWindows({ window, _ ->
                if (api.FindWindowEx(window, null, "SHELLDLL_DefView", null) != null) {
                    found = api.FindWindowEx(null, window, "WorkerW", null)
                }
                found == null
            }, null)
            return found
        }
        existingWorker()?.let { return it }
        api.SendMessageTimeout(progman, requestWallWorker, WPARAM(0xD), LPARAM(1), 2, 750, DWORDByReference())
        return existingWorker()
    }
}
