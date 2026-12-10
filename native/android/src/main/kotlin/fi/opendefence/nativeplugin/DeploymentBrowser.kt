package fi.opendefence.nativeplugin

import android.Manifest
import android.annotation.SuppressLint
import android.content.ActivityNotFoundException
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Color
import android.graphics.Rect
import android.net.Uri
import android.net.http.SslError
import android.os.Message
import android.text.TextUtils
import android.util.Base64
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.view.ViewGroup.LayoutParams.MATCH_PARENT
import android.view.ViewGroup.LayoutParams.WRAP_CONTENT
import android.webkit.ClientCertRequest
import android.webkit.PermissionRequest
import android.webkit.RenderProcessGoneDetail
import android.webkit.SslErrorHandler
import android.webkit.URLUtil
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.Button
import android.widget.FrameLayout
import android.widget.HorizontalScrollView
import android.widget.LinearLayout
import android.widget.TextView
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import androidx.core.graphics.ColorUtils
import androidx.core.graphics.Insets
import androidx.core.net.toUri
import androidx.core.view.AccessibilityDelegateCompat
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.accessibility.AccessibilityNodeInfoCompat
import androidx.core.view.doOnLayout
import androidx.webkit.ProfileStore
import androidx.webkit.WebStorageCompat
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import fi.opendefence.nativeplugin.core.Deployment
import fi.opendefence.nativeplugin.core.SignInLink
import fi.opendefence.nativeplugin.core.confirmProbe
import fi.opendefence.nativeplugin.core.isDeploymentUrl
import java.io.File
import java.security.PrivateKey
import java.security.cert.X509Certificate
import java.util.UUID
import org.json.JSONObject
import org.json.JSONTokener

internal class BrowserIdentity(val key: PrivateKey, val chain: Array<X509Certificate>)

/** A page that shows which identity the server sees, and the values that it must show. */
internal class Probe(val url: String, val expect: Map<String, String>)

internal val Deployment.label get() = name.ifEmpty { origin.toUri().authority ?: origin }

/**
 * A web view for the pages of one deployment, with a bar that returns to the deployment list.
 * It has the device certificate and the website data of the deployment. It has no bridge to
 * the plugins. Use it on the main thread.
 */
// The deployment web UI needs JavaScript.
@SuppressLint("SetJavaScriptEnabled")
internal class DeploymentBrowser(
    private val activity: AppCompatActivity,
    val deployment: Deployment,
    /** The name in the certificate. One device can hold an administrator and a user. */
    callsign: String,
    private val identity: BrowserIdentity,
    url: String,
    probe: Probe?,
    signIn: SignInLink?,
    barLabel: String,
    private val chooseFiles: (ValueCallback<Array<Uri>>, WebChromeClient.FileChooserParams) -> Boolean,
    /** The first deployment page is visible. */
    onReady: () -> Unit,
    /** The server did not confirm the identity. */
    onFailure: () -> Unit,
    onSignInEnd: (Uri) -> Unit,
    private val openDeployments: () -> Unit
) {
    private var ready = false
    private val root = LinearLayout(activity)
    private val webView = WebView(activity)
    /** The web views of the windows that the pages opened, such as with target=_blank. */
    private val windows = mutableListOf<Window>()
    private var current = webView
    private val pages = FrameLayout(activity)
    private val tabRow = LinearLayout(activity)
    private val tabStrip = HorizontalScrollView(activity)
    private val density = activity.resources.displayMetrics.density
    /** The system bars keep the icon style of the shell, so use its window colour behind them. */
    private val background = TypedValue().let {
        activity.theme.resolveAttribute(android.R.attr.windowBackground, it, true)
        val isColor = it.type in TypedValue.TYPE_FIRST_COLOR_INT..TypedValue.TYPE_LAST_COLOR_INT
        if (isColor) it.data else Color.BLACK
    }
    private val tabText = contrast(background)
    private val mainTab = tab(deployment.label) { show(webView) }

    /** A window that a page opened, and its tab. */
    private class Window(val view: WebView, val tab: View, val title: TextView)

    init {
        ProfileStore.getInstance().getOrCreateProfile(deployment.id)

        root.orientation = LinearLayout.VERTICAL
        root.setBackgroundColor(background)
        // The bundle stays in view until the first deployment page is ready.
        root.alpha = 0f
        root.importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS
        ViewCompat.setOnApplyWindowInsetsListener(root) { view, insets ->
            val bars = WindowInsetsCompat.Type.systemBars() or
                WindowInsetsCompat.Type.displayCutout()
            val padding = insets.getInsets(bars)
            view.setPadding(padding.left, padding.top, padding.right, padding.bottom)
            // WebView makes room for the keyboard itself. Give it only the keyboard inset.
            WindowInsetsCompat.Builder(insets).setInsets(bars, Insets.NONE).build()
        }

        val color = Color.BLACK or deployment.color.toInt()
        val bar = TextView(activity).apply {
            text = "${deployment.label} · $callsign"
            contentDescription = "$barLabel: ${deployment.label}, $callsign"
            gravity = Gravity.CENTER
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
            textSize = 12f
            minHeight = (28 * density).toInt()
            setPadding((12 * density).toInt(), 0, (12 * density).toInt(), 0)
            setBackgroundColor(color)
            setTextColor(contrast(color))
            setOnClickListener { openDeployments() }
        }
        // A screen reader announces the bar as a button.
        ViewCompat.setAccessibilityDelegate(
            bar,
            object : AccessibilityDelegateCompat() {
                override fun onInitializeAccessibilityNodeInfo(
                    host: View,
                    info: AccessibilityNodeInfoCompat
                ) {
                    super.onInitializeAccessibilityNodeInfo(host, info)
                    info.className = Button::class.java.name
                }
            }
        )
        root.addView(bar, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT))

        configure(
            webView,
            DeploymentWebClient(
                deployment.origin,
                identity,
                url,
                probe,
                onConfirmed = {
                    ready = true
                    root.alpha = 1f
                    root.importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_YES
                    onReady()
                },
                onFailure,
                signIn,
                onSignInEnd,
                onGone = openDeployments
            )
        )
        tabRow.addView(mainTab)
        tabStrip.addView(tabRow)
        tabStrip.visibility = View.GONE
        // The edges fade when more tabs are out of view on that side.
        tabStrip.isHorizontalFadingEdgeEnabled = true
        tabStrip.setFadingEdgeLength((32 * density).toInt())
        pages.addView(webView, FrameLayout.LayoutParams(MATCH_PARENT, MATCH_PARENT))
        // WebView uses a zero-height CSS viewport when its height wraps content.
        root.addView(pages, LinearLayout.LayoutParams(MATCH_PARENT, 0, 1f))
        // The tabs are at the bottom, away from the bar that closes the whole browser.
        root.addView(tabStrip, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT))
        activity.addContentView(root, ViewGroup.LayoutParams(MATCH_PARENT, MATCH_PARENT))
        ViewCompat.requestApplyInsets(root)

        val first = probe?.url ?: url
        val headers = if (probe == null) emptyMap() else mapOf("Cache-Control" to "no-cache")
        // This browser always has the certificate, so the deployment must not show its
        // sign-in handoff page here. Set the skip cookie, then load the page.
        val domain = deployment.origin.toUri().host
        WebViewCompat.getProfile(webView).cookieManager.setCookie(
            "https://$domain",
            "od_skip_handoff=1; Domain=$domain; Path=/; Secure; SameSite=Lax"
        ) { webView.loadUrl(first, headers) }
    }

    /**
     * Back goes to the previous page. On the first page of a window it closes the window. On
     * the first page of the main window it opens the deployment list.
     */
    fun back() {
        when {
            !ready -> openDeployments()
            current.canGoBack() -> current.goBack()
            current !== webView -> close(current)
            else -> openDeployments()
        }
    }

    /** Give a web view of this browser its profile, settings and clients. */
    private fun configure(view: WebView, client: WebViewClient) {
        WebViewCompat.setProfile(view, deployment.id)
        view.settings.javaScriptEnabled = true
        view.settings.domStorageEnabled = true
        view.settings.allowFileAccess = false
        view.settings.allowContentAccess = false
        // target=_blank and window.open get a window in this browser. onCreateWindow
        // refuses a window that the user did not ask for.
        view.settings.setSupportMultipleWindows(true)
        view.settings.javaScriptCanOpenWindowsAutomatically = true
        // With a client set, WebView shows its own alert, confirm, prompt and
        // beforeunload dialogs. Without one, it drops them.
        view.webChromeClient = object : WebChromeClient() {
            override fun onShowFileChooser(
                view: WebView,
                callback: ValueCallback<Array<Uri>>,
                params: FileChooserParams
            ): Boolean = chooseFiles(callback, params)

            override fun onCreateWindow(
                view: WebView,
                isDialog: Boolean,
                isUserGesture: Boolean,
                resultMsg: Message
            ): Boolean {
                if (!ready || !isUserGesture) return false
                val transport = resultMsg.obj as? WebView.WebViewTransport ?: return false
                transport.webView = open()
                resultMsg.sendToTarget()
                return true
            }

            override fun onCloseWindow(window: WebView) = close(window)

            // The approval page scans a QR code. Give the camera to deployment
            // pages only, and nothing else that a page asks for.
            override fun onPermissionRequest(request: PermissionRequest) {
                val camera = PermissionRequest.RESOURCE_VIDEO_CAPTURE
                if (!isDeploymentUrl(deployment.origin, request.origin.toString()) ||
                    request.resources.any { it != camera }
                ) {
                    request.deny()
                    return
                }
                withCamera { granted ->
                    if (granted) request.grant(arrayOf(camera)) else request.deny()
                }
            }

            override fun onReceivedTitle(view: WebView, title: String?) {
                if (title.isNullOrBlank()) return
                if (view === webView) {
                    (mainTab as TextView).text = title
                } else {
                    windows.firstOrNull { it.view === view }?.title?.text = title
                }
                // A new title changes the tab widths.
                reveal()
            }
        }
        view.setDownloadListener { link, _, disposition, mimeType, _ ->
            // The deployment page saves a file through a blob: link with the download attribute.
            if (ready && isDeploymentUrl(deployment.origin, link.removePrefix("blob:"))) {
                val name = URLUtil.guessFileName(link, disposition, mimeType)
                download(view, link, name, mimeType)
            }
        }
        view.webViewClient = client
    }

    /** Ask for the camera permission of the app when it does not have it yet. */
    private fun withCamera(done: (Boolean) -> Unit) {
        val permission = Manifest.permission.CAMERA
        if (ContextCompat.checkSelfPermission(activity, permission) == PackageManager.PERMISSION_GRANTED) {
            done(true)
            return
        }
        var launcher: ActivityResultLauncher<String>? = null
        // A registry entry without a lifecycle can register after the activity started.
        launcher = activity.activityResultRegistry.register(
            "od-camera-${System.nanoTime()}",
            ActivityResultContracts.RequestPermission()
        ) { granted ->
            launcher?.unregister()
            done(granted)
        }
        launcher.launch(permission)
    }

    /** Make a window for a page of the deployment, and show it. */
    private fun open(): WebView {
        val view = WebView(activity)
        configure(
            view,
            DeploymentWebClient(
                deployment.origin,
                identity,
                entryUrl = "",
                probe = null,
                onConfirmed = {},
                onFailure = {},
                signIn = null,
                onSignInEnd = {},
                onGone = { close(view) },
                window = true
            )
        )
        val title = tab("\u2026") { show(view) }
        val closeButton = Button(activity, null, android.R.attr.borderlessButtonStyle).apply {
            text = "\u2715"
            setTextColor(tabText)
            // shortcut: English only, as the PIN prompt. Take the label from the web UI when the windows leave the prototype stage.
            contentDescription = "Close the window"
            minWidth = 0
            minimumWidth = 0
            setOnClickListener { close(view) }
        }
        val tab = LinearLayout(activity).apply {
            addView(title)
            addView(closeButton)
        }
        windows += Window(view, tab, title)
        tabRow.addView(tab)
        pages.addView(view, FrameLayout.LayoutParams(MATCH_PARENT, MATCH_PARENT))
        show(view)
        return view
    }

    /** Close a window that a page opened. The main window stays. */
    private fun close(view: WebView) {
        val window = windows.firstOrNull { it.view === view } ?: return
        windows -= window
        tabRow.removeView(window.tab)
        pages.removeView(view)
        view.stopLoading()
        view.webViewClient = WebViewClient()
        view.webChromeClient = null
        view.destroy()
        if (current === view) show(webView) else show(current)
    }

    /** Show one window. The others keep running behind it. */
    private fun show(view: WebView) {
        current = view
        for (index in 0 until pages.childCount) {
            val page = pages.getChildAt(index)
            page.visibility = if (page === view) View.VISIBLE else View.GONE
        }
        mainTab.isSelected = view === webView
        windows.forEach { it.title.isSelected = it.view === view }
        tabStrip.visibility = if (windows.isEmpty()) View.GONE else View.VISIBLE
        reveal()
    }

    /** Scroll the tab of the shown window into view, after the layout gives new tabs a size. */
    private fun reveal() {
        if (windows.isEmpty()) return
        tabRow.doOnLayout {
            val tab = windows.firstOrNull { it.view === current }?.tab ?: mainTab
            tabStrip.requestChildRectangleOnScreen(
                tabRow, Rect(tab.left, 0, tab.right, tab.height), false
            )
        }
    }

    /** A tab button. The selected tab has the deployment colour behind it. */
    private fun tab(label: String, select: () -> Unit): TextView =
        object : Button(activity, null, android.R.attr.borderlessButtonStyle) {
            override fun setSelected(selected: Boolean) {
                super.setSelected(selected)
                alpha = if (selected) 1f else 0.7f
                val tint = ColorUtils.setAlphaComponent(deployment.color.toInt(), 0x66)
                setBackgroundColor(if (selected) tint else Color.TRANSPARENT)
            }
        }.apply {
            setTextColor(tabText)
            text = label
            isAllCaps = false
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
            maxWidth = (160 * density).toInt()
            textSize = 13f
            setOnClickListener { select() }
        }

    /**
     * Read the file in the page, so that the request has the certificate and the cookies of the
     * web view. Then give it to the share sheet, as iOS does.
     */
    private fun download(view: WebView, link: String, name: String, type: String) {
        // shortcut: the file comes through JavaScript as base64 and a cross-origin link needs
        // CORS. Use a native client with the device key if large or cross-origin files come.
        // A synchronous request starts before the page revokes its blob: link.
        val script = """(() => {
            const request = new XMLHttpRequest();
            request.open("GET", ${JSONObject.quote(link)}, false);
            request.overrideMimeType("text/plain; charset=x-user-defined");
            request.send();
            if (request.status !== 200) return null;
            let bytes = "";
            for (const c of request.responseText) {
                bytes += String.fromCharCode(c.charCodeAt(0) & 255);
            }
            return btoa(bytes);
        })()"""
        view.evaluateJavascript(script) { value ->
            val data = runCatching { JSONTokener(value).nextValue() as? String }.getOrNull()
            if (data == null || root.parent == null) return@evaluateJavascript
            val file = File(activity.cacheDir, "downloads/${UUID.randomUUID()}/${File(name).name}")
            file.parentFile?.mkdirs()
            file.writeBytes(Base64.decode(data, Base64.DEFAULT))
            val authority = "${activity.packageName}.fileprovider"
            val uri = FileProvider.getUriForFile(activity, authority, file)
            val send = Intent(Intent.ACTION_SEND)
                .setType(type.ifEmpty { "application/octet-stream" })
                .putExtra(Intent.EXTRA_STREAM, uri)
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            activity.startActivity(Intent.createChooser(send, null))
        }
    }

    fun destroy() {
        windows.toList().forEach { close(it.view) }
        (root.parent as? ViewGroup)?.removeView(root)
        webView.stopLoading()
        webView.webViewClient = WebViewClient()
        webView.webChromeClient = null
        webView.destroy()
        WebView.clearClientCertPreferences(null)
    }
}

internal class DeploymentWebClient(
    // The deployment domain and its subdomains, on any port. Services such as CryptPad have
    // their own mTLS hosts and need the certificate too.
    private val origin: String,
    private val identity: BrowserIdentity,
    private val entryUrl: String,
    private val probe: Probe?,
    private val onConfirmed: () -> Unit,
    private val onFailure: () -> Unit,
    private val signIn: SignInLink?,
    private val onSignInEnd: (Uri) -> Unit,
    private val onGone: () -> Unit,
    /** A window that a page opened. A first page outside the deployment opens in an app instead. */
    private val window: Boolean = false
) : WebViewClient() {
    // A sign-in skips the identity probe, so its page is visible at once.
    private var verified = probe == null
    private var entryCommitted = false
    private var closed = false

    override fun onReceivedClientCertRequest(view: WebView, request: ClientCertRequest) {
        val issuers = identity.chain.map { it.issuerX500Principal }
        val keyTypes = request.keyTypes
        val offered = if (identity.key.algorithm == "RSA") setOf("RSA") else setOf("EC", "ECDSA")
        val compatibleKey = keyTypes.isNullOrEmpty() || keyTypes.any { it in offered }
        val authorities = request.principals
        val compatibleIssuer = authorities.isNullOrEmpty() || authorities.any { it in issuers }
        if (!closed &&
            allows(request.host, request.port) &&
            compatibleKey &&
            compatibleIssuer
        ) {
            request.proceed(identity.key, identity.chain)
        } else {
            request.ignore()
        }
    }

    override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
        val target = request.url
        signIn?.let {
            // Stop at the client's redirect URI or where the sign-in leaves the deployment.
            val leaves = target.toString().startsWith(it.redirectUri) || !permits(target)
            if (leaves && request.isForMainFrame && !closed) {
                closed = true
                onSignInEnd(target)
            }
            return leaves
        }
        if (!closed && permits(target) && (verified || target.toString() == probe?.url)) {
            return false
        }
        // The first page of a window comes from a tap, but the request does not show it.
        val opening = window && !entryCommitted
        if (verified &&
            request.isForMainFrame &&
            (request.hasGesture() || opening) &&
            !permits(target) &&
            target.scheme != null &&
            target.scheme?.lowercase() !in LOCAL_SCHEMES
        ) {
            try {
                // Web links and app links such as tak:// open only in apps that accept browser links.
                view.context.startActivity(
                    Intent(Intent.ACTION_VIEW, target).addCategory(Intent.CATEGORY_BROWSABLE)
                )
            } catch (_: ActivityNotFoundException) {
                // No app on the device handles this link.
            }
            // A window for a link outside the deployment has nothing to show.
            if (opening && !closed) {
                closed = true
                onGone()
            }
        }
        if (!verified && request.isForMainFrame) fail()
        return true
    }

    override fun onPageFinished(view: WebView, url: String) {
        val expected = probe ?: return
        if (closed || verified || url != expected.url || view.url != url) return
        view.evaluateJavascript("document.body?.innerText.slice(0, 4097)") { value ->
            if (closed || verified || view.url != url) return@evaluateJavascript
            val text = runCatching { JSONTokener(value).nextValue() as? String }.getOrNull()
            if (text != null && confirmProbe(expected.expect, text.encodeToByteArray())) {
                verified = true
                view.loadUrl(entryUrl)
            } else {
                fail()
            }
        }
    }

    override fun onPageCommitVisible(view: WebView, url: String) {
        if (!closed && verified && !entryCommitted && url != probe?.url && permits(url.toUri())) {
            entryCommitted = true
            // The identity probe is outside the deployment's navigation history.
            view.clearHistory()
            onConfirmed()
        }
    }

    override fun onReceivedHttpError(
        view: WebView,
        request: WebResourceRequest,
        errorResponse: WebResourceResponse
    ) {
        if (request.isForMainFrame && !verified) fail()
    }

    override fun onReceivedError(
        view: WebView,
        request: WebResourceRequest,
        error: WebResourceError
    ) {
        // After the identity check, WebView shows its own error page for a failed load.
        if (request.isForMainFrame && !verified) fail()
    }

    // Without this, Android stops the app when the page process stops.
    override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean {
        if (!closed) {
            closed = true
            onGone()
        }
        return true
    }

    override fun onReceivedSslError(view: WebView, handler: SslErrorHandler, error: SslError) {
        handler.cancel()
        if (!verified) fail()
    }

    private fun fail() {
        if (closed) return
        closed = true
        onFailure()
    }

    private fun permits(uri: Uri): Boolean = isDeploymentUrl(origin, uri.toString())

    private fun allows(host: String?, port: Int): Boolean =
        host != null && isDeploymentUrl(origin, "https://$host:${if (port == -1) 443 else port}")
}

/** Black or white text, whichever reads better on the colour. */
private fun contrast(color: Int) =
    if (ColorUtils.calculateLuminance(Color.BLACK or color) > 0.179) Color.BLACK else Color.WHITE

private val LOCAL_SCHEMES =
    setOf("about", "blob", "content", "data", "file", "intent", "javascript")

/** Delete the website data of a deployment. Call it on the main thread, with no open browser. */
internal fun clearDeploymentData(id: String, done: () -> Unit) {
    if (!WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)) return done()
    val store = ProfileStore.getInstance()
    val deleted = try {
        store.deleteProfile(id)
    } catch (_: IllegalStateException) {
        false
    }
    val profile = if (deleted) null else store.getProfile(id)
    if (profile == null) return done()
    // Android still uses the profile. Delete what it holds.
    if (WebViewFeature.isFeatureSupported(WebViewFeature.DELETE_BROWSING_DATA)) {
        WebStorageCompat.deleteBrowsingData(profile.webStorage, Runnable::run) { done() }
    } else {
        profile.webStorage.deleteAllData()
        profile.cookieManager.removeAllCookies { done() }
    }
}
