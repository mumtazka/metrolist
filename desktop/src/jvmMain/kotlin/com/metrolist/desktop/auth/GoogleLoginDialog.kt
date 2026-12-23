package com.metrolist.desktop.auth

import com.metrolist.desktop.viewmodel.DesktopViewModel
import com.metrolist.innertube.utils.parseCookieString
import javafx.animation.PauseTransition
import javafx.application.Platform
import javafx.concurrent.Worker
import javafx.embed.swing.JFXPanel
import javafx.scene.Scene
import javafx.scene.web.WebEngine
import javafx.scene.web.WebView
import javafx.util.Duration
import java.awt.BorderLayout
import java.awt.Desktop
import java.awt.Dialog
import java.awt.KeyboardFocusManager
import java.awt.Dimension
import java.awt.event.WindowAdapter
import java.awt.event.WindowEvent
import java.net.CookieHandler
import java.net.CookieManager
import java.net.CookiePolicy
import java.net.URI
import javax.swing.JDialog
import javax.swing.JButton
import javax.swing.JLabel
import javax.swing.JPanel
import javax.swing.JProgressBar
import javax.swing.Timer
import javax.swing.JOptionPane
import javax.swing.SwingUtilities

private val musicUri = URI("https://music.youtube.com")
private const val googleLoginUrl =
    "https://accounts.google.com/ServiceLogin?continue=https%3A%2F%2Fmusic.youtube.com"
private val googleAccountChooser = URI("https://accounts.google.com/AccountChooser?continue=https%3A%2F%2Fmusic.youtube.com%2F")
private var activeLoginDialog: JDialog? = null
private fun launchGoogleAccountChooser(onResult: (Boolean) -> Unit) {
    Thread({
        val linux = System.getProperty("os.name").startsWith("Linux", ignoreCase = true)
        val openedBySystem = linux && runCatching {
            val launcher = ProcessBuilder("xdg-open", googleAccountChooser.toASCIIString())
                .redirectOutput(ProcessBuilder.Redirect.DISCARD)
                .redirectError(ProcessBuilder.Redirect.DISCARD)
                .start()
            !launcher.waitFor(3, java.util.concurrent.TimeUnit.SECONDS) || launcher.exitValue() == 0
        }.getOrDefault(false)
        val launched = openedBySystem || runCatching {
            val desktop = if (Desktop.isDesktopSupported()) Desktop.getDesktop() else null
            if (desktop?.isSupported(Desktop.Action.BROWSE) != true) return@runCatching false
            desktop.browse(googleAccountChooser)
            true
        }.getOrDefault(false)
        SwingUtilities.invokeLater { onResult(launched) }
    }, "metrolist-google-browser").apply { isDaemon = true; start() }
}

fun showGoogleLoginDialog(viewModel: DesktopViewModel, onComplete: () -> Unit = {}) {
    SwingUtilities.invokeLater {
        activeLoginDialog?.let {
            it.toFront()
            return@invokeLater
        }
        if (viewModel.loginInProgress || viewModel.isLoggedIn) return@invokeLater

        val owner = KeyboardFocusManager.getCurrentKeyboardFocusManager().activeWindow
        val dialog = JDialog(owner, "Sign In with Google", Dialog.ModalityType.MODELESS)
        dialog.defaultCloseOperation = JDialog.DISPOSE_ON_CLOSE
        dialog.size = Dimension(660, 720)
        dialog.setLocationRelativeTo(owner)
        val status = JLabel("Opening Google sign-in…", JLabel.CENTER)
        val progress = JProgressBar().apply { isIndeterminate = true }
        val browserButton = JButton("Open in browser").apply { addActionListener { openGoogleInBrowser(dialog) } }
        val footer = JPanel().apply {
            add(browserButton)
            add(JLabel("Browser sign-in uses Paste cookie in Settings."))
            add(JButton("Close").apply { addActionListener { dialog.dispatchEvent(WindowEvent(dialog, WindowEvent.WINDOW_CLOSING)) } })
        }
        val header = JPanel(BorderLayout()).apply {
            add(status, BorderLayout.CENTER)
            add(progress, BorderLayout.SOUTH)
        }
        dialog.contentPane.add(header, BorderLayout.NORTH)
        dialog.contentPane.add(footer, BorderLayout.SOUTH)
        val loadTimeout = Timer(20_000, null).apply { isRepeats = false }

        val previousHandler = CookieHandler.getDefault()
        val manager = CookieManager(null, CookiePolicy.ACCEPT_ORIGINAL_SERVER)
        var validating = false
        var cleanUpWebView = {}
        activeLoginDialog = dialog

        fun closeDialog() {
            if (activeLoginDialog !== dialog) return
            activeLoginDialog = null
            loadTimeout.stop()
            if (CookieHandler.getDefault() === manager) CookieHandler.setDefault(previousHandler)
            cleanUpWebView()
            dialog.dispose()
        }

        fun showFailure(message: String) {
            SwingUtilities.invokeLater {
                if (activeLoginDialog === dialog) {
                    loadTimeout.stop()
                    status.text = message
                    progress.isVisible = false
                    dialog.defaultCloseOperation = JDialog.DISPOSE_ON_CLOSE
                    dialog.title = "Sign In with Google"
                    dialog.toFront()
                }
            }
        }

        dialog.addWindowListener(object : WindowAdapter() {
            override fun windowClosed(event: WindowEvent) = closeDialog()
        })

        loadTimeout.addActionListener {
            showFailure("Google sign-in did not load. Open it in your browser or reopen this window to retry.")
        }
        dialog.isVisible = true
        dialog.toFront()
        loadTimeout.start()

        fun attachBrowser() {
            if (activeLoginDialog !== dialog) return
            try {
                CookieHandler.setDefault(manager)
                val panel = JFXPanel()
                dialog.contentPane.add(panel, BorderLayout.CENTER)
                dialog.validate()
                Platform.runLater {
                    try {
                        val webView = WebView()
                        val engine = webView.engine
                        val retry = PauseTransition(Duration.millis(750.0))
                        var attempts = 0
                        var submitted = false

                        fun attemptLogin() {
                            if (submitted) return
                            val uri = runCatching { URI(engine.location) }.getOrNull() ?: return
                            if (uri.scheme != "https" || !musicUri.host.equals(uri.host, ignoreCase = true)) return

                            val cookie = manager.get(musicUri, emptyMap()).entries
                                .firstOrNull { it.key.equals("Cookie", ignoreCase = true) }
                                ?.value.orEmpty().joinToString("; ")
                            if (parseCookieString(cookie)["SAPISID"].isNullOrBlank()) {
                                if (++attempts < 20) retry.playFromStart()
                                else showFailure("YouTube Music did not return a signed-in session.")
                                return
                            }

                            submitted = true
                            retry.stop()
                            val visitorData = readPageConfigValue(engine, "VISITOR_DATA")
                            val dataSyncId = readPageConfigValue(engine, "DATASYNC_ID")
                            SwingUtilities.invokeLater submit@{
                                if (activeLoginDialog === dialog && dialog.isDisplayable && !validating) {
                                    loadTimeout.stop()
                                    status.text = "Checking Google session…"
                                    progress.isVisible = true
                                    if (viewModel.loginInProgress || viewModel.isLoggedIn) {
                                        closeDialog()
                                        return@submit
                                    }
                                    validating = true
                                    dialog.defaultCloseOperation = JDialog.DO_NOTHING_ON_CLOSE
                                    dialog.title = "Checking Google session…"
                                    viewModel.loginWithCookie(cookie, visitorData, dataSyncId,
                                        onSuccess = {
                                            closeDialog()
                                            onComplete()
                                        },
                                        onFailure = ::showFailure,
                                    )
                                }
                            }
                        }

                        retry.setOnFinished { attemptLogin() }
                        engine.loadWorker.stateProperty().addListener { _, _, state ->
                            when (state) {
                                Worker.State.SUCCEEDED -> {
                                    SwingUtilities.invokeLater {
                                        if (activeLoginDialog === dialog && !validating) {
                                            loadTimeout.stop()
                                            status.text = "Sign in to Google to continue."
                                            progress.isVisible = false
                                        }
                                    }
                                    attemptLogin()
                                }
                                Worker.State.FAILED -> if (!submitted) showFailure("The Google sign-in page failed to load.")
                                else -> Unit
                            }
                        }
                        panel.scene = Scene(webView)
                        SwingUtilities.invokeLater {
                            if (activeLoginDialog === dialog) {
                                cleanUpWebView = {
                                    Platform.runLater {
                                        retry.stop()
                                        engine.loadWorker.cancel()
                                        panel.scene = null
                                        manager.cookieStore.removeAll()
                                    }
                                }
                                Platform.runLater { engine.load(googleLoginUrl) }
                            }
                        }
                    } catch (failure: Exception) {
                        println("[GoogleLogin] WebView initialization failed: ${failure::class.simpleName}")
                        showFailure("The embedded browser could not be initialized.")
                    } catch (failure: LinkageError) {
                        println("[GoogleLogin] WebView runtime unavailable: ${failure::class.simpleName} ${failure.message}")
                        showFailure("The embedded browser runtime is unavailable.")
                    }
                }
            } catch (failure: Exception) {
                println("[GoogleLogin] Browser could not open: ${failure::class.simpleName}")
                showFailure("The embedded browser could not be opened.")
            } catch (failure: LinkageError) {
                println("[GoogleLogin] Browser runtime unavailable: ${failure::class.simpleName}")
                showFailure("The embedded browser runtime is unavailable.")
            }
        }

        // Initialize JavaFX away from Swing so the progress and close controls are usable during startup.
        Thread({
            val ready = Runnable {
                Platform.setImplicitExit(false)
                SwingUtilities.invokeLater(::attachBrowser)
            }
            try {
                try {
                    Platform.startup(ready)
                } catch (_: IllegalStateException) {
                    Platform.runLater(ready)
                }
            } catch (failure: Exception) {
                println("[GoogleLogin] JavaFX startup failed: ${failure::class.simpleName}")
                showFailure("The embedded browser could not start.")
            } catch (failure: LinkageError) {
                println("[GoogleLogin] JavaFX runtime unavailable: ${failure::class.simpleName}")
                showFailure("The embedded browser runtime is unavailable.")
            }
        }, "metrolist-google-login").apply { isDaemon = true; start() }
    }
}

private fun openGoogleInBrowser(owner: JDialog) {
    launchGoogleAccountChooser { launched ->
        if (!launched && owner.isDisplayable) JOptionPane.showMessageDialog(owner, "Open music.youtube.com in your browser to continue.")
    }
}

private fun readPageConfigValue(engine: WebEngine, key: String): String =
    runCatching {
        engine.executeScript(
            "(window.ytcfg && window.ytcfg.get && window.ytcfg.get('$key')) || " +
                "(window.yt && window.yt.config_ && window.yt.config_['$key']) || ''"
        ) as? String
    }.getOrNull().orEmpty()
