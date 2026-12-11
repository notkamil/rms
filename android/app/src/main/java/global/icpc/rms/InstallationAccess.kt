package global.icpc.rms

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import com.google.gson.JsonObject
import com.google.gson.JsonParser
import java.net.HttpURLConnection
import java.net.URL
import java.security.KeyStore
import java.security.SecureRandom
import java.util.UUID
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

internal data class InstallationIdentity(val id: String, val displayName: String, val serverUrl: String, val secret: String)
internal data class AccessContest(val id: String, val name: String, val permissions: Set<String>? = null) {
    // Existing cache rows and legacy servers omit permissions.
    val canRegister: Boolean get() = permissions?.contains("registration") ?: true
    val canAdmit: Boolean get() = permissions?.contains("hall_admission") == true
}
internal data class AccessRequest(val name: String, val state: String)
internal data class InstallationAccessStatus(
    val publicCode: String,
    val displayOffsetMinutes: Int? = null,
    val revoked: Boolean,
    val contests: List<AccessContest>,
    val contestRequests: List<AccessRequest>,
    val badgeRole: String?,
    val badgeSheetId: String?,
    val badgeRequests: List<AccessRequest>,
)

internal fun InstallationAccessStatus.canRegister(contestId: String?): Boolean =
    !revoked && contests.any { it.id == contestId && it.canRegister }

internal fun InstallationAccessStatus.canRetry(operation: OutgoingOperation): Boolean =
    !revoked && when (operation.targetKind) {
        "team" -> canRegister(operation.contestId)
        ADMISSION -> contests.any { it.id == operation.contestId && it.canAdmit }
        "badge" -> badgeSheetId != null && badgeSheetId == operation.badgeSheetId
        else -> false
    }

internal fun normalizeServerUrl(raw: String): String {
    require(raw.length <= 2048)
    val url = URL(raw.trim())
    require(url.protocol == "http" || url.protocol == "https")
    require(url.host.isNotBlank() && url.userInfo == null && url.path in listOf("", "/") && url.query == null && url.ref == null)
    return "${url.protocol}://${url.authority}"
}

internal class InstallationStore(
    context: Context,
    preferencesName: String = "installation_access",
    private val alias: String = "icpc_checkin_installation_secret",
) {
    private val preferences = context.getSharedPreferences(preferencesName, Context.MODE_PRIVATE)

    private fun key(): SecretKey {
        val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (store.getKey(alias, null) as? SecretKey)?.let { return it }
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        generator.init(KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setRandomizedEncryptionRequired(true)
            .build())
        return generator.generateKey()
    }

    fun load(): InstallationIdentity? {
        val id = preferences.getString("id", null) ?: return null
        val name = preferences.getString("display_name", null) ?: return null
        val server = preferences.getString("server_url", null) ?: return null
        val encrypted = preferences.getString("secret", null) ?: return null
        val parts = encrypted.split(':')
        require(parts.size == 2) { "Stored installation secret is invalid" }
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, Base64.decode(parts[0], Base64.NO_WRAP)))
        val secret = String(cipher.doFinal(Base64.decode(parts[1], Base64.NO_WRAP)), Charsets.UTF_8)
        return InstallationIdentity(id, name, server, secret)
    }

    fun create(displayName: String, serverUrl: String): InstallationIdentity {
        load()?.let { return it }
        val random = ByteArray(32).also { SecureRandom().nextBytes(it) }
        val identity = InstallationIdentity(UUID.randomUUID().toString(), displayName.trim(), normalizeServerUrl(serverUrl),
            random.joinToString("") { "%02x".format(it.toInt() and 0xff) })
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, key())
        val secret = Base64.encodeToString(cipher.iv, Base64.NO_WRAP) + ":" +
            Base64.encodeToString(cipher.doFinal(identity.secret.toByteArray(Charsets.UTF_8)), Base64.NO_WRAP)
        check(preferences.edit().putString("id", identity.id).putString("display_name", identity.displayName)
            .putString("server_url", identity.serverUrl).putString("secret", secret).commit())
        return identity
    }

    fun activeContestId(): String? = preferences.getString("active_contest_id", null)

    fun selectContest(id: String) {
        check(preferences.edit().putString("active_contest_id", id).commit())
    }
}

internal class InstallationAccessClient(private val serverUrl: String, private val secret: String? = null) {
    fun hello(): Boolean = request("GET", "/api/installations/hello") { it.get("service")?.asString == "icpc-check-in" }

    fun enroll(identity: InstallationIdentity) {
        val body = JsonObject().apply {
            addProperty("installation_id", identity.id)
            addProperty("display_name", identity.displayName)
            addProperty("secret", identity.secret)
        }
        request("POST", "/api/installations", body) { it }
    }

    fun status(): InstallationAccessStatus = request("GET", "/api/installations/me") { root ->
        InstallationAccessStatus(
            publicCode = root.get("public_code").asString,
            displayOffsetMinutes = root.get("display_offset_minutes")?.asInt,
            revoked = root.get("revoked").asBoolean,
            contests = root.getAsJsonArray("contests").map { item ->
                val contest = item.asJsonObject
                val permissions = contest.get("permissions")?.let { values ->
                    if (values.isJsonArray) values.asJsonArray.mapNotNull {
                        if (it.isJsonPrimitive && it.asJsonPrimitive.isString) it.asString else null
                    }.toSet() else emptySet()
                }
                AccessContest(contest.get("id").asString, contest.get("name").asString, permissions)
            },
            contestRequests = root.getAsJsonArray("contest_requests").map { AccessRequest(it.asJsonObject.get("resource_name").asString, it.asJsonObject.get("state").asString) },
            badgeRole = root.getAsJsonArray("badges").firstOrNull()?.asJsonObject?.get("role")?.asString,
            badgeSheetId = root.getAsJsonArray("badges").firstOrNull()?.asJsonObject?.get("id")?.asString,
            badgeRequests = root.getAsJsonArray("badge_requests").map { AccessRequest(it.asJsonObject.get("resource_name").asString, it.asJsonObject.get("state").asString) },
        )
    }

    fun requestContest(code: String) = requestCode("/api/installations/contest-requests", code)
    fun requestBadges(code: String) = requestCode("/api/installations/badge-requests", code)

    private fun requestCode(path: String, code: String) {
        request("POST", path, JsonObject().apply { addProperty("code", code) }) { it }
    }

    private fun <T> request(method: String, path: String, body: JsonObject? = null, parse: (JsonObject) -> T): T {
        val url = URL(normalizeServerUrl(serverUrl) + path)
        val connection = (url.openConnection() as HttpURLConnection).apply {
            requestMethod = method
            connectTimeout = 5_000
            readTimeout = 10_000
            if (path != "/api/installations") secret?.let { setRequestProperty("Authorization", "Bearer $it") }
            if (body != null) {
                doOutput = true
                setRequestProperty("Content-Type", "application/json")
            }
        }
        try {
            if (body != null) connection.outputStream.use { it.write(body.toString().toByteArray(Charsets.UTF_8)) }
            if (connection.responseCode !in 200..299) error("Backend returned HTTP ${connection.responseCode}")
            return parse(JsonParser.parseString(connection.inputStream.bufferedReader().use { it.readText() }).asJsonObject)
        } finally { connection.disconnect() }
    }
}
