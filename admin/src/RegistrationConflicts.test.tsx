import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, test, vi } from 'vitest'
import { RegistrationConflicts } from './RegistrationConflicts'

const empty = { version: 3, source_revision: 1, participant_changes: [], free_comment: '', received_materials: [] }
const conflict = {
  id: 'conflict-1', contest_id: 'contest-1', team_id: 'team-1', team_number: '007',
  operation_id: 'phone-operation-1', kind: 'registration.edit',
  base_snapshot: empty,
  current_snapshot: { ...empty, version: 4, free_comment: 'Server note',
    participant_changes: [{ slot_no: 1, kind: 'absent', absence_reason_text: 'Sick', replacement_reason_text: null,
      replacement_name: null, replacement_surname: null }] },
  proposed_snapshot: { ...empty, version: 3, free_comment: 'Phone note', received_materials: ['kit'] },
  author: { kind: 'installation', id: 'phone-1', name: 'Phone volunteer' },
  current_author: { kind: 'installation', id: 'phone-2', name: 'Server volunteer' },
  current_accepted_at: '2026-11-29T11:00:00Z', created_at: '2026-11-29T11:01:00Z',
  resolved_at: null, resolution_operation_id: null,
  source_context: { team_name: 'Byte Bards', university: 'Northbridge University', slots: ['Alex Smith', 'Sam Lee', null] },
}

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

test('compares all editable fields and submits an explicit mixed resolution with CSRF and current version', async () => {
  const fetchMock = vi.fn()
    .mockResolvedValueOnce({ ok: true, json: async () => [conflict] })
    .mockResolvedValueOnce({ ok: true, json: async () => conflict })
    .mockResolvedValueOnce({ ok: true, json: async () => ({ outcome: 'accepted' }) })
    .mockResolvedValueOnce({ ok: true, json: async () => [] })
  vi.stubGlobal('fetch', fetchMock)
  vi.stubGlobal('crypto', { randomUUID: () => 'resolution-operation-1' })

  render(<RegistrationConflicts csrfToken="csrf-value" />)
  fireEvent.click(screen.getByRole('button', { name: 'Load registration conflicts' }))
  fireEvent.click(await screen.findByRole('button', { name: /Team 007 · Phone volunteer/ }))
  expect(await screen.findByText('Phone edit by Phone volunteer · Current server edit by Server volunteer')).toBeTruthy()
  expect(screen.getByText('Source team: Byte Bards · Northbridge University')).toBeTruthy()
  expect(screen.getByText('Base version 3 · Current version 4 · Accepted 29.11.26 14:00:00 UTC+3')).toBeTruthy()
  expect(screen.getByText('Sick')).toBeTruthy()
  expect(screen.getByText('Phone note')).toBeTruthy()
  expect(screen.getByText('kit')).toBeTruthy()
  expect(screen.getByRole('row', { name: /Contestant 3 · Replacement surname/ })).toBeTruthy()
  expect(screen.getByRole('button', { name: 'Save resolution' })).toHaveProperty('disabled', true)

  fireEvent.change(screen.getByRole('combobox', { name: 'Volunteer comment · Use' }), { target: { value: 'proposed' } })
  fireEvent.change(screen.getByRole('combobox', { name: 'Received materials · Use' }), { target: { value: 'manual' } })
  fireEvent.change(screen.getByRole('textbox', { name: 'Manual value for Received materials' }), { target: { value: 'kit\nlunch' } })
  fireEvent.change(screen.getByRole('combobox', { name: 'Contestant 1 · Change · Use' }), { target: { value: 'current' } })
  fireEvent.change(screen.getByRole('combobox', { name: 'Contestant 1 · Absence reason · Use' }), { target: { value: 'current' } })
  fireEvent.click(screen.getByRole('button', { name: 'Save resolution' }))

  await waitFor(() => expect(fetchMock).toHaveBeenCalledTimes(4))
  expect(fetchMock.mock.calls[2][0]).toBe('/api/admin/registration-conflicts/conflict-1/resolve')
  expect(fetchMock.mock.calls[2][1]).toMatchObject({
    method: 'POST', headers: { 'X-CSRF-Token': 'csrf-value', 'Content-Type': 'application/json' },
  })
  const body = JSON.parse(fetchMock.mock.calls[2][1].body as string)
  expect(body).toEqual({
    operation_id: 'resolution-operation-1', expected_current_version: 4,
    chosen_snapshot: {
      version: 4, source_revision: 1, free_comment: 'Phone note', received_materials: ['kit', 'lunch'],
      participant_changes: [{ slot_no: 1, kind: 'absent', absence_reason_text: 'Sick',
        absence_reason_code: null, absence_reason_details: null,
        replacement_reason_text: null, replacement_name: null, replacement_surname: null }],
    },
  })
  expect(await screen.findByRole('status')).toHaveProperty('textContent', 'Conflict resolved. The new operation was recorded.')
  expect(screen.getByText('No registration conflicts.')).toBeTruthy()
}, 10_000)

test('keeps a stale conflict open, refreshes it, and asks for another review', async () => {
  const changed = { ...conflict, current_snapshot: { ...conflict.current_snapshot, version: 5, free_comment: 'Newer server note' } }
  const fetchMock = vi.fn()
    .mockResolvedValueOnce({ ok: true, json: async () => [conflict] })
    .mockResolvedValueOnce({ ok: true, json: async () => conflict })
    .mockResolvedValueOnce({ ok: false, status: 409 })
    .mockResolvedValueOnce({ ok: true, json: async () => changed })
  vi.stubGlobal('fetch', fetchMock)
  vi.stubGlobal('crypto', { randomUUID: () => 'resolution-operation-2' })

  render(<RegistrationConflicts csrfToken="csrf-value" />)
  fireEvent.click(screen.getByRole('button', { name: 'Load registration conflicts' }))
  fireEvent.click(await screen.findByRole('button', { name: /Team 007 · Phone volunteer/ }))
  await screen.findByRole('button', { name: 'Save resolution' })
  fireEvent.change(screen.getByRole('combobox', { name: 'Volunteer comment · Use' }), { target: { value: 'current' } })
  fireEvent.change(screen.getByRole('combobox', { name: 'Received materials · Use' }), { target: { value: 'current' } })
  fireEvent.change(screen.getByRole('combobox', { name: 'Contestant 1 · Change · Use' }), { target: { value: 'current' } })
  fireEvent.change(screen.getByRole('combobox', { name: 'Contestant 1 · Absence reason · Use' }), { target: { value: 'current' } })
  fireEvent.click(screen.getByRole('button', { name: 'Save resolution' }))
  expect(await screen.findByRole('alert')).toHaveProperty('textContent',
    'The server version changed or this conflict was already resolved. The details were refreshed; review them again.')
  expect(screen.getByText(/Current version 5/)).toBeTruthy()
  expect(screen.getByText('Newer server note')).toBeTruthy()
})

test('blocks an incompatible field combination before sending and preserves the choices', async () => {
  const fetchMock = vi.fn()
    .mockResolvedValueOnce({ ok: true, json: async () => [conflict] })
    .mockResolvedValueOnce({ ok: true, json: async () => conflict })
  vi.stubGlobal('fetch', fetchMock)

  render(<RegistrationConflicts csrfToken="csrf-value" />)
  fireEvent.click(screen.getByRole('button', { name: 'Load registration conflicts' }))
  fireEvent.click(await screen.findByRole('button', { name: /Team 007 · Phone volunteer/ }))
  await screen.findByRole('button', { name: 'Save resolution' })
  for (const field of ['Volunteer comment', 'Received materials', 'Contestant 1 · Change', 'Contestant 1 · Absence reason']) {
    fireEvent.change(screen.getByRole('combobox', { name: `${field} · Use` }), { target: { value: 'current' } })
  }
  expect(screen.getByRole('button', { name: 'Save resolution' })).toHaveProperty('disabled', false)
  fireEvent.change(screen.getByRole('combobox', { name: 'Contestant 1 · Replacement name · Use' }), { target: { value: 'manual' } })
  fireEvent.change(screen.getByRole('textbox', { name: 'Manual value for Contestant 1 · Replacement name' }), { target: { value: 'Jane' } })
  expect(screen.getByRole('alert')).toHaveProperty('textContent',
    'Contestant 1: an absence cannot contain replacement fields or two reason formats.')
  expect(screen.getByRole('button', { name: 'Save resolution' })).toHaveProperty('disabled', true)
  expect(fetchMock).toHaveBeenCalledTimes(2)
  expect(screen.getByRole('textbox', { name: 'Manual value for Contestant 1 · Replacement name' })).toHaveProperty('value', 'Jane')
  fireEvent.change(screen.getByRole('combobox', { name: 'Contestant 1 · Replacement name · Use' }), { target: { value: 'current' } })
  expect(screen.queryByRole('alert')).toBeNull()
  expect(screen.getByRole('button', { name: 'Save resolution' })).toHaveProperty('disabled', false)
})

test('shows a backend validation reason without discarding the reviewed selections', async () => {
  const fetchMock = vi.fn()
    .mockResolvedValueOnce({ ok: true, json: async () => [conflict] })
    .mockResolvedValueOnce({ ok: true, json: async () => conflict })
    .mockResolvedValueOnce({ ok: false, status: 422, json: async () => ({ outcome: 'rejected', reason: 'invalid_material_type' }) })
  vi.stubGlobal('fetch', fetchMock)
  vi.stubGlobal('crypto', { randomUUID: () => 'resolution-operation-3' })

  render(<RegistrationConflicts csrfToken="csrf-value" />)
  fireEvent.click(screen.getByRole('button', { name: 'Load registration conflicts' }))
  fireEvent.click(await screen.findByRole('button', { name: /Team 007 · Phone volunteer/ }))
  await screen.findByRole('button', { name: 'Save resolution' })
  for (const field of ['Volunteer comment', 'Received materials', 'Contestant 1 · Change', 'Contestant 1 · Absence reason']) {
    fireEvent.change(screen.getByRole('combobox', { name: `${field} · Use` }), { target: { value: 'current' } })
  }
  fireEvent.click(screen.getByRole('button', { name: 'Save resolution' }))
  expect(await screen.findByRole('alert')).toHaveProperty('textContent',
    'One or more selected material keys are unavailable for this contest.')
  expect(screen.queryByRole('status')).toBeNull()
  expect(screen.getByRole('combobox', { name: 'Volunteer comment · Use' })).toHaveProperty('value', 'current')
  expect(fetchMock).toHaveBeenCalledTimes(3)
})
