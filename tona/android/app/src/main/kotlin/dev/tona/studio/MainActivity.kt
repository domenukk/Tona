package dev.tona.studio

import android.Manifest
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.os.Build
import android.os.Bundle
import android.system.ErrnoException
import android.system.Os
import android.util.Log
import android.view.WindowInsets
import android.view.WindowInsetsController
import android.view.WindowManager
import io.flutter.embedding.android.FlutterActivity

class MainActivity : FlutterActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        try {
            Os.setenv("HOME", filesDir.absolutePath, true)
        } catch (err: ErrnoException) {
            Log.w(TAG, "Failed setting HOME to filesDir: ${err.message}")
        }
        try {
            nativeInitAndroidContext(applicationContext)
        } catch (err: UnsatisfiedLinkError) {
            Log.w(TAG, "Native studio library JNI init unavailable: ${err.message}")
        }
        super.onCreate(savedInstanceState)
        if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) !=
            PackageManager.PERMISSION_GRANTED
        ) {
            requestPermissions(
                arrayOf(Manifest.permission.RECORD_AUDIO),
                REQ_RECORD_AUDIO,
            )
        }
        window?.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        applySystemBarsForOrientation(resources.configuration.orientation)
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        applySystemBarsForOrientation(newConfig.orientation)
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) {
            applySystemBarsForOrientation(resources.configuration.orientation)
        }
    }

    override fun onDestroy() {
        try {
            nativeQuiesceCallbacks()
        } catch (err: UnsatisfiedLinkError) {
            Log.w(TAG, "Native studio library JNI quiesce unavailable: ${err.message}")
        }
        super.onDestroy()
    }

    private fun applySystemBarsForOrientation(orientation: Int) {
        val win = window ?: return
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            val attrs = win.attributes
            attrs.layoutInDisplayCutoutMode =
                WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
            win.attributes = attrs
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val controller = win.insetsController ?: return
            controller.systemBarsBehavior =
                WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
            if (orientation == Configuration.ORIENTATION_LANDSCAPE) {
                controller.hide(WindowInsets.Type.statusBars())
            } else {
                controller.show(WindowInsets.Type.statusBars())
            }
        }
    }

    private external fun nativeInitAndroidContext(context: android.content.Context)

    private external fun nativeQuiesceCallbacks()

    companion object {
        private const val TAG = "TonaStudioActivity"
        private const val REQ_RECORD_AUDIO = 4101

        init {
            try {
                System.loadLibrary("tona_studio_native")
            } catch (err: UnsatisfiedLinkError) {
                Log.w(TAG, "Unable to preload tona_studio_native: ${err.message}")
            }
        }
    }
}
