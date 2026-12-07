package fi.opendefence.nativeplugin

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyInfo
import android.security.keystore.KeyProperties
import java.security.GeneralSecurityException
import java.security.Key
import java.security.KeyFactory
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.PrivateKey
import java.security.ProviderException
import java.security.Signature
import java.security.spec.AlgorithmParameterSpec
import java.security.spec.ECGenParameterSpec
import java.security.spec.RSAKeyGenParameterSpec
import fi.opendefence.nativeplugin.core.DeviceKey
import fi.opendefence.nativeplugin.core.EnrollmentException
import fi.opendefence.nativeplugin.core.KeyAlgorithm
import fi.opendefence.nativeplugin.core.KeyProtection
import fi.opendefence.nativeplugin.core.KeyProvider
import fi.opendefence.nativeplugin.core.KeySecurity

private const val KEYSTORE = "AndroidKeyStore"
/** The device key of one deployment. Each deployment has its own alias. */
internal class DeviceKeys(private val alias: String) : KeyProvider {
    /** StrongBox is the secure element. Android Keystore reports the protection it used. */
    override fun create(algorithm: KeyAlgorithm, protection: KeyProtection): DeviceKey {
        val store = keyStore()
        if (store.containsAlias(alias)) store.deleteEntry(alias)
        try {
            val spec = KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_SIGN)
                .setAlgorithmParameterSpec(algorithm.parameters())
                .setDigests(
                    KeyProperties.DIGEST_SHA256,
                    KeyProperties.DIGEST_SHA384,
                    KeyProperties.DIGEST_SHA512
                )
                .setIsStrongBoxBacked(protection == KeyProtection.SECURE_ELEMENT)
            if (algorithm.keyType() == KeyProperties.KEY_ALGORITHM_RSA) {
                spec.setSignaturePaddings(
                    KeyProperties.SIGNATURE_PADDING_RSA_PKCS1,
                    KeyProperties.SIGNATURE_PADDING_RSA_PSS
                )
            }
            KeyPairGenerator.getInstance(algorithm.keyType(), KEYSTORE).apply {
                initialize(spec.build())
                generateKeyPair()
            }
        } catch (_: GeneralSecurityException) {
            throw EnrollmentException.HardwareUnavailable()
        } catch (_: ProviderException) {
            throw EnrollmentException.HardwareUnavailable()
        }
        val privateKey = getPrivateKey(store, alias)
        val publicKey = store.getCertificate(alias)?.publicKey
            ?: throw EnrollmentException.KeyUnavailable()
        return DeviceKey(alias, algorithm, publicKey.encoded, securityLevel(privateKey))
    }

    override fun signCsr(reference: String, message: ByteArray): ByteArray = try {
        val key = getPrivateKey(keyStore(), reference)
        requireKnownStorage(key)
        Signature.getInstance(csrSignature(key)).run {
            initSign(key)
            update(message)
            sign()
        }
    } catch (_: GeneralSecurityException) {
        throw EnrollmentException.KeyUnavailable()
    }

    fun matchingPrivateKey(reference: String, expectedSpki: ByteArray): PrivateKey {
        val store = keyStore()
        val key = getPrivateKey(store, reference)
        requireKnownStorage(key)
        val spki = store.getCertificate(reference)?.publicKey?.encoded
        if (spki == null || !spki.contentEquals(expectedSpki)) {
            throw EnrollmentException.KeyUnavailable()
        }
        return key
    }

    override fun remove() {
        try {
            keyStore().deleteEntry(alias)
        } catch (_: GeneralSecurityException) {
            throw EnrollmentException.KeyUnavailable()
        }
    }

    private fun getPrivateKey(store: KeyStore, reference: String): PrivateKey {
        if (reference != alias) throw EnrollmentException.KeyUnavailable()
        return store.getKey(reference, null) as? PrivateKey
            ?: throw EnrollmentException.KeyUnavailable()
    }

    private fun requireKnownStorage(key: PrivateKey) {
        if (securityLevel(key) ==
            KeySecurity.UNVERIFIED
        ) {
            throw EnrollmentException.HardwareUnavailable()
        }
    }

    private fun securityLevel(privateKey: PrivateKey): KeySecurity {
        val info = try {
            KeyFactory.getInstance(
                privateKey.algorithm,
                KEYSTORE
            ).getKeySpec(privateKey, KeyInfo::class.java)
        } catch (_: GeneralSecurityException) {
            return KeySecurity.UNVERIFIED
        }
        return when (info.securityLevel) {
            KeyProperties.SECURITY_LEVEL_TRUSTED_ENVIRONMENT -> KeySecurity.TEE
            KeyProperties.SECURITY_LEVEL_STRONGBOX -> KeySecurity.STRONG_BOX
            KeyProperties.SECURITY_LEVEL_SOFTWARE -> KeySecurity.SOFTWARE
            else -> KeySecurity.UNVERIFIED
        }
    }
}

internal fun KeyAlgorithm.keyType(): String = when (this) {
    KeyAlgorithm.RSA4096, KeyAlgorithm.RSA2048 -> KeyProperties.KEY_ALGORITHM_RSA
    KeyAlgorithm.ECDSA_P384 -> KeyProperties.KEY_ALGORITHM_EC
}

internal fun KeyAlgorithm.parameters(): AlgorithmParameterSpec = when (this) {
    KeyAlgorithm.RSA4096 -> RSAKeyGenParameterSpec(4096, RSAKeyGenParameterSpec.F4)
    KeyAlgorithm.RSA2048 -> RSAKeyGenParameterSpec(2048, RSAKeyGenParameterSpec.F4)
    KeyAlgorithm.ECDSA_P384 -> ECGenParameterSpec("secp384r1")
}

/** The CSR signature that the enrollment core expects for this key type. */
internal fun csrSignature(key: Key): String =
    if (key.algorithm == KeyProperties.KEY_ALGORITHM_RSA) "SHA384withRSA" else "SHA384withECDSA"

internal fun keyStore(): KeyStore = KeyStore.getInstance(KEYSTORE).apply { load(null) }
