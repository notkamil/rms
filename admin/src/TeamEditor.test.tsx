import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { afterEach, expect, test, vi } from 'vitest'
import { TeamEditor } from './TeamEditor'
import type { Team } from './teamTypes'

afterEach(() => { cleanup(); vi.unstubAllGlobals(); vi.restoreAllMocks() })

const team: Team = {
  id: 'team-1', number: '007', name: 'Byte Bards', univ: 'Northbridge', organizer_comment: '',
  slots: ['Ada Mercer', null, null], source_revision: 1, registration_id: 'reg-1', registration_version: 2,
  free_comment: 'Original', participant_changes: [], received_materials: ['TRD'], sheets_state: 'delivered',
}

test('shows three contestant cards and previews participant changes only when present', () => {
  render(<TeamEditor contestId="contest-1" team={{ ...team, slots: ['Ada Mercer', 'Leo Voss', 'Mia Reed'] }}
    materialTypes={[{ key: 'TRD' }]} csrfToken="csrf" onSaved={() => {}} />)
  const first = screen.getByRole('group', { name: 'Contestant 1: Ada Mercer' })
  expect(screen.getAllByRole('group', { name: /^Contestant \d:/ })).toHaveLength(3)
  expect(screen.queryByText('Auto comment')).toBeNull()
  fireEvent.change(within(first).getByRole('combobox', { name: 'Participation' }), { target: { value: 'absent' } })
  fireEvent.change(within(first).getByRole('textbox', { name: 'Reason (required)' }), { target: { value: 'Absent for testing' } })
  expect(screen.getByText('Auto comment')).toBeTruthy()
  expect(screen.getByText('Not competing: Ada Mercer (Absent for testing)')).toBeTruthy()
  fireEvent.change(within(first).getByRole('combobox', { name: 'Participation' }), { target: { value: 'unchanged' } })
  expect(screen.queryByText('Auto comment')).toBeNull()
})

test('new server version preserves draft and requires explicit reload before save', () => {
  const fetchMock = vi.fn()
  vi.stubGlobal('fetch', fetchMock)
  vi.spyOn(window, 'confirm').mockReturnValue(true)
  const { rerender } = render(<TeamEditor contestId="contest-1" team={team} materialTypes={[{ key: 'TRD' }]} csrfToken="csrf"
    onSaved={() => {}} />)
  fireEvent.change(screen.getByRole('textbox', { name: 'Registrar comment' }), { target: { value: 'Draft' } })
  rerender(<TeamEditor contestId="contest-1" team={{ ...team, registration_version: 3, free_comment: 'Phone update' }}
    materialTypes={[{ key: 'TRD' }]} csrfToken="csrf" onSaved={() => {}} />)
  expect(screen.getByRole('textbox', { name: 'Registrar comment' })).toHaveProperty('value', 'Draft')
  expect(screen.getByRole('button', { name: 'Save registration' })).toHaveProperty('disabled', true)
  expect(fetchMock).not.toHaveBeenCalled()
  fireEvent.click(screen.getByRole('button', { name: 'Load latest' }))
  expect(screen.getByRole('textbox', { name: 'Registrar comment' })).toHaveProperty('value', 'Phone update')
  expect(screen.getByRole('button', { name: 'Save registration' })).toHaveProperty('disabled', false)
})

test('saves a full versioned edit with CSRF and all materials', async () => {
  const fetchMock = vi.fn(async () => ({ ok: true, json: async () => ({ outcome: 'accepted' }) }))
  vi.stubGlobal('fetch', fetchMock)
  const onSaved = vi.fn()
  render(<TeamEditor contestId="contest-1" team={team} materialTypes={[{ key: 'TRD' }, { key: 'DICT' }]}
    csrfToken="csrf" onSaved={onSaved} />)
  fireEvent.change(screen.getByRole('textbox', { name: 'Registrar comment' }), { target: { value: 'Admin edit' } })
  fireEvent.click(screen.getByRole('checkbox', { name: 'DICT' }))
  fireEvent.click(screen.getByRole('button', { name: 'Save registration' }))
  await waitFor(() => expect(onSaved).toHaveBeenCalledTimes(1))
  const [url, options] = fetchMock.mock.calls[0] as unknown as [string, RequestInit]
  expect(url).toBe('/api/admin/contests/contest-1/teams/team-1/registration')
  expect((options.headers as Record<string, string>)['X-CSRF-Token']).toBe('csrf')
  const body = JSON.parse(options.body as string)
  expect(body.before).toMatchObject({ version: 2, free_comment: 'Original', received_materials: ['TRD'] })
  expect(body.after).toMatchObject({ version: 3, free_comment: 'Admin edit', received_materials: ['TRD', 'DICT'] })
})

test('initial registration retries an uncertain response with the same operation ID', async () => {
  const fetchMock = vi.fn()
    .mockRejectedValueOnce(new Error('connection lost'))
    .mockResolvedValueOnce({ ok: true, json: async () => ({ outcome: 'accepted' }) })
  vi.stubGlobal('fetch', fetchMock)
  const onSaved = vi.fn()
  const { rerender } = render(<TeamEditor contestId="contest-1" team={{ ...team, registration_id: null, registration_version: null,
    free_comment: '', received_materials: [], organizer_comment: 'Ask the coach' }}
    materialTypes={[]} csrfToken="csrf" onSaved={onSaved} />)
  fireEvent.click(screen.getByRole('checkbox', { name: 'I have read the organizer comment' }))
  fireEvent.click(screen.getByRole('button', { name: 'Save registration' }))
  expect(await screen.findByText('The result is unknown. Retry the same save to check it safely.')).toBeTruthy()
  rerender(<TeamEditor contestId="contest-1" team={{ ...team, registration_version: 1 }}
    materialTypes={[]} csrfToken="csrf" onSaved={onSaved} />)
  fireEvent.click(screen.getByRole('button', { name: 'Retry save' }))
  await waitFor(() => expect(onSaved).toHaveBeenCalledTimes(1))
  expect(fetchMock).toHaveBeenCalledTimes(2)
  const first = JSON.parse((fetchMock.mock.calls[0] as unknown as [string, RequestInit])[1].body as string)
  const second = JSON.parse((fetchMock.mock.calls[1] as unknown as [string, RequestInit])[1].body as string)
  expect(second).toEqual(first)
  expect(first).toMatchObject({ before: { version: 0 }, after: { version: 1 }, organizer_comment_ack: true })
})
