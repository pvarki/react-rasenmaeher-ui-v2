package fi.opendefence.nativeplugin

import android.content.Context
import com.getcapacitor.JSObject
import com.getcapacitor.PluginCall
import fi.opendefence.nativeplugin.core.Deployment
import fi.opendefence.nativeplugin.core.EnrollmentException
import fi.opendefence.nativeplugin.core.Identity
import fi.opendefence.nativeplugin.core.ProfileCatalog
import fi.opendefence.nativeplugin.core.enrollmentErrorMessage
import java.io.File
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors

/** A failure that the Rust core does not know. The web UI reads the code. */
internal class PluginError(val code: String, message: String) : Exception(message)

/** The saved state of the app. The plugin classes share one instance. */
internal class Store private constructor(private val app: Context) {
    val catalog by lazy { ProfileCatalog(ProtectedState(app, "deployments")) }
    private val identities = ConcurrentHashMap<String, Identity>()

    /** The plugins use only an id from the saved list for a key alias or a storage name. */
    fun deployment(id: String): Deployment = catalog.current().deployments.firstOrNull { it.id == id }
        ?: throw PluginError("UnknownDeployment", "The app does not know this deployment.")

    fun keys(id: String) = "opendefence-client-$id".let {
        DeviceKeys(it, File(app.noBackupFilesDir, "$it.piv"))
    }

    fun identity(id: String): Identity = identities.getOrPut(deployment(id).id) {
        Identity(ProtectedState(app, "identity-$id"), keys(id))
    }

    fun session(id: String) = ProtectedState(app, "session-${deployment(id).id}")

    fun remove(id: String) {
        identity(id).remove()
        session(id).remove()
        catalog.remove(id)
        identities.remove(id)
    }

    companion object {
        @Volatile
        private var instance: Store? = null

        fun get(context: Context): Store = instance ?: synchronized(this) {
            instance ?: Store(context.applicationContext).also { instance = it }
        }
    }
}

// A key in a security chip can take many seconds. Keep this work off the plugin thread.
private val worker = Executors.newSingleThreadExecutor()

/** Run the work on the worker thread. Reject the call if the work fails. */
internal fun PluginCall.attempt(work: () -> Unit) {
    worker.execute {
        try {
            work()
        } catch (error: EnrollmentException) {
            reject(enrollmentErrorMessage(error), error::class.simpleName)
        } catch (error: PluginError) {
            reject(error.message, error.code)
        } catch (_: Exception) {
            // An uncaught error on the worker thread stops the app.
            reject("The app could not complete the operation.", "NativeFailure")
        }
    }
}

/** Run the work on the worker thread. Resolve the call with its result. */
internal fun PluginCall.answer(work: () -> JSObject?) = attempt {
    val result = work()
    if (result == null) resolve() else resolve(result)
}

internal fun PluginCall.required(name: String): String =
    getString(name) ?: throw PluginError("InvalidArgument", "The call needs \"$name\".")
