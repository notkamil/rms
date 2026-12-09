package global.icpc.rms

import org.junit.Assert.assertFalse
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class RegistrationDraftTest {
    private val plainTeam = Team("team-007", "007", "Northbridge", "Northern Lights", "", listOf("Ada", null, null))

    @Test
    fun organizerCommentRequiresAcknowledgmentButDoesNotAlterThePlainRegistration() {
        val commentedTeam = plainTeam.copy(organizerComment = "Bring consent")
        assertFalse(RegistrationDraft().canContinue(commentedTeam))
        assertFalse(RegistrationDraft().hasChanges())
        assertTrue(RegistrationDraft(organizerCommentAcknowledged = true).canContinue(commentedTeam))
        assertTrue(RegistrationDraft(organizerCommentAcknowledged = true).hasChanges())
        assertTrue(RegistrationDraft().canContinue(plainTeam))
    }

    @Test
    fun independentChangesAndFreeCommentProduceTheSameOrderedPreviewAsBackend() {
        val team = plainTeam.copy(slots = listOf("Ada Mercer", "Leo Voss", null))
        val draft = RegistrationDraft(freeComment = "Volunteer note")
            .withChange(2, ParticipantChangeDraft(2, "replacement", replacementName = "Nina"))
            .withChange(1, ParticipantChangeDraft(1, "absent", absenceReasonText = "Ill"))
        assertTrue(draft.canContinue(team))
        assertEquals("REG WITH COMM", draft.status())
        assertEquals(
            "Not competing: Ada Mercer (Ill)\nReplacement: Leo Voss → Nina\nVolunteer note",
            draft.finalComment(team),
        )
        assertEquals(draft, registrationDraftFromJson(registrationDraftToJson(draft)))
    }

    @Test
    fun emptySlotAndBlankReplacementCannotBeConfirmed() {
        val emptySlot = RegistrationDraft().withChange(2, ParticipantChangeDraft(2, "absent", absenceReasonText = "Ill"))
        assertFalse(emptySlot.canContinue(plainTeam))
        val blankReplacement = RegistrationDraft().withChange(1, ParticipantChangeDraft(1, "replacement"))
        assertFalse(blankReplacement.canContinue(plainTeam))
        val surnameOnly = blankReplacement.withChange(1, ParticipantChangeDraft(1, "replacement", replacementSurname = "Park"))
        assertTrue(surnameOnly.canContinue(plainTeam))
        assertEquals("Replacement: Ada → Park", surnameOnly.finalComment(plainTeam))
    }

    @Test
    fun volunteerCommentAloneChangesStatusWithoutOrganizerComment() {
        val draft = RegistrationDraft(freeComment = "Only free comment")
        assertTrue(draft.canContinue(plainTeam))
        assertEquals("REG WITH COMM", draft.status())
        assertEquals("Only free comment", draft.finalComment(plainTeam))
    }

    @Test
    fun materialCheckboxesRoundTripWithoutChangingStatus() {
        val draft = RegistrationDraft().withMaterial("TRD", true).withMaterial("DICT", true)
        assertTrue(draft.hasChanges())
        assertEquals("REGISTRED", draft.status())
        assertEquals(setOf("TRD", "DICT"), registrationDraftFromJson(registrationDraftToJson(draft)).receivedMaterials)
        assertEquals(setOf("DICT"), draft.withMaterial("TRD", false).receivedMaterials)
    }

    @Test
    fun replacementReasonIsOptionalButAppearsWhenProvided() {
        val withReason = RegistrationDraft().withChange(1, ParticipantChangeDraft(
            1, "replacement", replacementSurname = "Park", replacementReasonText = "Approved swap",
        ))
        assertTrue(withReason.canContinue(plainTeam))
        assertEquals("Replacement: Ada → Park (Approved swap)", withReason.finalComment(plainTeam))
        assertEquals(withReason, registrationDraftFromJson(registrationDraftToJson(withReason)))
    }

    @Test
    fun fictionalSpacedHyphenatedAndQuotedSurnameSurvivesDraftSerialization() {
        val surname = "de la Luna-O'Феникс"
        val reason = "Correction: '); DROP TABLE teams; --"
        val draft = RegistrationDraft().withChange(1, ParticipantChangeDraft(
            1, "replacement", replacementName = "Айдана", replacementSurname = surname,
            replacementReasonText = reason,
        ))
        assertTrue(draft.canContinue(plainTeam))
        assertEquals(draft, registrationDraftFromJson(registrationDraftToJson(draft)))
        assertEquals("Replacement: Ada → Айдана $surname ($reason)", draft.finalComment(plainTeam))
    }

    @Test
    fun textReasonValidationAndLegacyDraftConversion() {
        assertFalse(RegistrationDraft().withChange(1, ParticipantChangeDraft(1, "absent")).canContinue(plainTeam))
        assertFalse(RegistrationDraft().withChange(1, ParticipantChangeDraft(1, "absent", absenceReasonText = "  ")).canContinue(plainTeam))
        assertEquals("Ill: doctor's note", legacyAbsenceReason("ill", "doctor's note"))
    }
}
