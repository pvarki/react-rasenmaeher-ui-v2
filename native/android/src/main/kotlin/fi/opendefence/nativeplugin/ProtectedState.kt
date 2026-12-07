package fi.opendefence.nativeplugin

import android.annotation.SuppressLint
import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import java.security.GeneralSecurityException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import fi.opendefence.nativeplugin.core.EnrollmentException
import fi.opendefence.nativeplugin.core.StateStorage

private const val STATE_ALIAS = "opendefence-state"
private const val IV_LENGTH = 12

internal class ProtectedState(context: Context, private val account: String) :
    StateStorage {
    private val preferences = context.getSharedPreferences("enrollment", Context.MODE_PRIVATE)

    override fun read(): ByteArray? = protectedOperation {
        val encoded = preferences.getString(account, null) ?: return@protectedOperation null
        val data = Base64.decode(encoded, Base64.NO_WRAP)
        if (data.size < IV_LENGTH) throw EnrollmentException.StorageUnavailable()
        val key =
            keyStore().getKey(STATE_ALIAS, null) as? SecretKey
                ?: throw EnrollmentException.StorageUnavailable()
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, data, 0, IV_LENGTH))
        cipher.doFinal(data, IV_LENGTH, data.size - IV_LENGTH)
    }

    @SuppressLint("UseKtx") // Check the result of the synchronous commit.
    override fun write(data: ByteArray) {
        protectedOperation {
            val key = keyStore().getKey(STATE_ALIAS, null) as? SecretKey ?: generateKey()
            val cipher = Cipher.getInstance("AES/GCM/NoPadding")
            cipher.init(Cipher.ENCRYPT_MODE, key)
            val encoded = Base64.encodeToString(cipher.iv + cipher.doFinal(data), Base64.NO_WRAP)
            if (!preferences.edit().putString(account, encoded).commit()) {
                throw EnrollmentException.StorageUnavailable()
            }
        }
    }

    @SuppressLint("UseKtx") // Check the result of the synchronous commit.
    override fun remove() {
        if (!preferences.edit().remove(
                account
            ).commit()
        ) {
            throw EnrollmentException.StorageUnavailable()
        }
    }

    private fun generateKey(): SecretKey {
        val spec =
            KeyGenParameterSpec.Builder(
                STATE_ALIAS,
                KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
            )
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build()
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").run {
            init(spec)
            generateKey()
        }
    }

    private fun <T> protectedOperation(operation: () -> T): T = try {
        operation()
    } catch (_: GeneralSecurityException) {
        throw EnrollmentException.StorageUnavailable()
    } catch (_: IllegalArgumentException) {
        throw EnrollmentException.StorageUnavailable()
    }
}
