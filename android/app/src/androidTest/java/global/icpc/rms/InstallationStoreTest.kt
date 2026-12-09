package global.icpc.rms

import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.security.KeyStore

class InstallationStoreTest {
    @Test fun identitySurvivesStoreRecreationAndSecretIsEncrypted() {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val prefsName = "installation_access_test"
        val keyAlias = "icpc_checkin_installation_secret_test"
        context.deleteSharedPreferences(prefsName)
        try {
            val store = InstallationStore(context, prefsName, keyAlias)
            val first = store.create("Alex", "https://checkin.example.test:8443")
            assertEquals(64, first.secret.length)
            store.selectContest("contest-id")
            val restored = InstallationStore(context, prefsName, keyAlias)
            assertEquals(first, restored.load())
            assertEquals("contest-id", restored.activeContestId())
            val stored = context.getSharedPreferences(prefsName, 0).getString("secret", "").orEmpty()
            assertFalse(stored.contains(first.secret))
            assertTrue(stored.contains(':'))
        } finally {
            context.deleteSharedPreferences(prefsName)
            KeyStore.getInstance("AndroidKeyStore").apply { load(null); deleteEntry(keyAlias) }
        }
    }
}
