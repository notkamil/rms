package global.icpc.rms

import android.content.Context
import androidx.room.Dao
import androidx.room.Database
import androidx.room.Entity
import androidx.room.Index
import androidx.room.Insert
import androidx.room.OnConflictStrategy
import androidx.room.PrimaryKey
import androidx.room.Query
import androidx.room.Room
import androidx.room.RoomDatabase
import androidx.room.migration.Migration
import androidx.sqlite.db.SupportSQLiteDatabase
import kotlinx.coroutines.flow.Flow

@Entity(tableName = "access_cache")
internal data class CachedAccess(
    @PrimaryKey val installationId: String,
    val json: String,
    val fetchedAt: Long,
)

@Entity(tableName = "contest_cache", primaryKeys = ["installationId", "contestId"])
internal data class CachedContest(
    val installationId: String,
    val contestId: String,
    val json: String,
    val fetchedAt: Long,
)

@Entity(tableName = "badge_cache", primaryKeys = ["installationId", "sheetId"])
internal data class CachedBadges(
    val installationId: String,
    val sheetId: String,
    val categoriesJson: String?,
    val myRequestsJson: String?,
    val allRequestsJson: String?,
    val fetchedAt: Long,
)

@Entity(
    tableName = "outgoing_operations",
    indices = [Index(value = ["operationId"], unique = true), Index(value = ["installationId", "state", "sequenceNo"])],
)
internal data class OutgoingOperation(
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
    val createdAt: Long = System.currentTimeMillis(),
    val receivedAt: Long? = null,
)

@Entity(tableName = "operation_dependencies")
internal data class OperationDependency(
    @PrimaryKey val operationId: String,
    val predecessorId: String,
)

@Entity(tableName = "permission_stops", primaryKeys = ["installationId", "serverUrl", "scopeKind", "scopeId"])
internal data class PermissionStop(
    val installationId: String,
    val serverUrl: String,
    val scopeKind: String,
    val scopeId: String,
    val createdAt: Long = System.currentTimeMillis(),
)

@Entity(tableName = "local_projections", primaryKeys = ["installationId", "targetKind", "targetId"])
internal data class LocalProjection(
    val installationId: String,
    val targetKind: String,
    val targetId: String,
    val operationId: String,
    val json: String,
)

@Entity(tableName = "operation_snapshots")
internal data class LocalOperationSnapshot(
    @PrimaryKey val operationId: String,
    val beforeJson: String,
    val afterJson: String,
)

@Entity(tableName = "sync_cursors", primaryKeys = ["installationId", "contestId"])
internal data class SyncCursor(
    val installationId: String,
    val contestId: String,
    val position: Long,
)

@Dao
internal interface LocalStateDao {
    @Query("SELECT * FROM access_cache WHERE installationId = :installationId")
    suspend fun access(installationId: String): CachedAccess?

    @Insert(onConflict = OnConflictStrategy.REPLACE)
    suspend fun saveAccess(value: CachedAccess)

    @Query("SELECT * FROM contest_cache WHERE installationId = :installationId AND contestId = :contestId")
    suspend fun contest(installationId: String, contestId: String): CachedContest?

    @Insert(onConflict = OnConflictStrategy.REPLACE)
    suspend fun saveContest(value: CachedContest)

    @Query("SELECT * FROM badge_cache WHERE installationId = :installationId AND sheetId = :sheetId")
    suspend fun badges(installationId: String, sheetId: String): CachedBadges?

    @Insert(onConflict = OnConflictStrategy.REPLACE)
    suspend fun saveBadges(value: CachedBadges)

    @Insert(onConflict = OnConflictStrategy.ABORT)
    suspend fun insertOperation(value: OutgoingOperation)

    @Insert(onConflict = OnConflictStrategy.ABORT)
    suspend fun insertDependency(value: OperationDependency)

    @Query("SELECT o.* FROM outgoing_operations o JOIN operation_dependencies d ON d.operationId = o.operationId WHERE d.predecessorId = :predecessorId ORDER BY o.sequenceNo")
    suspend fun dependentOperations(predecessorId: String): List<OutgoingOperation>

    @Insert(onConflict = OnConflictStrategy.REPLACE)
    suspend fun savePermissionStop(value: PermissionStop)

    @Query("SELECT * FROM permission_stops WHERE installationId = :installationId AND serverUrl = :serverUrl AND (scopeKind = 'installation' OR (scopeKind = :scopeKind AND scopeId = :scopeId)) LIMIT 1")
    suspend fun permissionStop(installationId: String, serverUrl: String, scopeKind: String, scopeId: String): PermissionStop?

    @Query("DELETE FROM permission_stops WHERE installationId = :installationId AND serverUrl = :serverUrl")
    suspend fun clearPermissionStops(installationId: String, serverUrl: String)

    @Query("""DELETE FROM permission_stops WHERE installationId = :installationId AND serverUrl = :serverUrl
        AND scopeKind = :scopeKind AND scopeId = :scopeId""")
    suspend fun clearPermissionStop(installationId: String, serverUrl: String, scopeKind: String, scopeId: String)

    @Query("""UPDATE outgoing_operations SET state = 'pending', reason = NULL
        WHERE installationId = :installationId AND serverUrl = :serverUrl AND contestId = :contestId
        AND targetKind = 'admission' AND state = 'paused' AND reason = 'permission_denied'""")
    suspend fun resumeAdmissions(installationId: String, serverUrl: String, contestId: String): Int

    @Query("UPDATE outgoing_operations SET state = 'pending', reason = NULL WHERE installationId = :installationId AND serverUrl = :serverUrl AND state = 'paused' AND reason = 'permission_denied'")
    suspend fun resumePermissionPaused(installationId: String, serverUrl: String): Int

    @Query("UPDATE outgoing_operations SET state = 'paused', reason = CASE WHEN state = 'sending' AND path LIKE '/api/contests/%/operations' THEN 'receipt_unknown' ELSE 'permission_denied' END WHERE installationId = :installationId AND serverUrl = :serverUrl AND state IN ('pending', 'sending') AND operationId != :rejectedId AND (:scopeKind = 'installation' OR (:scopeKind = 'contest' AND targetKind = 'team' AND contestId = :scopeId) OR (:scopeKind = 'admission' AND targetKind = 'admission' AND contestId = :scopeId) OR (:scopeKind = 'badges' AND badgeSheetId = :scopeId))")
    suspend fun pausePermissionScope(installationId: String, serverUrl: String, scopeKind: String, scopeId: String, rejectedId: String): Int

    @Insert(onConflict = OnConflictStrategy.REPLACE)
    suspend fun insertProjection(value: LocalProjection)

    @Insert(onConflict = OnConflictStrategy.ABORT)
    suspend fun insertOperationSnapshot(value: LocalOperationSnapshot)

    @Query("SELECT * FROM operation_snapshots WHERE operationId = :operationId")
    suspend fun operationSnapshot(operationId: String): LocalOperationSnapshot?

    @Query("SELECT * FROM sync_cursors WHERE installationId = :installationId AND contestId = :contestId")
    suspend fun syncCursor(installationId: String, contestId: String): SyncCursor?

    @Insert(onConflict = OnConflictStrategy.REPLACE)
    suspend fun saveSyncCursor(cursor: SyncCursor)

    @Query("SELECT * FROM outgoing_operations WHERE operationId = :operationId")
    suspend fun operation(operationId: String): OutgoingOperation?

    @Query("SELECT * FROM outgoing_operations WHERE installationId = :installationId AND contestId = :contestId AND targetKind = 'admission' AND targetId = :teamId AND state = 'awaiting_reply' LIMIT 1")
    suspend fun awaitingAdmission(installationId: String, contestId: String, teamId: String): OutgoingOperation?

    @Query("""SELECT * FROM outgoing_operations WHERE installationId = :installationId AND contestId = :contestId
        AND targetKind = 'admission' AND targetId = :teamId AND state IN ('pending','sending','paused')
        ORDER BY sequenceNo DESC LIMIT 1""")
    suspend fun lastLocalAdmission(installationId: String, contestId: String, teamId: String): OutgoingOperation?

    @Query("""UPDATE outgoing_operations SET body = :body, state = 'pending'
        WHERE operationId = :operationId AND targetKind = 'admission' AND state = 'awaiting_reply'""")
    suspend fun queueAdmission(operationId: String, body: String): Int

    @Query("UPDATE operation_snapshots SET afterJson = :after WHERE operationId = :id")
    suspend fun updateAdmissionSnapshot(id: String, after: String): Int

    @Query("SELECT o.* FROM outgoing_operations o LEFT JOIN operation_dependencies d ON d.operationId = o.operationId LEFT JOIN outgoing_operations p ON p.operationId = d.predecessorId WHERE o.installationId = :installationId AND o.state IN ('pending', 'sending') AND (d.operationId IS NULL OR p.state IN ('accepted', 'resolved')) ORDER BY o.sequenceNo LIMIT 1")
    suspend fun nextOperation(installationId: String): OutgoingOperation?

    @Query("""SELECT o.* FROM outgoing_operations o
        LEFT JOIN operation_dependencies d ON d.operationId = o.operationId
        LEFT JOIN outgoing_operations p ON p.operationId = d.predecessorId
        WHERE o.installationId = :installationId AND o.state IN ('pending', 'sending')
        AND o.targetKind NOT IN (:deferredKinds)
        AND (d.operationId IS NULL OR p.state IN ('accepted', 'resolved'))
        ORDER BY o.sequenceNo LIMIT :limit""")
    suspend fun pendingOperations(installationId: String, limit: Int,
        deferredKinds: List<String> = emptyList()): List<OutgoingOperation>

    @Query("SELECT * FROM outgoing_operations WHERE installationId = :installationId AND targetKind IN ('team','admission') AND state IN ('pending', 'sending')")
    suspend fun unsentTeamOperations(installationId: String): List<OutgoingOperation>

    @Query("SELECT * FROM outgoing_operations WHERE installationId = :installationId AND serverUrl = :serverUrl AND state = 'conflict' AND contestId IS NOT NULL ORDER BY sequenceNo")
    suspend fun conflictedOperations(installationId: String, serverUrl: String): List<OutgoingOperation>

    @Query("SELECT * FROM outgoing_operations WHERE installationId = :installationId AND serverUrl = :serverUrl AND (state = 'queued' OR (state = 'paused' AND reason = 'receipt_unknown')) AND sequenceNo > :afterSequence ORDER BY sequenceNo LIMIT :limit")
    suspend fun queuedOperationsAfter(installationId: String, serverUrl: String, afterSequence: Long, limit: Int): List<OutgoingOperation>

    @Query("UPDATE outgoing_operations SET state = :state, reason = :reason, receivedAt = CASE WHEN :state IN ('queued', 'accepted') THEN COALESCE(receivedAt, :now) ELSE receivedAt END WHERE operationId = :operationId")
    suspend fun setOperationState(operationId: String, state: String, reason: String?, now: Long = System.currentTimeMillis())

    @Query("SELECT MAX(receivedAt) FROM outgoing_operations WHERE installationId = :installationId AND serverUrl = :serverUrl")
    suspend fun lastUploadAt(installationId: String, serverUrl: String): Long?

    @Query("UPDATE outgoing_operations SET state = 'pending', reason = NULL WHERE installationId = :installationId AND serverUrl = :serverUrl AND targetKind = 'team' AND state = 'rejected' AND reason = 'http_404' AND path LIKE '/api/contests/%/operations'")
    suspend fun retryIntakeRouteNotFound(installationId: String, serverUrl: String): Int

    @Query("SELECT * FROM outgoing_operations WHERE installationId = :installationId ORDER BY sequenceNo DESC")
    fun observeOperations(installationId: String): Flow<List<OutgoingOperation>>

    @Query("SELECT * FROM outgoing_operations WHERE installationId = :installationId AND serverUrl = :serverUrl AND (state IN ('pending', 'sending') OR (state = 'paused' AND reason = 'permission_denied') OR (state = 'rejected' AND reason = 'http_404' AND targetKind = 'team' AND path LIKE '/api/contests/%/operations')) ORDER BY sequenceNo")
    suspend fun uploadCandidates(installationId: String, serverUrl: String): List<OutgoingOperation>

    @Query("SELECT * FROM local_projections WHERE installationId = :installationId AND targetKind = :targetKind AND targetId = :targetId")
    suspend fun projection(installationId: String, targetKind: String, targetId: String): LocalProjection?

    @Query("SELECT * FROM local_projections WHERE installationId = :installationId AND targetKind = :targetKind")
    suspend fun projections(installationId: String, targetKind: String): List<LocalProjection>

    @Query("DELETE FROM local_projections WHERE operationId = :operationId")
    suspend fun deleteProjection(operationId: String)
}

@Database(
    entities = [CachedAccess::class, CachedContest::class, CachedBadges::class, OutgoingOperation::class, LocalProjection::class,
        LocalOperationSnapshot::class, SyncCursor::class, OperationDependency::class, PermissionStop::class],
    version = 5,
    exportSchema = true,
)
internal abstract class LocalStateDatabase : RoomDatabase() {
    abstract fun localState(): LocalStateDao

    companion object {
        @Volatile private var instance: LocalStateDatabase? = null

        internal val MIGRATION_1_2 = object : Migration(1, 2) {
            override fun migrate(db: SupportSQLiteDatabase) {
                db.execSQL("CREATE TABLE IF NOT EXISTS `operation_snapshots` (`operationId` TEXT NOT NULL, `beforeJson` TEXT NOT NULL, `afterJson` TEXT NOT NULL, PRIMARY KEY(`operationId`))")
            }
        }

        internal val MIGRATION_2_3 = object : Migration(2, 3) {
            override fun migrate(db: SupportSQLiteDatabase) {
                db.execSQL("CREATE TABLE IF NOT EXISTS `sync_cursors` (`installationId` TEXT NOT NULL, `contestId` TEXT NOT NULL, `position` INTEGER NOT NULL, PRIMARY KEY(`installationId`, `contestId`))")
            }
        }

        internal val MIGRATION_3_4 = object : Migration(3, 4) {
            override fun migrate(db: SupportSQLiteDatabase) {
                db.execSQL("CREATE TABLE IF NOT EXISTS `operation_dependencies` (`operationId` TEXT NOT NULL, `predecessorId` TEXT NOT NULL, PRIMARY KEY(`operationId`))")
                db.execSQL("CREATE TABLE IF NOT EXISTS `permission_stops` (`installationId` TEXT NOT NULL, `serverUrl` TEXT NOT NULL, `scopeKind` TEXT NOT NULL, `scopeId` TEXT NOT NULL, `createdAt` INTEGER NOT NULL, PRIMARY KEY(`installationId`, `serverUrl`, `scopeKind`, `scopeId`))")
            }
        }

        internal val MIGRATION_4_5 = object : Migration(4, 5) {
            override fun migrate(db: SupportSQLiteDatabase) {
                val present = db.query("PRAGMA table_info(outgoing_operations)").use { cursor ->
                    val nameColumn = cursor.getColumnIndexOrThrow("name")
                    var found = false
                    while (cursor.moveToNext()) if (cursor.getString(nameColumn) == "receivedAt") found = true
                    found
                }
                if (!present) db.execSQL("ALTER TABLE outgoing_operations ADD COLUMN receivedAt INTEGER")
            }
        }

        fun get(context: Context): LocalStateDatabase = instance ?: synchronized(this) {
            instance ?: Room.databaseBuilder(context.applicationContext, LocalStateDatabase::class.java, "checkin-local-state.db")
                .addMigrations(MIGRATION_1_2, MIGRATION_2_3, MIGRATION_3_4, MIGRATION_4_5)
                .build().also { instance = it }
        }
    }
}
