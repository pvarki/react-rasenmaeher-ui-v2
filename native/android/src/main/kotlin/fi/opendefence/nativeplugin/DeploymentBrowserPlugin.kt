package fi.opendefence.nativeplugin

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.Intent
import android.net.Uri
import android.view.View
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebView
import androidx.activity.OnBackPressedCallback
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.net.toUri
import androidx.webkit.WebViewFeature
import com.getcapacitor.JSArray
import com.getcapacitor.JSObject
import com.getcapacitor.Plugin
import com.getcapacitor.PluginCall
import com.getcapacitor.PluginMethod
import com.getcapacitor.annotation.CapacitorPlugin
import fi.opendefence.nativeplugin.core.Deployment
import fi.opendefence.nativeplugin.core.SignInLink
import fi.opendefence.nativeplugin.core.isDeploymentUrl
import fi.opendefence.nativeplugin.core.parseSignInLink
import java.security.cert.CertificateFactory
import java.security.cert.X509Certificate
import java.util.concurrent.atomic.AtomicInteger

/** Shows deployment pages in a second web view. The bridge web view never loads them. */
@CapacitorPlugin(name = "DeploymentBrowser")
class DeploymentBrowserPlugin : Plugin() {
    private val store get() = Store.get(context)
    private var browser: DeploymentBrowser? = null
    /** The open browser signs with a key on a security key. */
    private var onSecurityKey = false
    /** The open or signIn call of the browser until its first page is visible. */
    private var pending: PluginCall? = null
    /** Each open, signIn and close takes a new number. Only the newest may show a browser. */
    private val generation = AtomicInteger()
    private var back: OnBackPressedCallback? = null
    private var pendingFiles: ValueCallback<Array<Uri>>? = null
    private lateinit var fileChooser: ActivityResultLauncher<Intent>

    override fun load() {
        SecurityKey.onRemoved {
            activity.runOnUiThread {
                val open = browser
                if (open != null && onSecurityKey) closed(open.deployment.id, "keyRemoved")
            }
        }
        fileChooser =
            bridge.registerForActivityResult(ActivityResultContracts.StartActivityForResult()) {
                // parseResult reads only one file. A multiple selection comes as clip data.
                val clips = it.data?.clipData
                val files =
                    if (it.resultCode == Activity.RESULT_OK && clips != null) {
                        Array(clips.itemCount) { i -> clips.getItemAt(i).uri }
                    } else {
                        WebChromeClient.FileChooserParams.parseResult(it.resultCode, it.data)
                    }
                pendingFiles?.onReceiveValue(files)
                pendingFiles = null
            }
    }

    @PluginMethod
    fun open(call: PluginCall) {
        val ticket = generation.incrementAndGet()
        call.attempt { open(call, ticket) }
    }

    private fun open(call: PluginCall, ticket: Int) {
        val deployment = store.deployment(call.required("id"))
        val url = call.required("url")
        val probe = call.getObject("probe")?.let { options ->
            val expect = options.getJSObject("expect") ?: JSObject()
            Probe(
                options.getString("url") ?: "",
                expect.keys().asSequence().associateWith { expect.getString(it) ?: "" }
            )
        }
        // The plugin reads the deployment domain from its own saved list.
        if (listOfNotNull(url, probe?.url).any { !isDeploymentUrl(deployment.origin, it) }) {
            throw PluginError("InvalidUrl", "The URL is not inside the deployment domain.")
        }
        // Resolve the call when the first page is visible. Reject it if the server does
        // not confirm the identity.
        show(call, ticket, deployment, url, probe, null)
    }

    @PluginMethod
    fun close(call: PluginCall) {
        generation.incrementAndGet()
        activity.runOnUiThread {
            destroy()
            call.resolve()
        }
    }

    @PluginMethod
    fun parseSignInLink(call: PluginCall) = call.answer {
        val (deployments, link) = signInTargets(call.required("link"))
        val ids = JSArray()
        deployments.forEach { ids.put(it.id) }
        JSObject().put("ids", ids).put("host", link.url.toUri().authority)
    }

    @PluginMethod
    fun signIn(call: PluginCall) {
        val ticket = generation.incrementAndGet()
        call.attempt { signIn(call, ticket) }
    }

    private fun signIn(call: PluginCall, ticket: Int) {
        // Check the link again. The first check was for the confirmation text only.
        val (deployments, link) = signInTargets(call.required("link"))
        val id = call.required("id")
        val deployment = deployments.firstOrNull { it.id == id }
            ?: throw PluginError("InvalidSignInLink", "The link is not for this deployment.")
        show(call, ticket, deployment, link.url, null, link)
    }

    /** Close the browser of a deployment that the user removes. Call it on the main thread. */
    internal fun closeFor(id: String) {
        // Also stop a browser of this deployment that is not visible yet.
        generation.incrementAndGet()
        if (browser?.deployment?.id == id) destroy()
    }

    /** The entries of the deployment that the link belongs to. A device can have several. */
    private fun signInTargets(link: String): Pair<List<Deployment>, SignInLink> {
        val deployments = store.catalog.current().deployments
        val parsed = parseSignInLink(link, deployments.map { it.origin }.distinct())
        return deployments.filter { it.origin == parsed.origin } to parsed
    }

    private fun show(
        call: PluginCall,
        ticket: Int,
        deployment: Deployment,
        url: String,
        probe: Probe?,
        signIn: SignInLink?
    ) {
        // Each deployment keeps its website data in its own WebView profile.
        if (!WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)) {
            throw PluginError("WebViewTooOld", "Update Android System WebView.")
        }
        val credentials = store.identity(deployment.id).credentials()
        val certificates = CertificateFactory.getInstance("X.509")
        val chain = credentials.certificateChain.map {
            certificates.generateCertificate(it.inputStream()) as X509Certificate
        }.toTypedArray()
        val key = store.keys(deployment.id)
            .matchingPrivateKey(credentials.keyReference, chain.first().publicKey.encoded)
        activity.runOnUiThread {
            destroy()
            // WebView remembers the answer to a certificate request. Forget the last identity.
            WebView.clearClientCertPreferences {
                // A newer open, signIn or close came while the browser was not visible yet.
                if (ticket != generation.get()) {
                    call.reject("The deployment browser closed.", "Closed")
                    return@clearClientCertPreferences
                }
                // Never lose the reference to a browser that holds a device key.
                destroy()
                pending = call
                onSecurityKey = SecurityKey.isReference(credentials.keyReference)
                browser = DeploymentBrowser(
                    activity,
                    deployment,
                    credentials.commonName,
                    BrowserIdentity(key, chain),
                    url,
                    probe,
                    signIn,
                    call.getString("barLabel") ?: "Deployments",
                    ::chooseFiles,
                    onReady = {
                        // A screen reader must not read the bundle page under the browser.
                        bridge.webView.importantForAccessibility =
                            View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS
                        pending = null
                        call.resolve()
                    },
                    onFailure = {
                        pending = null
                        destroy()
                        call.reject(
                            "The deployment did not confirm the identity of this device.",
                            "IdentityFailed"
                        )
                    },
                    onSignInEnd = { target ->
                        try {
                            // Give the result to the client app. Only apps that accept
                            // browser links get it.
                            activity.startActivity(
                                Intent(Intent.ACTION_VIEW, target)
                                    .addCategory(Intent.CATEGORY_BROWSABLE)
                            )
                        } catch (_: ActivityNotFoundException) {
                            // No app accepts the redirect URI.
                        }
                        closed(deployment.id, "signInEnd")
                    },
                    openDeployments = { closed(deployment.id, "deployments") }
                )
                back = object : OnBackPressedCallback(true) {
                    override fun handleOnBackPressed() {
                        browser?.back()
                    }
                }.also(activity.onBackPressedDispatcher::addCallback)
            }
        }
    }

    private fun closed(id: String, reason: String) {
        destroy()
        notifyListeners("closed", JSObject().put("id", id).put("reason", reason))
    }

    private fun destroy() {
        pending?.reject("The deployment browser closed.", "Closed")
        pending = null
        back?.remove()
        back = null
        pendingFiles?.onReceiveValue(null)
        pendingFiles = null
        browser?.destroy()
        browser = null
        bridge.webView.importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_YES
    }

    private fun chooseFiles(
        callback: ValueCallback<Array<Uri>>,
        params: WebChromeClient.FileChooserParams
    ): Boolean {
        pendingFiles?.onReceiveValue(null)
        pendingFiles = callback
        return try {
            val multiple = params.mode == WebChromeClient.FileChooserParams.MODE_OPEN_MULTIPLE
            fileChooser.launch(
                params.createIntent().putExtra(Intent.EXTRA_ALLOW_MULTIPLE, multiple)
            )
            true
        } catch (_: ActivityNotFoundException) {
            pendingFiles = null
            false
        }
    }

    override fun handleOnDestroy() {
        destroy()
    }
}
