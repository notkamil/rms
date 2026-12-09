import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, test, vi } from 'vitest'
import { CheckinDiscrepancies } from './CheckinDiscrepancies'

const conflict = {
  id: 'conflict-1', contest_id: 'contest-1', team_id: 'team-1', team_number: '007',
  created_at: '2026-11-29T11:00:00Z', registration_version: 4, desired_version: 4, delivered_version: 3,
  previous_projection: { status: 'REGISTRED', comment: '', materials: [['T-shirt', 'FALSE']], metadata: ['old', 'initial'] },
  observed_projection: { status: 'REG WITH COMM', comment: 'New note', materials: [['T-shirt', 'TRUE']], metadata: ['old', 'initial'] },
  desired_projection: { status: 'REGISTRED', comment: '', materials: [['T-shirt', 'FALSE']], metadata: ['new', 'registrar#1234'] },
  can_apply_manual: true, manual_block_reason: null,
  manual_conversion_preview: { free_comment: 'New note', received_materials: ['T-shirt'] },
}

function ok(value: unknown) { return { ok: true, status: 200, json: async () => value } }
function setup(item: unknown = conflict) {
  const fetchMock = vi.fn()
    .mockResolvedValueOnce(ok([item]))
    .mockResolvedValueOnce(ok(item))
  vi.stubGlobal('fetch', fetchMock)
  vi.stubGlobal('confirm', vi.fn(() => true))
  render(<CheckinDiscrepancies csrfToken="csrf-token" />)
  fireEvent.click(screen.getByRole('button', { name: 'Load sheet discrepancies' }))
  return fetchMock
}

async function open() {
  fireEvent.click(await screen.findByRole('button', { name: /Team 007 · detected/ }))
  await screen.findByText('Team 007 check-in discrepancy')
}

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

test('compares all CHECK-IN fields and sends the exact safe manual resolution contract', async () => {
  const fetchMock = setup()
  await open()
  expect(screen.getByText('New note')).toBeTruthy()
  expect(screen.getByText('Material · T-shirt')).toBeTruthy()
  expect(screen.getByText('Last updated')).toBeTruthy()
  expect(screen.getByText('By whom')).toBeTruthy()
  expect(screen.queryByText('No previously confirmed check-in projection is available.')).toBeNull()
  fetchMock.mockResolvedValueOnce(ok({ outcome: 'accepted', resolution: 'apply_manual', registration_version: 5, desired_version: 5 }))
    .mockResolvedValueOnce(ok([]))
  fireEvent.click(screen.getByRole('button', { name: 'Apply manual edit' }))
  await screen.findByText('Check-in discrepancy resolved.')
  expect(fetchMock).toHaveBeenCalledWith('/api/admin/checkin-conflicts/conflict-1/resolve', {
    method: 'POST', headers: { 'Content-Type': 'application/json', 'X-CSRF-Token': 'csrf-token' },
    body: JSON.stringify({
      resolution: 'apply_manual', expected_registration_version: 4, expected_desired_version: 4,
      expected_observed_projection: conflict.observed_projection,
    }),
  })
})

test('disables unsafe manual conversion but permits explicit PostgreSQL resolution', async () => {
  const unsafe = { ...conflict, can_apply_manual: false, manual_conversion_preview: null,
    manual_block_reason: 'status is ambiguous' }
  const fetchMock = setup(unsafe)
  await open()
  expect((screen.getByRole('button', { name: 'Apply manual edit' }) as HTMLButtonElement).disabled).toBe(true)
  expect(screen.getByText(/Review the team in the registration editor/)).toBeTruthy()
  fetchMock.mockResolvedValueOnce(ok({ outcome: 'accepted', resolution: 'keep_postgresql', registration_version: 4, desired_version: 4 }))
    .mockResolvedValueOnce(ok([]))
  fireEvent.click(screen.getByRole('button', { name: 'Keep PostgreSQL' }))
  await screen.findByText('Check-in discrepancy resolved.')
  expect(fetchMock.mock.calls[2][1].body).toContain('"resolution":"keep_postgresql"')
})

test('reloads changed conflict after a stale resolution without reporting success', async () => {
  const fetchMock = setup()
  await open()
  const newer = { ...conflict, registration_version: 5, desired_version: 5 }
  fetchMock.mockResolvedValueOnce({ ok: false, status: 409, json: async () => ({ reason: 'stale_registration_version' }) })
    .mockResolvedValueOnce(ok(newer))
    .mockResolvedValueOnce(ok([newer]))
  fireEvent.click(screen.getByRole('button', { name: 'Keep PostgreSQL' }))
  await screen.findByRole('alert')
  expect(screen.getByText(/Registration version 5 · delivered 3 · desired 5/)).toBeTruthy()
  expect(screen.queryByText('Check-in discrepancy resolved.')).toBeNull()
})

test('keeps details on an unsafe conversion rejected by the server', async () => {
  const fetchMock = setup()
  await open()
  const updated = { ...conflict, can_apply_manual: false, manual_conversion_preview: null, manual_block_reason: 'status changed' }
  fetchMock.mockResolvedValueOnce({ ok: false, status: 422, json: async () => ({ reason: 'manual_conversion_unsafe' }) })
    .mockResolvedValueOnce(ok(updated))
    .mockResolvedValueOnce(ok([updated]))
  fireEvent.click(screen.getByRole('button', { name: 'Apply manual edit' }))
  await waitFor(() => expect((screen.getByRole('button', { name: 'Apply manual edit' }) as HTMLButtonElement).disabled).toBe(true))
  expect(screen.getByRole('alert').textContent).toContain('can no longer be converted safely')
})
