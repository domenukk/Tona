package dev.tona.tonarack

import android.app.NativeActivity
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.system.ErrnoException
import android.system.Os
import android.util.Log
import android.view.View
import android.view.WindowInsets
import android.view.WindowInsetsController
import android.view.WindowManager
import android.view.inputmethod.InputMethodManager
import java.io.File
import java.lang.ref.WeakReference

/**
 * Native studio host activity for the TonaRack modular synthesizer.
 *
 * Configures app-private preset/sample directories, edge-to-edge immersive display with live
 * display-cutout and gesture-bar safe-area inset reporting, fold/rotation continuity without
 * activity teardown, and a reliable UI-thread soft-keyboard bridge for in-canvas text entry.
 */
class MainActivity : NativeActivity() {

    override fun onCreate(savedInstanceState: Bundle?) {
        activeInstance = WeakReference(this)
        configureStorageEnvironment(intent)
        super.onCreate(savedInstanceState)
        configureStudioWindow()
        installSafeInsetsObserver()
        stageBundledSamplesAsync()
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) {
            applyImmersiveSystemBars()
            window?.decorView?.requestApplyInsets()
        }
    }

    override fun onDestroy() {
        if (activeInstance?.get() === this) {
            activeInstance = null
        }
        super.onDestroy()
    }

    private fun configureStorageEnvironment(launchIntent: Intent?) {
        val presetsDir = File(filesDir, PRESETS_SUBDIR).apply { mkdirs() }
        val samplesDir = File(filesDir, SAMPLES_SUBDIR).apply { mkdirs() }
        val insetsFile = File(cacheDir, INSETS_STATE_FILE)

        setEnvLogged(ENV_USER_PATCHES_DIR, presetsDir.absolutePath)
        setEnvLogged(ENV_USER_SAMPLES_DIR, samplesDir.absolutePath)
        setEnvLogged(ENV_SAFE_INSETS_FILE, insetsFile.absolutePath)

        val presetExtra = launchIntent?.getStringExtra(EXTRA_INITIAL_PRESET)?.trim().orEmpty()
        if (presetExtra.isNotEmpty() && isSafeIdentifier(presetExtra)) {
            setEnvLogged(ENV_INITIAL_PRESET, presetExtra)
        }

        val recordFile = launchIntent?.getStringExtra(EXTRA_RECORD_AUDIO_FILE)?.trim().orEmpty()
        if (recordFile.isNotEmpty() && isSafeFileName(recordFile)) {
            val baseDir = getExternalFilesDir(null) ?: filesDir
            baseDir.mkdirs()
            val target = File(baseDir, recordFile)
            setEnvLogged(ENV_RECORD_AUDIO_PATH, target.absolutePath)
            Log.i(TAG, "Live audio capture armed: ${target.absolutePath}")
        }
    }

    private fun configureStudioWindow() {
        val win = window ?: return
        win.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        val attrs = win.attributes
        attrs.layoutInDisplayCutoutMode =
            WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
        win.attributes = attrs
        if (Build.VERSION.SDK_INT in Build.VERSION_CODES.R..Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            @Suppress("DEPRECATION")
            win.setDecorFitsSystemWindows(false)
        }
        applyImmersiveSystemBars()
    }

    private fun applyImmersiveSystemBars() {
        val win = window ?: return
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val controller = win.insetsController ?: return
            controller.systemBarsBehavior =
                WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
            controller.hide(WindowInsets.Type.statusBars() or WindowInsets.Type.navigationBars())
        } else {
            @Suppress("DEPRECATION")
            win.decorView.systemUiVisibility = (
                View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                    or View.SYSTEM_UI_FLAG_LAYOUT_STABLE
                    or View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION
                    or View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                    or View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                    or View.SYSTEM_UI_FLAG_FULLSCREEN
                )
        }
    }

    private fun installSafeInsetsObserver() {
        val decor = window?.decorView ?: return
        decor.setOnApplyWindowInsetsListener { _, insets ->
            val left: Int
            val top: Int
            val right: Int
            val bottom: Int
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                val cutout = insets.getInsets(WindowInsets.Type.displayCutout())
                left = cutout.left
                top = cutout.top
                right = cutout.right
                bottom = cutout.bottom
            } else {
                val cutout = insets.displayCutout
                left = cutout?.safeInsetLeft ?: 0
                top = cutout?.safeInsetTop ?: 0
                right = cutout?.safeInsetRight ?: 0
                bottom = cutout?.safeInsetBottom ?: 0
            }
            val density = resources.displayMetrics.density.coerceAtLeast(1.0f)
            publishSafeInsets(left, top, right, bottom, density)
            insets
        }
        decor.requestApplyInsets()
    }

    private fun publishSafeInsets(left: Int, top: Int, right: Int, bottom: Int, density: Float) {
        val payload = "$left,$top,$right,$bottom,$density"
        if (payload == lastPublishedInsets) {
            return
        }
        lastPublishedInsets = payload
        try {
            val target = File(cacheDir, INSETS_STATE_FILE)
            val tmp = File(cacheDir, "$INSETS_STATE_FILE.tmp")
            tmp.writeText(payload, Charsets.UTF_8)
            if (!tmp.renameTo(target)) {
                target.writeText(payload, Charsets.UTF_8)
            }
        } catch (err: Exception) {
            Log.w(TAG, "Failed writing safe insets state: ${err.message}")
        }
    }

    private fun stageBundledSamplesAsync() {
        val destRoot = File(filesDir, SAMPLES_SUBDIR)
        val stamp = File(destRoot, SAMPLES_STAMP_FILE)
        if (stamp.isFile) {
            return
        }
        Thread({
            try {
                copyAssetDirectory(AUDIO_ASSET_SUBDIR, destRoot)
                copyAssetDirectory(SAMPLES_SUBDIR, File(destRoot, SAMPLES_SUBDIR))
                stamp.writeText(SAMPLES_STAMP_VERSION, Charsets.UTF_8)
            } catch (err: Exception) {
                Log.w(TAG, "Bundled sample extraction skipped: ${err.message}")
            }
        }, "TonaRackSampleStage").apply {
            isDaemon = true
            start()
        }
    }

    private fun copyAssetDirectory(assetPath: String, targetDir: File) {
        val entries = assets.list(assetPath) ?: return
        if (entries.isEmpty()) {
            targetDir.parentFile?.mkdirs()
            assets.open(assetPath).use { input ->
                targetDir.outputStream().use { output -> input.copyTo(output) }
            }
            return
        }
        targetDir.mkdirs()
        for (entry in entries) {
            copyAssetDirectory("$assetPath/$entry", File(targetDir, entry))
        }
    }

    private fun updateSoftKeyboard(visible: Boolean) {
        runOnUiThread {
            val decor = window?.decorView ?: return@runOnUiThread
            val imm = getSystemService(Context.INPUT_METHOD_SERVICE) as? InputMethodManager
                ?: return@runOnUiThread
            if (visible) {
                decor.isFocusable = true
                decor.isFocusableInTouchMode = true
                decor.requestFocus()
                imm.showSoftInput(decor, InputMethodManager.SHOW_IMPLICIT)
            } else {
                imm.hideSoftInputFromWindow(decor.windowToken, 0)
                applyImmersiveSystemBars()
            }
        }
    }

    companion object {
        private const val TAG = "TonaRackActivity"
        private const val PRESETS_SUBDIR = "presets"
        private const val SAMPLES_SUBDIR = "samples"
        private const val AUDIO_ASSET_SUBDIR = "audio"
        private const val SAMPLES_STAMP_FILE = ".tonarack_samples_v1"
        private const val SAMPLES_STAMP_VERSION = "1"
        private const val INSETS_STATE_FILE = "safe_insets.txt"

        private const val ENV_USER_PATCHES_DIR = "TONARACK_USER_PATCHES_DIR"
        private const val ENV_USER_SAMPLES_DIR = "TONARACK_USER_SAMPLES_DIR"
        private const val ENV_SAFE_INSETS_FILE = "TONARACK_ANDROID_SAFE_INSETS_FILE"
        private const val ENV_INITIAL_PRESET = "TONARACK_INITIAL_PRESET"
        private const val ENV_RECORD_AUDIO_PATH = "TONARACK_RECORD_AUDIO_PATH"

        private const val EXTRA_INITIAL_PRESET = "initial_preset"
        private const val EXTRA_RECORD_AUDIO_FILE = "record_audio_file"

        @Volatile
        private var activeInstance: WeakReference<MainActivity>? = null

        @Volatile
        private var lastPublishedInsets: String = ""

        /** Invoked from Rust via JNI to toggle the Android soft keyboard reliably on the UI thread. */
        @JvmStatic
        fun setSoftInputVisible(visible: Boolean) {
            activeInstance?.get()?.updateSoftKeyboard(visible)
        }

        private fun setEnvLogged(key: String, value: String) {
            try {
                Os.setenv(key, value, true)
            } catch (err: ErrnoException) {
                Log.w(TAG, "Os.setenv($key) failed: ${err.message}")
            }
        }

        private fun isSafeFileName(name: String): Boolean =
            name.length <= 96 &&
                !name.contains("..") &&
                name.all { it.isLetterOrDigit() || it == '.' || it == '_' || it == '-' }

        private fun isSafeIdentifier(value: String): Boolean =
            value.length <= 64 &&
                value.all { it.isLetterOrDigit() || it == '_' || it == '-' || it == ' ' }
    }
}
