package fi.opendefence.nativeplugin

import androidx.webkit.WebViewFeature
import com.getcapacitor.JSArray
import com.getcapacitor.JSObject
import com.getcapacitor.Plugin
import com.getcapacitor.PluginCall
import com.getcapacitor.PluginMethod
import com.getcapacitor.annotation.CapacitorPlugin
import fi.opendefence.nativeplugin.core.Deployment
import fi.opendefence.nativeplugin.core.IdentityPhase
import fi.opendefence.nativeplugin.core.IdentityStatus
import fi.opendefence.nativeplugin.core.KeyAlgorithm
import fi.opendefence.nativeplugin.core.KeySecurity
import fi.opendefence.nativeplugin.core.parseEnrollmentInput
import java.util.UUID
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/** The deployment list, and the device key and certificate of each deployment. */
@CapacitorPlugin(name = "DeviceIdentity")
class DeviceIdentityPlugin : Plugin() {
    private val store get() = Store.get(context)

    @PluginMethod
    fun parseInvite(call: PluginCall) = call.answer {
        val invite =
            parseEnrollmentInput(call.getString("deployment") ?: "", call.getString("code") ?: "")
        JSObject()
            .put("origin", invite.bootstrapOrigin)
            .put("code", invite.code)
            .put("guidesOff", invite.guidesOff)
    }

    @PluginMethod
    fun listDeployments(call: PluginCall) = call.answer {
        val list = store.catalog.current()
        val items = JSArray()
        list.deployments.forEach { items.put(it.json()) }
        JSObject().put("deployments", items).apply { list.selected?.let { put("selected", it) } }
    }

    @PluginMethod
    fun addDeployment(call: PluginCall) = call.answer {
        // Each deployment keeps its website data in its own WebView profile.
        if (!WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)) {
            throw PluginError("WebViewTooOld", "Update Android System WebView to add a deployment.")
        }
        val list = store.catalog.add(call.required("origin"), UUID.randomUUID().toString())
        list.deployments.first { it.id == list.selected }.json()
    }

    @PluginMethod
    fun renameDeployment(call: PluginCall) = call.answer {
        store.catalog.rename(call.required("id"), call.required("name"))
        null
    }

    @PluginMethod
    fun selectDeployment(call: PluginCall) = call.answer {
        store.catalog.select(call.getString("id"))
        null
    }

    @PluginMethod
    fun removeDeployment(call: PluginCall) = call.answer {
        val id = store.deployment(call.required("id")).id
        val cleared = CountDownLatch(1)
        activity.runOnUiThread {
            // A profile in use cannot be deleted. Close its browser first.
            (bridge.getPlugin("DeploymentBrowser")?.instance as? DeploymentBrowserPlugin)
                ?.closeFor(id)
            clearDeploymentData(id) { cleared.countDown() }
        }
        cleared.await(10, TimeUnit.SECONDS)
        store.remove(id)
        null
    }

    @PluginMethod
    fun prepareCsr(call: PluginCall) = call.answer {
        val prepared = store.identity(call.required("id"))
            .prepareCsr(call.required("commonName"), call.required("rootPem"))
        prepared.status.json().put("csrPem", prepared.csrPem)
    }

    @PluginMethod
    fun installChain(call: PluginCall) = call.answer {
        store.identity(call.required("id")).installChain(call.required("chainPem")).json()
    }

    @PluginMethod
    fun status(call: PluginCall) = call.answer {
        store.identity(call.required("id")).status().json()
    }

    @PluginMethod
    fun getSession(call: PluginCall) = call.answer {
        val value = store.session(call.required("id")).read()?.decodeToString()
        JSObject().apply { value?.let { put("value", it) } }
    }

    @PluginMethod
    fun setSession(call: PluginCall) = call.answer {
        val session = store.session(call.required("id"))
        val value = call.getString("value")
        if (value == null) session.remove() else session.write(value.encodeToByteArray())
        null
    }
}

private fun Deployment.json() = JSObject()
    .put("id", id)
    .put("origin", origin)
    .put("name", name)
    .put("color", color.toLong())

private fun IdentityStatus.json() = JSObject().apply {
    put(
        "phase",
        when (phase) {
            IdentityPhase.NONE -> "none"
            IdentityPhase.CSR_READY -> "csrReady"
            IdentityPhase.READY -> "ready"
        }
    )
    commonName?.let { put("commonName", it) }
    algorithm?.let {
        put(
            "algorithm",
            when (it) {
                KeyAlgorithm.RSA4096 -> "rsa4096"
                KeyAlgorithm.RSA2048 -> "rsa2048"
                KeyAlgorithm.ECDSA_P384 -> "ecdsaP384"
            }
        )
    }
    keySecurity?.let {
        put(
            "keySecurity",
            when (it) {
                KeySecurity.SECURE_ENCLAVE -> "secureEnclave"
                KeySecurity.STRONG_BOX -> "strongBox"
                KeySecurity.SECURITY_KEY -> "securityKey"
                KeySecurity.TEE -> "tee"
                KeySecurity.SOFTWARE -> "software"
                // The core rejects a key with unknown storage before it saves a status.
                KeySecurity.UNVERIFIED -> "software"
            }
        )
    }
    notAfter?.let { put("notAfter", it.toLong()) }
}
