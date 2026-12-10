package fi.opendefence.nativeplugin

import android.app.Activity
import android.app.AlertDialog
import android.content.Context
import android.os.Looper
import android.text.InputFilter
import android.text.InputType
import android.view.View
import android.widget.Button
import android.widget.EditText
import android.widget.GridLayout
import android.widget.LinearLayout
import com.yubico.yubikit.android.YubiKitManager
import com.yubico.yubikit.android.transport.usb.UsbConfiguration
import com.yubico.yubikit.android.transport.usb.UsbYubiKeyDevice
import com.yubico.yubikit.core.application.InvalidPinException
import com.yubico.yubikit.core.smartcard.ApduException
import com.yubico.yubikit.core.smartcard.SW
import com.yubico.yubikit.core.smartcard.SmartCardConnection
import com.yubico.yubikit.core.util.Result
import com.yubico.yubikit.core.util.Tlvs
import com.yubico.yubikit.piv.KeyType
import com.yubico.yubikit.piv.ObjectId
import com.yubico.yubikit.piv.PinPolicy
import com.yubico.yubikit.piv.PivSession
import com.yubico.yubikit.piv.Slot
import com.yubico.yubikit.piv.TouchPolicy
import com.yubico.yubikit.piv.jca.PivProvider
import fi.opendefence.nativeplugin.core.EnrollmentException
import fi.opendefence.nativeplugin.core.KeyAlgorithm
import java.lang.ref.WeakReference
import java.security.KeyStore
import java.security.PrivateKey
import java.security.Security
import java.security.cert.CertificateFactory
import java.security.cert.X509Certificate
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch

/**
 * Keys on a security key with PIV, such as a YubiKey, over USB.
 *
 * The app makes each key in a free retired slot (82 to 95). It never touches the
 * slots 9a, 9c, 9d and 9e, which other programs use, nor a retired slot that holds
 * a key or a certificate. WebView signs the TLS handshake through the YubiKit JCA
 * provider, which opens the card for each signature.
 *
 * Key generation needs the PIV management key: the default key, or a key that the
 * card keeps behind the PIN, as Yubico Authenticator sets it up. Signatures need the
 * PIN. The app asks for it, and keeps it in memory until the user removes the card.
 */
internal object SecurityKey {
    private const val PREFIX = "piv:"
    /** The default PIV management key, for 3DES and AES-192. */
    // shortcut: a custom management key without PIN protection is not supported, ask for it if users need that.
    private val DEFAULT_MANAGEMENT_KEY = ByteArray(24) { (it % 8 + 1).toByte() }
    private val RETIRED = (0x82..0x95).map(Slot::fromValue)
    /** The PIVMAN protected data and its management key, as ykman writes them. */
    private const val TAG_PROTECTED = 0x88
    private const val TAG_MANAGEMENT_KEY = 0x89
    /** A PIV PIN has at most 8 characters. The field takes a few more, so a wrong PIN is not cut to a valid length. */
    private const val PIN_LIMIT = 16

    /** One card operation at a time: a second USB connection fails while one is open. */
    private val lock = Any()
    @Volatile private var device: UsbYubiKeyDevice? = null
    /** The PIN the card took. A refused PIN is dropped, so the app never tries it again. */
    @Volatile private var pin: CharArray? = null
    /** The activity that shows the PIN prompt. */
    @Volatile var host: WeakReference<Activity>? = null
    private val removed = CopyOnWriteArrayList<() -> Unit>()
    private var started = false

    /** For WebView: it finds this provider when it signs with a key from [privateKey]. */
    private val provider: PivProvider by lazy {
        PivProvider { answer: com.yubico.yubikit.core.util.Callback<Result<PivSession, Exception>> ->
            var answered = false
            try {
                with { session ->
                    answered = true
                    answer.invoke(Result.success(session))
                }
            } catch (error: Exception) {
                if (!answered) answer.invoke(Result.failure(error))
            }
        }.also { Security.addProvider(it) }
    }

    /** Follow the security keys that the user plugs in. Android asks the user for access once per key. */
    fun start(context: Context) = synchronized(this) {
        if (started) return
        started = true
        YubiKitManager(context.applicationContext).startUsbDiscovery(UsbConfiguration()) { found ->
            device = found
            found.setOnClosed {
                if (device === found) {
                    device = null
                    pin?.fill('\u0000')
                    pin = null
                }
                removed.forEach { it() }
            }
        }
    }

    /** Run the listener on a USB thread when the user removes a security key. */
    fun onRemoved(listener: () -> Unit) {
        removed.add(listener)
    }

    fun attached(): Boolean = device != null

    fun isReference(reference: String) = reference.startsWith(PREFIX)

    /** Whether the security key of the key reference is plugged in. */
    fun present(reference: String): Boolean = attached() && try {
        with { session -> session.serialNumber == parse(reference).first }
    } catch (_: Exception) {
        false
    }

    /** Make a key pair in a free retired slot. Return the key reference and the SPKI. */
    fun generate(algorithm: KeyAlgorithm): Pair<String, ByteArray> = with { session ->
        val keyType = when (algorithm) {
            KeyAlgorithm.ECDSA_P384 -> KeyType.ECCP384
            KeyAlgorithm.RSA4096 -> KeyType.RSA4096
            KeyAlgorithm.RSA2048 -> KeyType.RSA2048
        }
        // shortcut: firmware before 5.3 cannot show a key without a certificate, so the app does not use it. Read the attestation if users need such keys.
        val supported = session.supports(PivSession.FEATURE_METADATA) && runCatching {
            session.checkKeySupport(keyType, PinPolicy.DEFAULT, TouchPolicy.DEFAULT, true)
        }.isSuccess
        if (!supported) throw EnrollmentException.HardwareUnavailable()
        val slot = RETIRED.firstOrNull { session.free(it) }
            ?: throw EnrollmentException.HardwareUnavailable()
        session.asOfficer()
        val key = try {
            session.generateKey(slot, keyType, PinPolicy.DEFAULT, TouchPolicy.DEFAULT)
        } catch (_: Exception) {
            throw EnrollmentException.HardwareUnavailable()
        }
        reference(session.serialNumber, slot) to key.toPublicKey().encoded
    }

    /**
     * The key of a slot, for a signature. The first key of a card session asks for the
     * PIN. With [expectedSpki], the slot must hold that public key.
     */
    fun privateKey(reference: String, expectedSpki: ByteArray? = null): PrivateKey {
        val slot = with { session ->
            val slot = session.slotOf(reference)
            if (expectedSpki != null && !session.publicKey(slot).contentEquals(expectedSpki)) {
                throw EnrollmentException.KeyUnavailable()
            }
            session.unlock()
            slot
        }
        val keys = KeyStore.getInstance("YKPiv", provider).apply { load(null) }
        return keys.getKey(slot.stringAlias, pin) as? PrivateKey
            ?: throw EnrollmentException.KeyUnavailable()
    }

    /** Keep the device certificate in the slot of its key, so the slot shows its callsign and deployment. */
    fun storeCertificate(reference: String, der: ByteArray) = with { session ->
        val slot = session.slotOf(reference)
        val certificate = CertificateFactory.getInstance("X.509")
            .generateCertificate(der.inputStream()) as X509Certificate
        session.asOfficer()
        session.putCertificate(slot, certificate)
    }

    /** A retired slot with a key or a certificate. */
    class UsedSlot(val reference: String, val slot: Slot, val certificate: X509Certificate?)

    /** The retired slots in use on the plugged-in card. Reading them needs no PIN. */
    fun used(): List<UsedSlot> = with { session ->
        RETIRED.filterNot { session.free(it) }.map { slot ->
            UsedSlot(
                reference(session.serialNumber, slot),
                slot,
                runCatching { session.getCertificate(slot) }.getOrNull()
            )
        }
    }

    /** The key reference of a retired slot, such as "82", on the plugged-in card. */
    fun referenceOf(slotName: String): String = with { session ->
        val slot = runCatching { Slot.fromStringAlias(slotName) }.getOrNull()
            ?.takeIf { it in RETIRED } ?: throw EnrollmentException.KeyUnavailable()
        reference(session.serialNumber, slot)
    }

    /** The SPKI and the certificate of a slot. */
    fun keyAndCertificate(reference: String): Pair<ByteArray, ByteArray> = with { session ->
        val slot = session.slotOf(reference)
        val certificate = runCatching { session.getCertificate(slot).encoded }.getOrNull()
            ?: throw EnrollmentException.InvalidCertificate()
        session.publicKey(slot) to certificate
    }

    /**
     * Remove the key and the certificate of the slot. With [spki], only if the slot
     * still holds that key.
     */
    fun clear(reference: String, spki: ByteArray?) = with { session ->
        val slot = session.slotOf(reference)
        // Another key in the slot, such as after another device cleared it, stays.
        if (spki != null && !session.publicKey(slot).contentEquals(spki)) return@with
        session.asOfficer()
        if (session.supports(PivSession.FEATURE_MOVE_KEY)) {
            session.deleteKey(slot)
        } else {
            // Older firmware cannot delete a key. A new key over it removes the old one.
            session.generateKey(slot, KeyType.ECCP384, PinPolicy.DEFAULT, TouchPolicy.DEFAULT)
        }
        session.deleteCertificate(slot)
    }

    /** Run work with the plugged-in card. */
    private fun <T> with(work: (PivSession) -> T): T = synchronized(lock) {
        val current = device ?: throw EnrollmentException.HardwareUnavailable()
        try {
            current.openConnection(SmartCardConnection::class.java).use { work(PivSession(it)) }
        } catch (error: EnrollmentException) {
            throw error
        } catch (_: Exception) {
            throw EnrollmentException.KeyUnavailable()
        }
    }

    private fun reference(serial: Int, slot: Slot) = "$PREFIX$serial:${slot.stringAlias}"

    /** The serial and the retired slot of a key reference. Reject any other slot. */
    internal fun parse(reference: String): Pair<Int, Slot> {
        val parts = reference.removePrefix(PREFIX).split(':')
        val serial = parts.getOrNull(0)?.toIntOrNull()
        val slot = parts.getOrNull(1)?.let { runCatching { Slot.fromStringAlias(it) }.getOrNull() }
        if (!isReference(reference) || parts.size != 2 || serial == null || slot !in RETIRED) {
            throw EnrollmentException.KeyUnavailable()
        }
        return serial to slot!!
    }

    /** The slot of the key reference, on this card only. */
    private fun PivSession.slotOf(reference: String): Slot {
        val (serial, slot) = parse(reference)
        if (serialNumber != serial) throw EnrollmentException.KeyUnavailable()
        return slot
    }

    private fun PivSession.publicKey(slot: Slot): ByteArray =
        getSlotMetadata(slot).publicKeyValues.toPublicKey().encoded

    private fun PivSession.free(slot: Slot) =
        missing { getSlotMetadata(slot) } && missing { getCertificate(slot) }

    private fun missing(read: () -> Any): Boolean = try {
        read()
        false
    } catch (error: ApduException) {
        error.sw == SW.REFERENCED_DATA_NOT_FOUND || error.sw == SW.FILE_NOT_FOUND
    } catch (_: Exception) {
        // An unreadable object counts as in use.
        false
    }

    /** Authenticate with the default management key, or else with the key that the card keeps behind the PIN. */
    private fun PivSession.asOfficer() {
        if (runCatching { authenticate(DEFAULT_MANAGEMENT_KEY) }.isSuccess) return
        unlock()
        val key = try {
            val stored = Tlvs.unpackValue(TAG_PROTECTED, getObject(ObjectId.PIVMAN_PROTECTED_DATA))
            Tlvs.decodeMap(stored)[TAG_MANAGEMENT_KEY]
        } catch (_: Exception) {
            null
        } ?: throw EnrollmentException.HardwareUnavailable()
        authenticate(key)
    }

    /** Verify the PIN, asking the user if the app has none. */
    private fun PivSession.unlock() {
        var message = "Enter the PIN of your security key."
        while (true) {
            val given = pin ?: ask(message) ?: throw EnrollmentException.KeyUnavailable()
            try {
                verifyPin(given)
                pin = given
                return
            } catch (error: InvalidPinException) {
                pin = null
                if (error.attemptsRemaining == 0) throw EnrollmentException.KeyUnavailable()
                message = "Wrong PIN. ${error.attemptsRemaining} tries left."
            }
        }
    }

    /** Ask the user for the PIN. Return null if the user cancels. Never call this on the main thread. */
    // shortcut: the prompt is in English only, translate it when the security key leaves the prototype stage.
    private fun ask(message: String): CharArray? {
        val activity = host?.get()?.takeUnless { it.isFinishing || it.isDestroyed } ?: return null
        if (Looper.myLooper() == Looper.getMainLooper()) return null
        var answer: CharArray? = null
        val done = CountDownLatch(1)
        activity.runOnUiThread {
            val field = EditText(activity).apply {
                // shortcut: digits only, though PIV allows any ASCII PIN. Add letter keys if users have letters in the PIN.
                inputType = InputType.TYPE_CLASS_NUMBER or InputType.TYPE_NUMBER_VARIATION_PASSWORD
                // A YubiKey is also a USB keyboard, so Android hides its own keyboard. The dialog has keys.
                showSoftInputOnFocus = false
                filters = arrayOf(InputFilter.LengthFilter(PIN_LIMIT))
                importantForAutofill = View.IMPORTANT_FOR_AUTOFILL_NO
                hint = "PIN"
            }
            val pad = GridLayout(activity).apply {
                columnCount = 3
                (('1'..'9').map(Char::toString) + listOf("", "0", "\u232B")).forEach { key ->
                    val button = Button(activity, null, android.R.attr.borderlessButtonStyle).apply {
                        text = key
                        textSize = 22f
                        if (key.isEmpty()) visibility = View.INVISIBLE
                        if (key == "\u232B") contentDescription = "Delete"
                        setOnClickListener {
                            val text = field.text
                            when {
                                key != "\u232B" -> field.append(key)
                                text.isNotEmpty() -> text.delete(text.length - 1, text.length)
                            }
                        }
                    }
                    // Only the columns share the width. Weighted rows would fill the dialog height.
                    val row = GridLayout.spec(GridLayout.UNDEFINED)
                    val column = GridLayout.spec(GridLayout.UNDEFINED, 1f)
                    addView(button, GridLayout.LayoutParams(row, column).apply { width = 0 })
                }
            }
            val margin = (24 * activity.resources.displayMetrics.density).toInt()
            val content = LinearLayout(activity).apply {
                orientation = LinearLayout.VERTICAL
                setPadding(margin, 0, margin, 0)
                addView(field)
                addView(pad)
            }
            val dialog = AlertDialog.Builder(activity)
                .setTitle("Security key")
                .setMessage(message)
                .setView(content)
                .setPositiveButton(android.R.string.ok) { _, _ ->
                    answer = field.text.toString().toCharArray()
                }
                .setNegativeButton(android.R.string.cancel, null)
                .setOnDismissListener { done.countDown() }
                .create()
            dialog.setOnShowListener { field.requestFocus() }
            try {
                dialog.show()
            } catch (_: Exception) {
                // The activity closed. Without this the worker thread waits for good.
                done.countDown()
            }
        }
        done.await()
        return answer
    }
}
