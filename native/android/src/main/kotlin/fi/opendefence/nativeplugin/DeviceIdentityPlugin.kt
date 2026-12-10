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
import android.net.http.SslCertificate
import fi.opendefence.nativeplugin.core.EnrollmentException
import java.lang.ref.WeakReference
import java.security.cert.X509Certificate
import java.util.Date
import java.util.UUID
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/** The deployment list, and the device key and certificate of each deployment. */
@CapacitorPlugin(name = "DeviceIdentity")
class DeviceIdentityPlugin : Plugin() {
    private val store get() = Store.get(context)

    override fun load() {
        SecurityKey.host = WeakReference(activity)
        SecurityKey.start(context)
    }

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
        val identity = store.identity(call.required("id"))
        val status = identity.installChain(call.required("chainPem"))
        // A key on a security key gets the certificate in its slot, so the slot shows
        // its callsign and deployment even after this app loses its data.
        val credentials = identity.credentials()
        val leaf = credentials.certificateChain.firstOrNull()
        if (SecurityKey.isReference(credentials.keyReference) && leaf != null) {
            runCatching { SecurityKey.storeCertificate(credentials.keyReference, leaf) }
        }
        status.json()
    }

    @PluginMethod
    fun status(call: PluginCall) = call.answer {
        val identity = store.identity(call.required("id"))
        val reference = runCatching { identity.credentials().keyReference }.getOrNull()
        identity.status().json().apply {
            if (reference != null && SecurityKey.isReference(reference) && !SecurityKey.present(reference)) {
                put("keyMissing", true)
            }
        }
    }

    /**
     * The security key slots of the deployments on this device, by key reference, with
     * the id of each deployment. A slot counts also before approval and after expiry.
     */
    private fun slotsInUse(): Map<String, String> = store.catalog.current().deployments
        .mapNotNull { deployment ->
            store.identity(deployment.id).keyReference()
                ?.takeIf(SecurityKey::isReference)
                ?.let { it to deployment.id }
        }.toMap()

    /** The plugged-in security key and its retired slots in use. */
    @PluginMethod
    fun securityKey(call: PluginCall) = call.answer {
        val slots = JSArray()
        if (!SecurityKey.attached()) return@answer JSObject().put("present", false).put("slots", slots)
        val inUse = slotsInUse()
        val now = Date()
        SecurityKey.used().forEach { used ->
            val owner = inUse[used.reference]
            val slot = JSObject().put("slot", used.slot.stringAlias).put("inUse", owner != null)
            owner?.let { slot.put("deployment", it) }
            used.certificate?.let { certificate ->
                certificateNames(certificate)?.let { (callsign, issuer) ->
                    slot.put("callsign", callsign)
                        .put("issuer", issuer)
                        .put("expired", certificate.notAfter.before(now))
                }
            }
            slots.put(slot)
        }
        JSObject().put("present", true).put("slots", slots)
    }

    /** Clear a retired slot that no deployment on this device uses. */
    @PluginMethod
    fun clearSecurityKeySlot(call: PluginCall) = call.answer {
        val reference = SecurityKey.referenceOf(call.required("slot"))
        if (reference in slotsInUse()) throw EnrollmentException.KeyUnavailable()
        SecurityKey.clear(reference, null)
        null
    }

    /**
     * Give an entry the key and the certificate in a slot that another device enrolled.
     * The app writes no slot file, so removing the entry leaves the key on the security key.
     */
    @PluginMethod
    fun adoptSecurityKeySlot(call: PluginCall) = call.answer {
        val identity = store.identity(call.required("id"))
        val reference = SecurityKey.referenceOf(call.required("slot"))
        if (reference in slotsInUse()) throw EnrollmentException.KeyUnavailable()
        val (spki, leaf) = SecurityKey.keyAndCertificate(reference)
        identity.adopt(
            reference,
            KeySecurity.SECURITY_KEY,
            spki,
            leaf,
            call.required("intermediatesPem"),
            call.required("rootPem")
        ).json()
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

/**
 * The common names of the subject and the issuer. The placeholder certificate of a
 * PIV key generation names itself, and an attestation names no deployment.
 */
private fun certificateNames(certificate: X509Certificate): Pair<String, String>? {
    val names = SslCertificate(certificate)
    val subject = names.issuedTo.cName.takeIf { it.isNotEmpty() } ?: return null
    val issuer = names.issuedBy.cName.takeIf { it.isNotEmpty() } ?: return null
    return (subject to issuer).takeIf { subject != issuer && issuer != "Yubico PIV Attestation" }
}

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
    if (adopted) put("adopted", true)
}
