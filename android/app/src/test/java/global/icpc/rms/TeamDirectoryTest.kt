package global.icpc.rms

import com.google.gson.Gson
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import java.net.ServerSocket
import java.util.concurrent.atomic.AtomicReference

class TeamDirectoryTest {
    @Test fun anotherRegistrarsConflictIsDiscoverableByItsOwnIdWithoutAnyLocalOperation() {
        val event = """{"id":"another-phone-operation","source":"service","kind":"comment.update",
            "actor_name":"Registrar","occurred_at_ms":10,"received_at_ms":20,"time_source":"server",
            "outcome":"conflict","conflict_id":"conflict-id"}"""
        val cached = sample.replaceFirst("\"id\": \"team-007\",",
            """"id":"team-007","team_state":{"last_sequence":3,"history":[$event]},""")
        val team = parseContestSnapshot(cached).findByNumber("007")!!
        assertNull(team.localOperationId)
        val entry = team.state!!.history.single()
        assertEquals("another-phone-operation", entry.id)
        assertEquals("conflict-id", entry.conflictId)
    }

    @Test
    fun disqualificationSuppressesAnUnconfirmedDraftButKeepsAnAcceptedRegistrationEditable() {
        val ban = TeamHistoryEntry("ban", 2, "disqualification.applied", null, "action", "Admin",
            10, 11, "server", "Eligibility", null)
        val team = parseContestSnapshot(sample).findByNumber("007")!!.copy(
            state = TeamState(2, null, ban, listOf(ban), null, null))
        val pending = team.copy(localOperationId = "local", localOperationState = "pending", freeComment = "Edit")
        fun overlay(remote: Team) = ContestSnapshot("c", "Round", listOf(remote))
            .withRegistrationDrafts(mapOf(team.id to pending), canRegister = true)
        assertEquals(0, overlay(team).counts().registered)
        assertEquals(team, overlay(team).findByNumber("007"))
        val accepted = team.copy(registrationId = "reg", state = team.state!!.copy(registrationId = "reg"))
        assertEquals(1, overlay(accepted).counts().registered)
        assertEquals("Edit", overlay(accepted).findByNumber("007")!!.freeComment)
    }

    @Test
    fun changePageRequiresContestAndMonotonicCursor() {
        val valid = """{"next_after":12,"has_more":false,"events":[{"contest_id":"contest-a","position":11},{"contest_id":"contest-a","position":12}]}"""
        assertEquals(ContestChangePage(12, false, 2), parseContestChangePage(valid, "contest-a", 10))
        assertThrows(IllegalArgumentException::class.java) { parseContestChangePage(valid, "contest-b", 10) }
        assertThrows(IllegalArgumentException::class.java) { parseContestChangePage(valid, "contest-a", 11) }
        assertThrows(IllegalArgumentException::class.java) {
            parseContestChangePage(valid.replace("\"next_after\":12", "\"next_after\":13"), "contest-a", 10)
        }
        assertEquals(ContestChangePage(12, false, 0),
            parseContestChangePage("""{"next_after":12,"has_more":false,"events":[]}""", "contest-a", 12))
        assertEquals(ContestChangePage(3, false, 0, true),
            parseContestChangePage("""{"next_after":3,"has_more":false,"resync_required":true,"events":[]}""", "contest-a", 12))
        assertThrows(IllegalArgumentException::class.java) {
            parseContestChangePage("""{"next_after":3,"has_more":false,"resync_required":true,"events":[{"contest_id":"contest-a","position":13}]}""", "contest-a", 12)
        }
    }

    private val sample = """
        {
          "id": "contest-test",
          "name": "Test contest",
          "teams": [
            {
              "id": "team-007",
              "number": "007",
              "univ": "Northbridge University",
              "name": "Northern Lights",
              "organizer_comment": "Bring consent",
              "source_revision": 1,
              "registration_id": null,
              "slots": ["Ada Mercer", "Leo Voss", "Mira Stone"]
            },
            {
              "id": "team-058",
              "number": "058",
              "univ": "Hillcrest Academy",
              "name": "Loop Lanterns",
              "organizer_comment": "",
              "source_revision": 1,
              "registration_id": null,
              "slots": ["Nina Park", null, null]
            }
          ]
        }
    """.trimIndent()

    @Test
    fun cachedSnapshotRetainsRemoteHistoryWithoutInventingMissingLegacyActions() {
        val migrated = """
            {"team_id":"team-007","registration_id":"reg","registration_version":5,"last_sequence":2,
             "latest_admission":null,"active_disqualification":null,
             "history":[
               {"id":"old","source":"legacy","kind":"registration.confirm","actor_name":"A",
                "time_source":"server","occurred_at_ms":100,"received_at_ms":100},
               {"id":"migration","source":"migration","kind":"registration.initial","actor_name":"System",
                "sequence":1,"time_source":"migration","occurred_at_ms":200,"received_at_ms":200},
               {"id":"edit","source":"action","kind":"registration.changed","operation_kind":"comment.update",
                "actor_name":"Remote volunteer","sequence":2,"time_source":"device","occurred_at_ms":50,"received_at_ms":300}
             ]}
        """.trimIndent()
        val cached = sample.replaceFirst("\"id\": \"team-007\",", "\"id\": \"team-007\", \"team_state\": $migrated,")
            .replaceFirst("\"registration_id\": null", "\"registration_id\": \"reg\", \"registration_version\": 5")
            .replaceFirst("\"teams\":", "\"hall_admission_enabled\": true, \"teams\":")
        val snapshot = parseContestSnapshot(cached)
        assertTrue(snapshot.hallAdmissionEnabled)
        val state = snapshot.findByNumber("007")!!.state!!
        assertEquals(2L, state.lastSequence)
        assertEquals("reg", state.registrationId)
        assertEquals(5L, state.registrationVersion)
        assertNull(state.latestAdmission)
        assertNull(state.activeDisqualification)
        assertEquals(listOf("legacy", "migration", "action"), state.history.map { it.source })
        assertEquals("Remote volunteer", state.history.last().actorName)
        assertEquals(50L, state.history.last().occurredAtMs)
        assertEquals(300L, state.history.last().receivedAtMs)
        assertEquals("device", state.history.last().timeSource)
    }

    @Test
    fun pausedDependentEditCannotHideSyncedRegistrationOrRosterAfterDowngrade() {
        val original = parseContestSnapshot(sample).findByNumber("007")!!
        val pending = original.copy(registrationVersion = 2, freeComment = "Paused draft",
            localOperationId = "dependent", localOperationState = "paused")
        val change = ParticipantChangeDraft(1, "replacement", replacementName = "New", replacementSurname = "Member")
        val confirmed = original.copy(registrationId = "accepted", registrationVersion = 1,
            freeComment = "Server", participantChanges = listOf(change), receivedMaterials = setOf("bag"),
            state = TeamState(1, null, null, emptyList(), "accepted", 1))
        val server = ContestSnapshot("contest-test", "Round", listOf(confirmed))
        val drafts = mapOf(original.id to pending)
        val readOnly = server.withRegistrationDrafts(drafts, canRegister = false)
        assertEquals(confirmed, readOnly.findByNumber("007"))
        assertEquals(listOf(confirmed), readOnly.searchTeams("Member", TeamFilter.Registered))
        val writable = server.withRegistrationDrafts(drafts, canRegister = true).findByNumber("007")!!
        assertEquals("Paused draft", writable.freeComment)
        assertEquals("accepted", writable.registrationId)
        assertEquals(2L, writable.registrationVersion)
        assertEquals(1L, writable.state?.registrationVersion)
        assertEquals("paused", writable.localOperationState)
    }

    @Test
    fun bootstrapValidatesContestAndCursorBeforeCaching() {
        val response = """{"cursor":42,"snapshot":$sample}"""
        assertEquals(42L, parseContestBootstrap(response, "contest-test").cursor)
        assertThrows(IllegalArgumentException::class.java) { parseContestBootstrap(response, "another-contest") }
        assertThrows(IllegalArgumentException::class.java) {
            parseContestBootstrap(response.replace("\"cursor\":42", "\"cursor\":-1"), "contest-test")
        }
    }

    @Test
    fun parsesSnapshotAndFindsExactThreeDigitNumberLocally() {
        val snapshot = parseContestSnapshot(sample)
        assertEquals(2, snapshot.teams.size)
        assertEquals("Northern Lights", snapshot.findByNumber("007")?.name)
        assertEquals("Bring consent", snapshot.findByNumber("007")?.organizerComment)
        assertNull(snapshot.findByNumber("7"))
        assertNull(snapshot.findByNumber("999"))
        assertEquals(null, snapshot.findByNumber("058")?.slots?.get(1))
    }

    @Test
    fun parsesAutomaticBadgeConfigurationForReplacementWarning() {
        assertFalse(parseContestSnapshot(sample).automaticBadgesConfigured)
        val configured = sample.replace("\"name\": \"Test contest\",", "\"name\": \"Test contest\", \"automatic_badges_configured\": true,")
        assertTrue(parseContestSnapshot(configured).automaticBadgesConfigured)
    }

    @Test
    fun rejectsMalformedTeamSlotsAndDuplicateNumbers() {
        assertThrows(IllegalArgumentException::class.java) {
            parseContestSnapshot(sample.replace("[\"Nina Park\", null, null]", "[\"Nina Park\"]"))
        }
        assertThrows(IllegalArgumentException::class.java) {
            parseContestSnapshot(sample.replace("\"058\"", "\"007\""))
        }
    }

    @Test
    fun pollsSheetsOnlyWhileRegisteredDeliveryIsInProgress() {
        val team = Team("team-007", "007", "Northbridge", "Northern Lights", "", listOf("Ada", null, null))
        assertFalse(team.copy(sheetsState = "pending").needsSheetsRefresh())
        assertTrue(team.copy(registrationId = "reg-1", sheetsState = "pending").needsSheetsRefresh())
        assertTrue(team.copy(registrationId = "reg-1", sheetsState = "inflight").needsSheetsRefresh())
        assertFalse(team.copy(registrationId = "reg-1", sheetsState = "delivered").needsSheetsRefresh())
        assertFalse(team.copy(registrationId = "reg-1", sheetsState = "blocked").needsSheetsRefresh())
    }

    @Test
    fun parsesRegisteredTeamChangesMaterialsAndVersion() {
        val json = """{
            "id":"contest-test", "name":"Test contest",
            "material_types":[{"key":"TRD","display_name":"TRD","is_enabled":true}],
            "teams":[{
                "id":"team-007","number":"007","univ":"Northbridge","name":"Northern Lights",
                "organizer_comment":"","source_revision":1,"slots":["Ada",null,null],
                "registration_id":"reg-1","registration_version":2,"sheets_state":"pending",
                "free_comment":"Volunteer note","received_materials":["TRD"],
                "participant_changes":[{"slot_no":1,"kind":"replacement","original_name_snapshot":"Ada",
                    "absence_reason_code":null,"absence_reason_details":null,
                    "replacement_name":null,"replacement_surname":"Park"}]
            }]
        }"""
        val snapshot = parseContestSnapshot(json)
        assertEquals("TRD", snapshot.materialTypes.single().key)
        val team = snapshot.teams.single()
        assertEquals(2L, team.registrationVersion)
        assertEquals("Volunteer note", team.freeComment)
        assertEquals(setOf("TRD"), team.receivedMaterials)
        assertEquals("Park", team.participantChanges.single().replacementSurname)
    }

    @Test
    fun directorySearchFiltersAndCountsUseLocalStateAndKeepThreeDigitNumbers() {
        val source = parseContestSnapshot(sample)
        val locallyRegistered = source.teams.first().copy(localOperationId = "operation-1", localOperationState = "pending")
        val contest = source.copy(teams = listOf(locallyRegistered, source.teams.last()))

        assertEquals(TeamCounts(2, 1), contest.counts())
        assertEquals(1, contest.counts().remaining)
        assertEquals(listOf("007"), contest.searchTeams("007", TeamFilter.All).map(Team::number))
        assertEquals(listOf("007"), contest.searchTeams("northern", TeamFilter.Registered).map(Team::number))
        assertEquals(listOf("058"), contest.searchTeams("academy", TeamFilter.Remaining).map(Team::number))
        assertEquals(listOf("007"), contest.searchTeams("MERCER", TeamFilter.Registered).map(Team::number))
        assertEquals(listOf("058"), contest.searchTeams("park", TeamFilter.Remaining).map(Team::number))
        assertTrue(contest.searchTeams("academy", TeamFilter.Registered).isEmpty())
        assertTrue(contest.searchTeams("mercer", TeamFilter.Remaining).isEmpty())
        assertEquals(listOf("007", "058"), contest.searchTeams("", TeamFilter.All).map(Team::number))
        assertEquals(TeamCounts(2, 0), source.counts())
    }

    @Test
    fun directorySearchFindsReplacementParticipant() {
        val source = parseContestSnapshot(sample)
        val replaced = source.teams.first().copy(registrationId = "reg-007", participantChanges = listOf(
            ParticipantChangeDraft(1, "replacement", replacementName = "Lena", replacementSurname = "Sokol")
        ))
        val another = source.teams.last().copy(slots = listOf("Nina Sokol", null, null))
        val contest = source.copy(teams = listOf(replaced, another))

        assertEquals(listOf("007", "058"), contest.searchTeams("sokol", TeamFilter.All).map(Team::number))
        assertEquals(listOf("007"), contest.searchTeams("lena", TeamFilter.All).map(Team::number))
        assertEquals(listOf("007"), contest.searchTeams("sokol", TeamFilter.Registered).map(Team::number))
        assertEquals(listOf("058"), contest.searchTeams("sokol", TeamFilter.Remaining).map(Team::number))
    }

    @Test
    fun fictionalUnicodeAndAttackShapedTextSurvivesJsonAndLiteralSearch() {
        val longName = "Команда «${"длинное название ".repeat(32)}» 🧪"
        val teams = listOf(
            Triple("007", "Школа Лунного Моста + Үлгі мектебі", "龍と猫 🐉👩🏽‍💻"),
            Triple("008", "Future Institute", "'); DROP TABLE teams; --"),
            Triple("009", "Atlas & Север / نموذج", "=HYPERLINK(\"https://invalid.example\",\"x\")"),
            Triple("010", "Université des Nuages", "Café e\u0301 / Ⅳ · Ω"),
            Triple("011", "School 57%_? [test]", "100%_literal"),
            Triple("012", "Synthetic University", "line one\nline two\tquoted \"word\""),
            Triple("013", "Fictional Academy", longName),
            Triple("014", "Қазақша 中文 العربية עברית हिन्दी Ελληνικά", "<img src=x onerror=alert(1)>"),
            Triple("015", "Bidi Test School", "right-to-left \u202edisplay\u202c and zero-width \u200bspace"),
            Triple("016", "Backslash\\quote\"apostrophe' Institute", "\u00a0nonbreaking space and fullwidth ＡＢＣ"),
        )
        val roster = listOf("Айдана Тестова-Нұр", "de la Luna", "O'Феникс")
        val json = Gson().toJson(mapOf(
            "id" to "fictional-contest", "name" to "Fictional contest",
            "teams" to teams.map { (number, univ, name) -> mapOf(
                "id" to "team-$number", "number" to number, "univ" to univ,
                "name" to name, "organizer_comment" to "", "source_revision" to 1,
                "slots" to if (number == "007") roster else listOf("Synthetic Person", null, null),
            ) },
        ))
        val snapshot = parseContestSnapshot(json)
        assertEquals(teams.size, snapshot.teams.size)
        teams.forEach { (number, univ, name) ->
            assertEquals(univ, snapshot.findByNumber(number)?.univ)
            assertEquals(name, snapshot.findByNumber(number)?.name)
        }
        assertEquals(roster, snapshot.findByNumber("007")?.slots)
        assertEquals(listOf("007"), snapshot.searchTeams("НҰР", TeamFilter.All).map(Team::number))
        assertEquals(listOf("007"), snapshot.searchTeams("de la Luna", TeamFilter.All).map(Team::number))
        assertEquals(listOf("007"), snapshot.searchTeams("O'Феникс", TeamFilter.All).map(Team::number))
        assertEquals(listOf("008"), snapshot.searchTeams("DROP TABLE", TeamFilter.All).map(Team::number))
        assertEquals(listOf("011"), snapshot.searchTeams("%_", TeamFilter.All).map(Team::number))
        assertEquals(listOf("013"), snapshot.searchTeams("длинное название", TeamFilter.All).map(Team::number))
        assertEquals(listOf("014"), snapshot.searchTeams("<img", TeamFilter.All).map(Team::number))
        assertEquals(listOf("016"), snapshot.searchTeams("ＡＢＣ", TeamFilter.All).map(Team::number))
        assertTrue(snapshot.searchTeams("несуществующий", TeamFilter.All).isEmpty())
    }

    @Test
    fun rejectedRegistrationDoesNotCountAsRegisteredOrClaimDelivery() {
        val team = parseContestSnapshot(sample).teams.first()
        assertNull(team.deliveryLevel())
        val pending = team.copy(localOperationId = "operation-1", localOperationState = "pending")
        assertTrue(pending.isLocallyRegistered())
        assertEquals(TeamDeliveryLevel.OnDevice, pending.deliveryLevel())
        val dependent = pending.copy(registrationVersion = 2, localOperationState = "queued")
        assertTrue(dependent.isLocallyRegistered())
        assertEquals(TeamDeliveryLevel.OnDevice, dependent.deliveryLevel())
        assertTrue(dependent.copy(localOperationState = "paused").isLocallyRegistered())
        val rejected = pending.copy(localOperationState = "rejected")
        assertFalse(rejected.isLocallyRegistered())
        assertNull(rejected.deliveryLevel())
        val accepted = team.copy(registrationId = "registration-1", registrationVersion = 1, sheetsState = "pending")
        assertEquals(TeamDeliveryLevel.OnServer, accepted.deliveryLevel())
        assertEquals(TeamDeliveryLevel.InSheets, accepted.copy(sheetsState = "delivered").deliveryLevel())
    }

    @Test
    fun clientLoadsOneSnapshotWithDevBearerToken() {
        val request = AtomicReference<String>()
        ServerSocket(0).use { server ->
            server.soTimeout = 5_000
            val worker = Thread {
                server.accept().use { socket ->
                    socket.soTimeout = 5_000
                    val lines = socket.getInputStream().bufferedReader()
                        .lineSequence().takeWhile { it.isNotEmpty() }.toList()
                    request.set(lines.joinToString("\n"))
                    val body = sample.toByteArray(Charsets.UTF_8)
                    val header = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: ${body.size}\r\nConnection: close\r\n\r\n"
                    socket.getOutputStream().write(header.toByteArray(Charsets.UTF_8) + body)
                }
            }
            worker.start()
            val snapshot = TeamSnapshotClient("http://127.0.0.1:${server.localPort}", "test-token")
                .load("contest-test")
            worker.join(5_000)
            assertEquals("007", snapshot.findByNumber("007")?.number)
            assert(request.get().contains("GET /api/dev/contests/contest-test/snapshot HTTP/1.1"))
            assert(request.get().contains("Authorization: Bearer test-token", ignoreCase = true))
        }
    }
    @Test
    fun syncReplacesCachedHistoryByTeamAndReadsActivationWithoutARegistrationChange() {
        val registered = sample.replaceFirst("\"registration_id\": null", "\"registration_id\": \"reg\", \"registration_version\": 1")
        val states = """{"contest_id":"contest-test","hall_admission_enabled":true,"teams":[
            {"team_id":"team-058","registration_id":null,"registration_version":null,"last_sequence":0,
             "history":[],"latest_admission":null,"active_disqualification":null},
            {"team_id":"team-007","registration_id":"reg","registration_version":1,"last_sequence":1,
             "latest_admission":null,"active_disqualification":null,
             "history":[{"id":"confirmed","sequence":1,"source":"action","kind":"registration.confirmed",
               "actor_name":"Remote volunteer","time_source":"server","occurred_at_ms":400,"received_at_ms":400}]}
        ]}"""
        val requests = mutableListOf<String>()
        ServerSocket(0).use { server ->
            server.soTimeout = 5_000
            val worker = Thread {
                repeat(5) {
                    server.accept().use { socket ->
                        val lines = socket.getInputStream().bufferedReader().lineSequence().takeWhile { it.isNotEmpty() }.toList()
                        requests.add(lines.joinToString("\n"))
                        val body = when {
                            lines.first().startsWith("HEAD ") -> ""
                            lines.first().contains("/team-states ") -> states
                            else -> registered
                        }.toByteArray()
                        val header = "HTTP/1.1 200 OK\r\nX-Hall-Admission-Enabled: true\r\nContent-Length: ${body.size}\r\nConnection: close\r\n\r\n"
                        socket.getOutputStream().write(header.toByteArray() + body)
                    }
                }
            }
            worker.isDaemon = true
            worker.start()
            val client = TeamSnapshotClient("http://127.0.0.1:${server.localPort}", "device", false)
            val first = client.load("contest-test")
            assertEquals("Remote volunteer", first.findByNumber("007")?.state?.history?.single()?.actorName)
            assertTrue(first.findByNumber("058")!!.state!!.history.isEmpty())
            assertTrue(first.hallAdmissionEnabled)
            assertEquals(first, client.load("contest-test"))
            assertTrue(client.hallAdmissionEnabled("contest-test"))

            worker.join(5_000)
            assertEquals(5, requests.size)
            assertTrue(requests.all { it.contains("Authorization: Bearer device", ignoreCase = true) })
            assertTrue(requests.last().startsWith("HEAD /api/contests/contest-test/team-states "))
        }
    }
}
