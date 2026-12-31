package fi.opendefence.nativeplugin

import com.yubico.yubikit.piv.Slot
import fi.opendefence.nativeplugin.core.EnrollmentException
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test

/** The key reference guard keeps the app away from the slots that other programs use. */
class SecurityKeyTest {
    @Test
    fun aReferenceGivesItsSerialAndRetiredSlot() {
        assertEquals(123 to Slot.RETIRED1, SecurityKey.parse("piv:123:82"))
        assertEquals(123 to Slot.RETIRED20, SecurityKey.parse("piv:123:95"))
    }

    @Test
    fun aReferenceToAnotherSlotOrFormIsRejected() {
        listOf(
            // The PIV slots of other programs, and the attestation slot.
            "piv:123:9a", "piv:123:9c", "piv:123:9d", "piv:123:9e", "piv:123:f9",
            // Outside the retired range.
            "piv:123:81", "piv:123:96",
            // Damaged references.
            "piv:x:82", "piv:123:", "piv::82", "piv:123:82:1", "piv:123:zz",
            // Other key stores and a missing prefix.
            "tpm", "software", "123:82", "opendefence-client-1",
        ).forEach { reference ->
            assertThrows(reference, EnrollmentException.KeyUnavailable::class.java) {
                SecurityKey.parse(reference)
            }
        }
    }
}
