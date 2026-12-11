package global.icpc.rms

import com.google.gson.Gson
import androidx.room.Room
import androidx.room.Dao
import androidx.room.Database
import androidx.room.Insert
import androidx.room.Entity
import androidx.room.Index
import androidx.room.PrimaryKey
import androidx.room.RoomDatabase
import androidx.room.withTransaction
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.net.ServerSocket
import java.util.UUID
import kotlin.concurrent.thread
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.fail
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class LocalStateDatabaseTest {
    @Test fun transientIntakeFailureStillDeliversAdmissionBeyondAFullBatch() = runBlocking {
        assertIndependentDelivery(registrationFirst = true)
    }

    @Test fun transientAdmissionFailureStillDeliversRegistrationWithoutSendingItsDependent() = runBlocking {
        assertIndependentDelivery(registrationFirst = false)
    }

    private suspend fun assertIndependentDelivery(registrationFirst: Boolean) {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val database = Room.inMemoryDatabaseBuilder(context, LocalStateDatabase::class.java).build()
        val server = ServerSocket(0)
        try {
            val dao = database.localState()
            val device = InstallationIdentity("phone", "Door", "http://127.0.0.1:${server.localPort}", "secret")
            val access = InstallationAccessStatus("1234", revoked = false,
                contests = listOf(AccessContest("c", "Round", setOf("registration", "hall_admission"))),
                contestRequests = emptyList(), badgeRole = null, badgeSheetId = null, badgeRequests = emptyList())
            dao.saveAccess(CachedAccess(device.id, Gson().toJson(access), 1))
            val registration = OutgoingOperation(operationId = "registration", installationId = device.id,
                serverUrl = device.serverUrl, contestId = "c", badgeSheetId = null, targetKind = "team",
                targetId = "t", kind = "registration.confirm", path = "/api/contests/c/operations",
                body = """{"operation_id":"registration"}""")
            val admission = registration.copy(operationId = "mark", targetKind = ADMISSION, kind = ADMISSION_MARK,
                path = "/api/contests/c/teams/t/actions", body = """{"operation_id":"mark","offline_passage":true}""")
            if (!registrationFirst) dao.insertOperation(admission)
            dao.insertOperation(registration)
            dao.insertOperation(registration.copy(operationId = "dependent", kind = "registration.edit"))
            dao.insertDependency(OperationDependency("dependent", "registration"))
            if (registrationFirst) {
                repeat(10) { dao.insertOperation(registration.copy(operationId = "other-$it", targetId = "t-$it")) }
                dao.insertOperation(admission)
            }
            server.soTimeout = 5000
            val responder = thread(isDaemon = true) {
                repeat(2) {
                    val socket = runCatching { server.accept() }.getOrNull() ?: return@thread
                    socket.use {
                        val reader = socket.getInputStream().bufferedReader()
                        val headers = generateSequence { reader.readLine() }.takeWhile { it.isNotEmpty() }.toList()
                        val size = headers.first { it.startsWith("Content-Length:", true) }.substringAfter(':').trim().toInt()
                        repeat(size) { reader.read() }
                        val intake = headers.first().contains("/operations")
                        val failed = intake == registrationFirst
                        val status = if (failed) "503 Unavailable" else "200 OK"
                        val response = when {
                            failed -> "{}"
                            intake -> """{"operation_id":"registration","state":"queued"}"""
                            else -> """{"operation_id":"mark","outcome":"accepted","sequence":2}"""
                        }
                        socket.getOutputStream().write(("HTTP/1.1 $status\r\nContent-Length: ${response.length}\r\n" +
                            "Connection: close\r\n\r\n" + response).toByteArray())
                    }
                }
            }
            assertEquals(DrainOutcome.Retry, LocalOperationDelivery(database).drain(device))
            assertEquals(if (registrationFirst) "accepted" else "pending", dao.operation("mark")?.state)
            assertEquals(if (registrationFirst) "sending" else "queued", dao.operation("registration")?.state)
            assertEquals("pending", dao.operation("dependent")?.state)
            responder.join(5000)
        } finally {
            server.close()
            database.close()
        }
    }

    @Test fun denialAfterAnIntermediateSyncPersistsUntilLiftWithoutErasingAPreviousAdmission() = runBlocking {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val name = "ban-${UUID.randomUUID()}.db"
        fun open() = Room.databaseBuilder(context, LocalStateDatabase::class.java, name).build()
        val device = InstallationIdentity("phone", "Door", "http://current", "secret")
        val grant = AccessContest("c", "Round", setOf("registration", "hall_admission"))
        val access = InstallationAccessStatus("1234", revoked = false, contests = listOf(grant),
            contestRequests = emptyList(), badgeRole = null, badgeSheetId = null, badgeRequests = emptyList())
        fun snapshot(sequence: Int) = """{"id":"c","name":"Round","hall_admission_enabled":true,
            "teams":[{"id":"t","number":"007","name":"Lights","univ":"University","source_revision":1,
            "organizer_comment":"","slots":["Ada",null,null],"team_state":{"registration_id":null,
            "last_sequence":$sequence,"history":[]}}]}"""
        val card = parseContestSnapshot(snapshot(4)).admissionCard(grant, "007")!!
        val command = card.request(device)
        val first = open()
        try {
            val dao = first.localState()
            dao.saveAccess(CachedAccess(device.id, Gson().toJson(access), 1))
            dao.saveContest(CachedContest(device.id, "c", snapshot(5), 1))
            dao.recordAdmissionReceipt(device, command, admissionReceipt(422,
                """{"operation_id":"${command.operationId}","outcome":"rejected","reason":"team_disqualified",
                "sequence":6,"disqualification_reason":"Eligibility"}""", command.operationId))
            val earlier = card.request(device)
            dao.recordAdmissionReceipt(device, earlier, DeliveryOutcome("accepted", admissionSequence = 7))
        } finally { first.close() }
        val second = open()
        try {
            val dao = second.localState()
            val known = dao.applyReceipts(device.id, parseContestSnapshot(snapshot(5)))
            assertEquals("Eligibility", known.admissionCard(grant, "007")?.ban?.reason)
            assertEquals("Door", known.admissionCard(grant, "007")?.previous?.actorName)
            assertEquals("Eligibility", known.findByNumber("007")?.registrationBan?.reason)
            assertNull(second.prepareAdmission(device, card, command, offline = true))
            assertNull(dao.operation(command.operationId))
            val lifted = dao.applyReceipts(device.id, parseContestSnapshot(snapshot(8)))
            assertNull(lifted.admissionCard(grant, "007")?.ban)
            assertNull(lifted.findByNumber("007")?.registrationBan)
        } finally {
            second.close()
            context.deleteDatabase(name)
        }
    }

    @Test fun offlineAdmissionSurvivesRestartAndPermissionStopsDoNotCrossActions() = runBlocking {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val name = "admission-${UUID.randomUUID()}.db"
        fun open() = Room.databaseBuilder(context, LocalStateDatabase::class.java, name).build()
        val device = InstallationIdentity("phone", "Door", "http://current", "secret")
        val grant = AccessContest("c", "Round", setOf("registration", "hall_admission"))
        val access = InstallationAccessStatus("1234", revoked = false, contests = listOf(grant),
            contestRequests = emptyList(), badgeRole = null, badgeSheetId = null, badgeRequests = emptyList())
        val json = """{"id":"c","name":"Round","hall_admission_enabled":true,"teams":[{"id":"t","number":"007",
            "name":"Lights","univ":"University","source_revision":1,"organizer_comment":"","slots":["A",null,null],
            "team_state":{"registration_id":null,"last_sequence":4,"history":[]}}]}"""
        val card = parseContestSnapshot(json).admissionCard(grant, "007")!!
        val command = card.request(device)
        val first = open()
        try {
            val dao = first.localState()
            dao.saveAccess(CachedAccess(device.id, Gson().toJson(access), 1))
            dao.saveContest(CachedContest(device.id, "c", json, 1))
            first.prepareAdmission(device, card, command, offline = false)
            assertNull(dao.nextOperation(device.id))
            assertEquals(command.body, dao.awaitingAdmission(device.id, "c", "t")?.body)
            try {
                first.withTransaction {
                    first.prepareAdmission(device, card, command, offline = true)
                    error("disk full")
                }
                fail("must roll back")
            } catch (e: IllegalStateException) { assertEquals("disk full", e.message) }
            assertNull(dao.nextOperation(device.id))
            assertEquals(command.body, dao.awaitingAdmission(device.id, "c", "t")?.body)
            first.prepareAdmission(device, card, command, offline = true)
        } finally { first.close() }
        val second = open()
        try {
            val dao = second.localState()
            val saved = requireNotNull(dao.nextOperation(device.id))
            assertEquals(command.operationId, saved.operationId)
            assertEquals(command.offlinePassage().body, saved.body)
            assertEquals(saved, dao.lastLocalAdmission(device.id, "c", "t"))
            assertNull(dao.awaitingAdmission(device.id, "c", "t"))
            assertNotNull(dao.operationSnapshot(command.operationId))
            val repeatCard = parseContestSnapshot(json).admissionCard(grant, "007", saved)!!
            second.prepareAdmission(device, repeatCard, repeatCard.request(device), offline = true)
            assertEquals(2, dao.pendingOperations(device.id, 10).size)
            dao.insertOperation(saved.copy(sequenceNo = 0, operationId = "registration", targetKind = "team",
                kind = "registration.confirm", path = "/api/contests/c/operations"))
            assertEquals(1, dao.pausePermissionScope(device.id, device.serverUrl, "contest", "c", "other"))
            assertEquals(2, dao.pendingOperations(device.id, 10).size)
            dao.setOperationState("registration", "pending", null)
            assertEquals(2, dao.pausePermissionScope(device.id, device.serverUrl, ADMISSION, "c", "other"))
            assertEquals("registration", dao.nextOperation(device.id)?.operationId)
            dao.setOperationState(saved.operationId, "rejected", "hall_admission_permission_required")
            dao.savePermissionStop(PermissionStop(device.id, device.serverUrl, "contest", "c"))
            dao.savePermissionStop(PermissionStop(device.id, device.serverUrl, ADMISSION, "c"))
            val registrationOnly = access.copy(contests = listOf(grant.copy(permissions = setOf("registration"))))
            assertEquals(0, dao.resumeGrantedAdmissions(device, registrationOnly))
            assertEquals(1, dao.resumeGrantedAdmissions(device, access))
            assertNull(dao.permissionStop(device.id, device.serverUrl, ADMISSION, "c"))
            assertNotNull(dao.permissionStop(device.id, device.serverUrl, "contest", "c"))
            assertEquals(listOf(ADMISSION, "team"), dao.pendingOperations(device.id, 10).map { it.targetKind })
        } finally { second.close() }
        val third = open()
        try {
            val rejected = third.localState().operation(command.operationId)
            assertEquals("hall_admission_permission_required", rejected?.reason)
            assertEquals("rejected", rejected?.state)
        } finally {
            third.close()
            context.deleteDatabase(name)
        }
    }

    @Test fun fictionalUnicodeAndSqlShapedTextSurvivesRoomCacheAndOutbox() = runBlocking {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val name = "text-edge-${UUID.randomUUID()}.db"
        val database = Room.databaseBuilder(context, LocalStateDatabase::class.java, name).build()
        try {
            val maliciousLooking = "'); DROP TABLE teams; --"
            val longName = "龍と猫 👩🏽‍💻 ${"very long team name ".repeat(32)}"
            val roster = listOf("Тестова-Нұр", "de la Luna", "O'Феникс")
            val json = Gson().toJson(mapOf(
                "id" to "contest-a", "name" to "Fictional contest",
                "teams" to listOf(mapOf(
                    "id" to "team-007", "number" to "007", "univ" to "Школа Лунного Моста + Үлгі мектебі",
                    "name" to longName, "organizer_comment" to maliciousLooking,
                    "source_revision" to 1, "slots" to roster,
                )),
            ))
            val dao = database.localState()
            dao.saveContest(CachedContest("phone", "contest-a", json, 123L))
            val cached = dao.contest("phone", "contest-a") ?: error("missing cached contest")
            assertEquals(json, cached.json)
            val team = parseContestSnapshot(cached.json).findByNumber("007") ?: error("missing team")
            assertEquals(longName, team.name)
            assertEquals(maliciousLooking, team.organizerComment)
            assertEquals(roster, team.slots)
            assertNull(dao.contest("phone", "contest-a' OR '1'='1"))

            val body = Gson().toJson(mapOf("comment" to maliciousLooking, "participant" to roster[1]))
            dao.insertOperation(OutgoingOperation(operationId = "edge-op", installationId = "phone",
                serverUrl = "http://current", contestId = "contest-a", badgeSheetId = null,
                targetKind = "team", targetId = "team-007", kind = "registration.comment",
                path = "/api/contests/contest-a/operations", body = body))
            assertEquals(body, dao.operation("edge-op")?.body)
            assertEquals(json, dao.contest("phone", "contest-a")?.json)
        } finally {
            database.close()
            context.deleteDatabase(name)
        }
    }

    @Test fun versionFourOutboxKeepsPendingPayloadDuringReceiptMigration() = runBlocking {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val name = "receipt-migration-${UUID.randomUUID()}.db"
        val old = Room.databaseBuilder(context, LegacyV4Database::class.java, name).build()
        try {
            old.operations().insert(LegacyV4Operation(operationId = "saved-id", installationId = "phone",
                serverUrl = "http://current", contestId = "contest", badgeSheetId = null,
                targetKind = "team", targetId = "team", kind = "registration.confirm",
                path = "/api/contests/contest/operations", body = "{\"original\":true}",
                createdAt = 123L))
        } finally { old.close() }
        val migrated = Room.databaseBuilder(context, LocalStateDatabase::class.java, name)
            .addMigrations(LocalStateDatabase.MIGRATION_4_5).build()
        try {
            val saved = migrated.localState().operation("saved-id")
            assertEquals("pending", saved?.state)
            assertEquals("{\"original\":true}", saved?.body)
            assertEquals(123L, saved?.createdAt)
            assertNull(saved?.receivedAt)
        } finally {
            migrated.close()
            context.deleteDatabase(name)
        }
    }

    @Test fun lastUploadRecordsFirstDurableReceiptWithoutChangingCreatedTime() = runBlocking {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val name = "receipt-time-${UUID.randomUUID()}.db"
        val database = Room.databaseBuilder(context, LocalStateDatabase::class.java, name).build()
        try {
            val dao = database.localState()
            dao.insertOperation(OutgoingOperation(operationId = "receipt", installationId = "phone",
                serverUrl = "http://current", contestId = "contest", badgeSheetId = null,
                targetKind = "team", targetId = "team", kind = "registration.confirm",
                path = "/api/contests/contest/operations", body = "{}", createdAt = 100L))
            assertNull(dao.lastUploadAt("phone", "http://current"))
            dao.setOperationState("receipt", "sending", null, 200L)
            assertNull(dao.lastUploadAt("phone", "http://current"))
            dao.setOperationState("receipt", "queued", null, 300L)
            dao.setOperationState("receipt", "accepted", null, 400L)
            assertEquals(300L, dao.lastUploadAt("phone", "http://current"))
            assertEquals(100L, dao.operation("receipt")?.createdAt)
            assertNull(dao.lastUploadAt("other-phone", "http://current"))
        } finally {
            database.close()
            context.deleteDatabase(name)
        }
    }

    @Test fun dependentEditsWaitForAcceptanceWhileOtherTeamsAndScopesContinue() = runBlocking {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val name = "dependent-outbox-${UUID.randomUUID()}.db"
        val database = Room.databaseBuilder(context, LocalStateDatabase::class.java, name).build()
        try {
            val dao = database.localState()
            fun operation(id: String, contest: String, team: String) = OutgoingOperation(
                operationId = id, installationId = "phone", serverUrl = "http://current",
                contestId = contest, badgeSheetId = null, targetKind = "team", targetId = team,
                kind = "registration.edit", path = "/api/contests/$contest/operations", body = "{}")
            dao.insertOperation(operation("first", "contest-a", "team-1"))
            dao.insertOperation(operation("dependent", "contest-a", "team-1"))
            dao.insertDependency(OperationDependency("dependent", "first"))
            dao.insertOperation(operation("other", "contest-b", "team-2"))
            assertEquals(listOf("first", "other"), dao.pendingOperations("phone", 10).map { it.operationId })

            dao.setOperationState("first", "queued", null)
            assertEquals(listOf("other"), dao.pendingOperations("phone", 10).map { it.operationId })
            dao.setOperationState("first", "accepted", null)
            assertEquals(listOf("dependent", "other"), dao.pendingOperations("phone", 10).map { it.operationId })

            dao.savePermissionStop(PermissionStop("phone", "http://current", "contest", "contest-a"))
            assertEquals(1, dao.pausePermissionScope("phone", "http://current", "contest", "contest-a", "first"))
            assertEquals("paused", dao.operation("dependent")?.state)
            assertEquals("pending", dao.operation("other")?.state)
            assertNotNull(dao.permissionStop("phone", "http://current", "contest", "contest-a"))
            assertNull(dao.permissionStop("phone", "http://current", "contest", "contest-b"))
            dao.clearPermissionStops("phone", "http://current")
            assertEquals(1, dao.resumePermissionPaused("phone", "http://current"))
            assertEquals(listOf("dependent", "other"), dao.pendingOperations("phone", 10).map { it.operationId })
        } finally {
            database.close()
            context.deleteDatabase(name)
        }
    }

    @Test fun downgradeCoversDependentEditsAndStillPollsUnknownReceipts() = runBlocking {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val database = Room.inMemoryDatabaseBuilder(context, LocalStateDatabase::class.java).build()
        try {
            val dao = database.localState()
            fun operation(id: String, contest: String, state: String) = OutgoingOperation(
                operationId = id, installationId = "phone", serverUrl = "http://current",
                contestId = contest, badgeSheetId = null, targetKind = "team", targetId = "team",
                kind = "registration.edit", path = "/api/contests/$contest/operations", body = "{}", state = state)
            dao.insertOperation(operation("first", "a", "queued"))
            dao.insertOperation(operation("dependent", "a", "pending"))
            dao.insertDependency(OperationDependency("dependent", "first"))
            dao.insertOperation(operation("uncertain", "a", "sending"))
            dao.insertOperation(operation("other", "b", "pending"))
            val reduced = InstallationAccessStatus("1234", revoked = false,
                contests = listOf(AccessContest("a", "A", setOf("hall_admission")), AccessContest("b", "B")),
                contestRequests = emptyList(), badgeRole = null, badgeSheetId = null, badgeRequests = emptyList())
            database.withTransaction { dao.pauseUnauthorizedOperations("phone", reduced) }
            assertEquals(listOf("first", "uncertain"),
                dao.queuedOperationsAfter("phone", "http://current", 0, 5).map { it.operationId })
            dao.setOperationState("first", "accepted", null)
            assertEquals("paused", dao.operation("dependent")?.state)
            assertEquals(listOf("other"), dao.pendingOperations("phone", 10).map { it.operationId })
            assertEquals(listOf("other"),
                dao.uploadCandidates("phone", "http://current").filter(reduced::canRetry).map { it.operationId })
        } finally {
            database.close()
        }
    }

    @Test fun explicitRetryRecoversOnlyThisInstallationsMissingIntakeRoute() = runBlocking {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val name = "intake-retry-${UUID.randomUUID()}.db"
        val database = Room.databaseBuilder(context, LocalStateDatabase::class.java, name).build()
        try {
            val dao = database.localState()
            fun rejected(id: String, installation: String, server: String, path: String, reason: String) =
                OutgoingOperation(operationId = id, installationId = installation, serverUrl = server,
                    contestId = "contest", badgeSheetId = null, targetKind = "team", targetId = id,
                    kind = "registration.confirm", path = path, body = "{}", state = "rejected", reason = reason)
            val intake = "/api/contests/contest/operations"
            dao.insertOperation(rejected("recover", "phone", "http://current", intake, "http_404"))
            dao.insertOperation(rejected("other-phone", "other", "http://current", intake, "http_404"))
            dao.insertOperation(rejected("other-server", "phone", "http://old", intake, "http_404"))
            dao.insertOperation(rejected("denied", "phone", "http://current", intake, "permission_denied"))
            dao.insertOperation(rejected("other-route", "phone", "http://current", "/api/other", "http_404"))

            assertEquals(1, dao.retryIntakeRouteNotFound("phone", "http://current"))
            assertEquals("pending", dao.operation("recover")?.state)
            for (id in listOf("other-phone", "other-server", "denied", "other-route")) {
                assertEquals("rejected", dao.operation(id)?.state)
            }
        } finally {
            database.close()
            context.deleteDatabase(name)
        }
    }

    @Test fun queuedStatusPagingSkipsOldBackendAndReachesLaterIds() = runBlocking {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val name = "queued-paging-${UUID.randomUUID()}.db"
        val database = Room.databaseBuilder(context, LocalStateDatabase::class.java, name).build()
        try {
            val dao = database.localState()
            for (index in 1..7) {
                dao.insertOperation(OutgoingOperation(
                    operationId = "queued-$index", installationId = "phone-a",
                    serverUrl = if (index == 3) "http://old" else "http://current",
                    contestId = "contest", badgeSheetId = null, targetKind = "team", targetId = "team-$index",
                    kind = "registration.edit", path = "/api/contests/contest/operations", body = "{}", state = "queued",
                ))
            }
            dao.insertOperation(OutgoingOperation(
                operationId = "another-phone", installationId = "phone-b", serverUrl = "http://current",
                contestId = "contest", badgeSheetId = null, targetKind = "team", targetId = "other",
                kind = "registration.edit", path = "/api/contests/contest/operations", body = "{}", state = "queued",
            ))
            val first = dao.queuedOperationsAfter("phone-a", "http://current", 0, 5)
            assertEquals(listOf("queued-1", "queued-2", "queued-4", "queued-5", "queued-6"),
                first.map(OutgoingOperation::operationId))
            assertEquals(listOf("queued-7"),
                dao.queuedOperationsAfter("phone-a", "http://current", first.last().sequenceNo, 5)
                    .map(OutgoingOperation::operationId))
            assertEquals(emptyList<OutgoingOperation>(),
                dao.queuedOperationsAfter("phone-a", "http://current", 999, 5))
        } finally {
            database.close()
            context.deleteDatabase(name)
        }
    }

    @Test fun versionOneOutboxMigratesWithoutLosingOperations() = runBlocking {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val name = "outbox-migration-${UUID.randomUUID()}.db"
        val operationId = UUID.randomUUID().toString()
        val old = Room.databaseBuilder(context, LegacyLocalStateDatabase::class.java, name).build()
        try {
            old.operations().insert(OutgoingOperation(
                operationId = operationId, installationId = "installation-a", serverUrl = "http://localhost:8080",
                contestId = "contest-a", badgeSheetId = null, targetKind = "team", targetId = "team-007",
                kind = "registration.confirm", path = "/api/test", body = "{}",
            ))
        } finally { old.close() }
        val migrated = Room.databaseBuilder(context, LocalStateDatabase::class.java, name)
            .addMigrations(LocalStateDatabase.MIGRATION_1_2, LocalStateDatabase.MIGRATION_2_3,
                LocalStateDatabase.MIGRATION_3_4, LocalStateDatabase.MIGRATION_4_5).build()
        try {
            assertEquals(operationId, migrated.localState().operation(operationId)?.operationId)
            assertNull(migrated.localState().operationSnapshot(operationId))
            migrated.localState().insertOperationSnapshot(LocalOperationSnapshot(operationId, "{}", "{}"))
            assertNotNull(migrated.localState().operationSnapshot(operationId))
            migrated.withTransaction {
                migrated.localState().saveContest(CachedContest("installation-a", "contest-a", "{}", 200L))
                migrated.localState().saveSyncCursor(SyncCursor("installation-a", "contest-a", 42L))
            }
            assertEquals(42L, migrated.localState().syncCursor("installation-a", "contest-a")?.position)
            assertNull(migrated.localState().syncCursor("installation-a", "contest-b"))
        } finally {
            migrated.close()
            context.deleteDatabase(name)
        }
    }

    @Test fun failedSnapshotUpdateDoesNotAdvanceCursor() = runBlocking {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val name = "cursor-transaction-${UUID.randomUUID()}.db"
        val database = Room.databaseBuilder(context, LocalStateDatabase::class.java, name).build()
        try {
            val dao = database.localState()
            dao.saveContest(CachedContest("installation-a", "contest-a", "old", 100L))
            dao.saveSyncCursor(SyncCursor("installation-a", "contest-a", 10L))
            try {
                database.withTransaction {
                    dao.saveContest(CachedContest("installation-a", "contest-a", "new", 200L))
                    dao.saveSyncCursor(SyncCursor("installation-a", "contest-a", 11L))
                    error("simulate failed cache write")
                }
                fail("Expected transaction to fail")
            } catch (_: IllegalStateException) { }
            assertEquals("old", dao.contest("installation-a", "contest-a")?.json)
            assertEquals(10L, dao.syncCursor("installation-a", "contest-a")?.position)
        } finally {
            database.close()
            context.deleteDatabase(name)
        }
    }

    @Test fun contestSnapshotsWithSameTeamNumberStaySeparate() = runBlocking {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val name = "contest-cache-test-${UUID.randomUUID()}.db"
        val database = Room.databaseBuilder(context, LocalStateDatabase::class.java, name).build()
        try {
            val dao = database.localState()
            dao.saveContest(CachedContest("installation-a", "contest-a", """{"number":"007","name":"Alpha"}""", 100L))
            dao.saveContest(CachedContest("installation-a", "contest-b", """{"number":"007","name":"Beta"}""", 200L))
            assertEquals("""{"number":"007","name":"Alpha"}""", dao.contest("installation-a", "contest-a")?.json)
            assertEquals("""{"number":"007","name":"Beta"}""", dao.contest("installation-a", "contest-b")?.json)
            assertNull(dao.contest("installation-b", "contest-a"))
        } finally {
            database.close()
            context.deleteDatabase(name)
        }
    }

    @Test fun confirmedOperationAndProjectionSurviveDatabaseReopen() = runBlocking {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val name = "outbox-test-${UUID.randomUUID()}.db"
        val operationId = UUID.randomUUID().toString()
        val otherOperationId = UUID.randomUUID().toString()
        val database = Room.databaseBuilder(context, LocalStateDatabase::class.java, name).build()
        try {
            database.withTransaction {
                database.localState().insertOperation(OutgoingOperation(
                    operationId = operationId, installationId = "installation-a", serverUrl = "http://localhost:8080",
                    contestId = "contest-a", badgeSheetId = null, targetKind = "team", targetId = "team-021",
                    kind = "registration.confirm", path = "/api/contests/contest-a/teams/team-021/registrations",
                    body = """{"operation_id":"$operationId"}""",
                ))
                database.localState().insertProjection(LocalProjection(
                    "installation-a", "team", "team-021", operationId, """{"number":"021"}""",
                ))
                database.localState().insertOperationSnapshot(LocalOperationSnapshot(
                    operationId, """{"number":"021","receivedMaterials":[]}""",
                    """{"number":"021","receivedMaterials":["TRD"]}""",
                ))
                database.localState().insertOperation(OutgoingOperation(
                    operationId = otherOperationId, installationId = "installation-a", serverUrl = "http://localhost:8080",
                    contestId = "contest-b", badgeSheetId = null, targetKind = "team", targetId = "team-007",
                    kind = "registration.confirm", path = "/api/contests/contest-b/teams/team-007/registrations",
                    body = """{"operation_id":"$otherOperationId"}""",
                ))
                database.localState().insertProjection(LocalProjection(
                    "installation-a", "team", "team-007", otherOperationId, """{"number":"007"}""",
                ))
            }
        } finally { database.close() }

        val reopened = Room.databaseBuilder(context, LocalStateDatabase::class.java, name).build()
        try {
            val operation = reopened.localState().nextOperation("installation-a")
            assertNotNull(operation)
            assertEquals(operationId, operation?.operationId)
            assertEquals("contest-a", operation?.contestId)
            assertEquals(operationId, reopened.localState().projection("installation-a", "team", "team-021")?.operationId)
            assertEquals("""{"number":"021","receivedMaterials":["TRD"]}""",
                reopened.localState().operationSnapshot(operationId)?.afterJson)
            assertEquals("contest-b", reopened.localState().operation(otherOperationId)?.contestId)
            assertEquals(otherOperationId, reopened.localState().projection("installation-a", "team", "team-007")?.operationId)
        } finally {
            reopened.close()
            context.deleteDatabase(name)
        }
    }

    @Test fun failedTransactionLeavesNeitherOperationNorProjection() = runBlocking {
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        val name = "outbox-test-${UUID.randomUUID()}.db"
        val database = Room.databaseBuilder(context, LocalStateDatabase::class.java, name).build()
        val id = UUID.randomUUID().toString()
        try {
            try {
                database.withTransaction {
                    database.localState().insertOperation(OutgoingOperation(
                        operationId = id, installationId = "installation-a", serverUrl = "http://localhost:8080",
                        contestId = "contest-a", badgeSheetId = null, targetKind = "team", targetId = "team-021",
                        kind = "registration.confirm", path = "/api/contests/contest-a/teams/team-021/registrations",
                        body = "{}",
                    ))
                    database.localState().insertOperationSnapshot(LocalOperationSnapshot(id, "{}", "{}"))
                    error("simulate projection failure")
                }
                fail("Expected transaction to fail")
            } catch (_: IllegalStateException) { }
            assertNull(database.localState().operation(id))
            assertNull(database.localState().operationSnapshot(id))
            assertNull(database.localState().projection("installation-a", "team", "team-021"))
        } finally {
            database.close()
            context.deleteDatabase(name)
        }
    }
}

@Dao
internal interface LegacyOperationsDao {
    @Insert suspend fun insert(operation: OutgoingOperation)
}

@Database(entities = [CachedAccess::class, CachedContest::class, CachedBadges::class,
    OutgoingOperation::class, LocalProjection::class], version = 1, exportSchema = false)
internal abstract class LegacyLocalStateDatabase : RoomDatabase() {
    abstract fun operations(): LegacyOperationsDao
}

@Entity(tableName = "outgoing_operations", indices = [Index(value = ["operationId"], unique = true),
    Index(value = ["installationId", "state", "sequenceNo"])])
internal data class LegacyV4Operation(
    @PrimaryKey(autoGenerate = true) val sequenceNo: Long = 0,
    val operationId: String,
    val installationId: String,
    val serverUrl: String,
    val contestId: String?,
    val badgeSheetId: String?,
    val targetKind: String,
    val targetId: String,
    val kind: String,
    val path: String,
    val body: String,
    val state: String = "pending",
    val reason: String? = null,
    val createdAt: Long,
)

@Dao
internal interface LegacyV4OperationsDao {
    @Insert suspend fun insert(operation: LegacyV4Operation)
}

@Database(entities = [CachedAccess::class, CachedContest::class, CachedBadges::class,
    LegacyV4Operation::class, LocalProjection::class, LocalOperationSnapshot::class,
    SyncCursor::class, OperationDependency::class, PermissionStop::class], version = 4, exportSchema = false)
internal abstract class LegacyV4Database : RoomDatabase() {
    abstract fun operations(): LegacyV4OperationsDao
}
