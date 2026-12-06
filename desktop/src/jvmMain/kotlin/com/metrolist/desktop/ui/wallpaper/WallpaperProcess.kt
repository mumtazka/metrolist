package com.metrolist.desktop.ui.wallpaper

internal fun Process.terminateOnShutdown(): Thread =
    Thread({ destroyForcibly() }, "metrolist-wallpaper-cleanup").also { Runtime.getRuntime().addShutdownHook(it) }
