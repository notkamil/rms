package global.icpc.rms

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.net.ServerSocket
import java.util.concurrent.CopyOnWriteArrayList

class InstallationAccessClientTest {
    @Test fun `enrollment and role refresh use installation credential`() {
        val requests = CopyOnWriteArrayList<String>()
        ServerSocket(0).use { server ->
            val worker = Thread {
                repeat(4) {
                    server.accept().use { socket ->
                        socket.soTimeout = 5_000
                        val reader = socket.getInputStream().bufferedReader()
                        val headers = reader.lineSequence().takeWhile { it.isNotEmpty() }.toList()
                        val path = headers.first().split(' ')[1]
                        val authorization = headers.firstOrNull { it.startsWith("Authorization:", true) }
                            ?.substringAfter(':')?.trim().orEmpty()
                        requests.add("${headers.first().substringBefore(' ')} $path $authorization")
                        val length = headers.firstOrNull { it.startsWith("Content-Length:", true) }
                            ?.substringAfter(':')?.trim()?.toInt() ?: 0
                        var remaining = length
                        val buffer = CharArray(4096)
                        while (remaining > 0) {
                            val read = reader.read(buffer, 0, minOf(remaining, buffer.size))
                            check(read > 0)
                            remaining -= read
                        }
                        val response = when (path) {
                            "/api/installations/hello" -> """{"service":"icpc-check-in"}"""
                            "/api/installations" -> """{"installation_id":"device-id"}"""
                            "/api/installations/me" -> """{"public_code":"5963","revoked":false,"contests":[{"id":"contest-id","name":"Test contest"},{"id":"admit","name":"Entrance","permissions":["hall_admission"]},{"id":"both","name":"Full","permissions":["registration","hall_admission"]},{"id":"none","name":"None","permissions":[]},{"id":"register","name":"Registration","permissions":["registration"]}],"contest_requests":[],"badges":[{"id":"badge-id","role":"printer"}],"badge_requests":[]}"""
                            else -> """{"request_id":"request-id","state":"pending"}"""
                        }.toByteArray(Charsets.UTF_8)
                        val header = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: ${response.size}\r\nConnection: close\r\n\r\n"
                        socket.getOutputStream().write(header.toByteArray(Charsets.UTF_8) + response)
                    }
                }
            }
            worker.start()
            val url = "http://127.0.0.1:${server.localPort}"
            assertTrue(InstallationAccessClient(url).hello())
            val client = InstallationAccessClient(url, "device-secret")
            client.enroll(InstallationIdentity("device-id", "Alex", url, "device-secret"))
            val status = client.status()
            assertEquals(listOf(true, false, true, false, true), status.contests.map { it.canRegister })
            assertEquals(listOf(false, true, true, false, false), status.contests.map { it.canAdmit })
            assertEquals("printer", status.badgeRole)
            assertEquals("5963", status.publicCode)
            assertEquals("badge-id", status.badgeSheetId)
            client.requestContest("contest-code")
            worker.join(5_000)
            assertEquals("GET /api/installations/hello ", requests[0])
            assertEquals("POST /api/installations ", requests[1])
            assertEquals("GET /api/installations/me Bearer device-secret", requests[2])
            assertEquals("POST /api/installations/contest-requests Bearer device-secret", requests[3])
        }
    }
}
