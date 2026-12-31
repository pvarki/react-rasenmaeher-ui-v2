package fi.opendefence.nativeplugin

import android.app.ActivityManager
import android.graphics.Color
import android.os.Build
import android.view.Gravity
import android.view.View
import android.widget.FrameLayout
import android.widget.ImageView
import com.getcapacitor.Plugin
import com.getcapacitor.PluginCall
import com.getcapacitor.PluginMethod
import com.getcapacitor.annotation.CapacitorPlugin

/**
 * Keeps the app content out of the recent apps preview. It does not set FLAG_SECURE, so
 * screenshots stay available.
 */
@CapacitorPlugin(name = "PrivacyCover")
class PrivacyCoverPlugin : Plugin() {
    private var cover: FrameLayout? = null

    override fun load() {
        if (Build.VERSION.SDK_INT >= 33) {
            // Android fills the preview with the colour of the task description.
            activity.setRecentsScreenshotEnabled(false)
            return
        }
        // Android 12 saves the preview after the pause. Cover the content before that.
        val icon = ImageView(context).apply {
            setImageDrawable(context.packageManager.getApplicationIcon(context.applicationInfo))
        }
        val size = (96 * context.resources.displayMetrics.density).toInt()
        cover = FrameLayout(context).apply {
            setBackgroundColor(Color.BLACK)
            addView(icon, FrameLayout.LayoutParams(size, size, Gravity.CENTER))
            visibility = View.GONE
            elevation = Float.MAX_VALUE
        }
        activity.addContentView(cover, FrameLayout.LayoutParams(-1, -1))
    }

    @PluginMethod
    fun setColor(call: PluginCall) {
        val color = Color.BLACK or (call.getInt("color") ?: 0)
        activity.runOnUiThread {
            cover?.setBackgroundColor(color)
            if (Build.VERSION.SDK_INT >= 33) {
                activity.setTaskDescription(
                    ActivityManager.TaskDescription.Builder().setBackgroundColor(color).build()
                )
            }
            call.resolve()
        }
    }

    override fun handleOnPause() {
        cover?.visibility = View.VISIBLE
    }

    override fun handleOnResume() {
        cover?.visibility = View.GONE
    }
}
