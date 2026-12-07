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

/** Shows deployment pages in a second web view. The bridge web view never loads them. */
@CapacitorPlugin(name = "DeploymentBrowser")
class DeploymentBrowserPlugin : Plugin() {
    private val store get() = Store.get(context)
    private var browser: DeploymentBrowser? = null
    private var back: OnBackPressedCallback? = null
    private var pendingFiles: ValueCallback<Array<Uri>>? = null
    private lateinit var fileChooser: ActivityResultLauncher<Intent>

    override fun load() {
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
    fun open(call: PluginCall) = call.attempt {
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
        show(call, deployment, url, probe, null)
    }

    @PluginMethod
    fun close(call: PluginCall) {
        activity.runOnUiThread {
            destroy()
            call.resolve()
        }
    }

    @PluginMethod
    fun parseSignInLink(call: PluginCall) = call.answer {
        val (deployment, link) = signInTarget(call.required("link"))
        JSObject().put("id", deployment.id).put("host", link.url.toUri().authority)
    }

    @PluginMethod
    fun signIn(call: PluginCall) = call.attempt {
        // Check the link again. The first check was for the confirmation text only.
        val (deployment, link) = signInTarget(call.required("link"))
        show(call, deployment, link.url, null, link)
    }

    /** Close the browser of a deployment that the user removes. Call it on the main thread. */
    internal fun closeFor(id: String) {
        if (browser?.deployment?.id == id) destroy()
    }

    private fun signInTarget(link: String): Pair<Deployment, SignInLink> {
        val deployments = store.catalog.current().deployments
        val parsed = parseSignInLink(link, deployments.map { it.origin })
        return deployments.first { it.origin == parsed.origin } to parsed
    }

    private fun show(
        call: PluginCall,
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
                browser = DeploymentBrowser(
                    activity,
                    deployment,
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
                        call.resolve()
                    },
                    onFailure = {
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
