import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, test, vi } from 'vitest'
import { AccessSetup } from './AccessSetup'

afterEach(() => { cleanup(); vi.unstubAllGlobals() })

test('admin sets a code and approves a badge registrar with CSRF protection', async () => {
  const overview = { resources: [{ id: 'badge-id', kind: 'badges', name: 'BADGES', code_configured: false }],
    requests: [{ id: 'request-id', kind: 'badges', installation_id: 'device-id', display_name: 'Alex', resource_id: 'badge-id', resource_name: 'BADGES', state: 'pending' }], grants: [] }
  const fetchMock = vi.fn((url: string, options?: RequestInit) => Promise.resolve(url === '/api/admin/access'
    ? { ok: true, json: async () => overview }
    : { ok: true, options }))
  vi.stubGlobal('fetch', fetchMock)
  render(<AccessSetup csrfToken="csrf-value" />)
  fireEvent.change(await screen.findByLabelText('Resource'), { target: { value: 'badge-id' } })
  fireEvent.change(screen.getByLabelText('Invitation code'), { target: { value: 'badge-secret-code' } })
  fireEvent.click(screen.getByRole('button', { name: 'Save code' }))
  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith('/api/admin/access/code', expect.objectContaining({
    method: 'POST', headers: expect.objectContaining({ 'X-CSRF-Token': 'csrf-value' }),
    body: JSON.stringify({ kind: 'badges', resource_id: 'badge-id', code: 'badge-secret-code' }),
  })))
  fireEvent.change(screen.getByLabelText('Badge role'), { target: { value: 'printer' } })
  fireEvent.click(screen.getByRole('button', { name: 'Approve' }))
  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith('/api/admin/access/requests/request-id/decision', expect.objectContaining({
    body: JSON.stringify({ kind: 'badges', decision: 'approved', role: 'printer' }),
  })))
  fireEvent.click(screen.getByRole('button', { name: 'Reject' }))
  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith('/api/admin/access/requests/request-id/decision', expect.objectContaining({
    body: JSON.stringify({ kind: 'badges', decision: 'rejected' }),
  })))
})

test('contest access does not expose BADGES resources or grants', async () => {
  const overview = { resources: [
    { id: 'contest-a', kind: 'contest', name: 'Contest A', code_configured: true, code_value: 'Тест ☆' },
    { id: 'contest-b', kind: 'contest', name: 'Contest B', code_configured: true },
    { id: 'badge-id', kind: 'badges', name: 'BADGES', code_configured: true },
  ], requests: [
    { id: 'request-a', kind: 'contest', installation_id: 'device-a', display_name: 'Alice', resource_id: 'contest-a', resource_name: 'Contest A', state: 'pending' },
    { id: 'request-b', kind: 'badges', installation_id: 'device-b', display_name: 'Bob', resource_id: 'badge-id', resource_name: 'BADGES', state: 'pending' },
  ], grants: [] }
  const fetchMock = vi.fn(async () => ({ ok: true, json: async () => overview }))
  vi.stubGlobal('fetch', fetchMock)
  render(<AccessSetup csrfToken="csrf" scope="contest" contestId="contest-a" />)
  expect(await screen.findByText('Тест ☆')).toBeTruthy()
  expect(screen.queryByLabelText('Resource')).toBeNull()
  fireEvent.click(screen.getByRole('button', { name: 'Change' }))
  fireEvent.change(screen.getByLabelText('New code word'), { target: { value: '★' } })
  fireEvent.click(screen.getByRole('button', { name: 'Save code' }))
  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith('/api/admin/access/code', expect.objectContaining({
    body: JSON.stringify({ kind: 'contest', resource_id: 'contest-a', code: '★' }),
  })))
  expect(screen.getByText(/Alice/)).toBeTruthy()
  expect(screen.queryByText(/Bob/)).toBeNull()
})

test('badge access shows the current word and lets an admin correct either role', async () => {
  const overview = { resources: [{ id: 'badge-id', kind: 'badges', name: 'BADGES', code_configured: true, code_value: 'Old ☆' }],
    requests: [], grants: [
      { id: 'grant-a', kind: 'badges', installation_id: 'device-a', display_name: 'Alice', resource_id: 'badge-id', resource_name: 'BADGES', role: 'registrar' },
      { id: 'grant-b', kind: 'badges', installation_id: 'device-b', display_name: 'Bob', resource_id: 'badge-id', resource_name: 'BADGES', role: 'printer' },
    ] }
  const fetchMock = vi.fn(async () => ({ ok: true, json: async () => overview }))
  vi.stubGlobal('fetch', fetchMock)
  render(<AccessSetup csrfToken="csrf" scope="badges" />)
  expect(await screen.findByText('Old ☆')).toBeTruthy()
  fireEvent.click(screen.getByRole('button', { name: 'Change' }))
  const input = screen.getByLabelText('New code word') as HTMLInputElement
  expect(input.type).toBe('text')
  expect(input.minLength).toBe(-1)
  fireEvent.change(input, { target: { value: '★' } })
  fireEvent.click(screen.getByRole('button', { name: 'Save code' }))
  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith('/api/admin/access/code', expect.objectContaining({
    body: JSON.stringify({ kind: 'badges', resource_id: 'badge-id', code: '★' }),
  })))
  fireEvent.click(screen.getByRole('button', { name: 'Promote to printer' }))
  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith('/api/admin/access/grants/grant-a/action', expect.objectContaining({
    body: JSON.stringify({ kind: 'badges', action: 'promote_printer' }),
  })))
  fireEvent.click(screen.getByRole('button', { name: 'Change to registrar' }))
  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith('/api/admin/access/grants/grant-b/action', expect.objectContaining({
    body: JSON.stringify({ kind: 'badges', action: 'demote_registrar' }),
  })))
})

test('installation access includes devices without active contest or BADGES grants', async () => {
  const fetchMock = vi.fn(async (url: string, options?: RequestInit) => {
    if (url === '/api/admin/dashboard?global_only=true') return { ok: true, json: async () => ({ registrars: [
      { id: 'device-id', display_name: 'Alex#1234', revoked: false, contest_grants: 0, badge_role: null, last_seen_at_ms: 1730000000000 },
    ] }) }
    return { ok: true, options }
  })
  vi.stubGlobal('fetch', fetchMock)
  vi.stubGlobal('confirm', vi.fn().mockReturnValue(true))
  render(<AccessSetup csrfToken="csrf" scope="installation" />)
  await screen.findByText(/Alex#1234/)
  fireEvent.click(screen.getByRole('button', { name: 'Revoke installation' }))
  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith('/api/admin/access/installations/device-id/revoke', expect.objectContaining({ method: 'POST' })))
})

test.each([
  ['registration', ['registration']],
  ['hall_admission', ['hall_admission']],
  ['both', ['registration', 'hall_admission']],
] as const)('a contest approval requires a selection and sends %s permissions', async (choice, permissions) => {
  const overview = { resources: [{ id: 'contest-a', kind: 'contest', name: 'Round A', code_configured: true }],
    requests: [{ id: 'req', kind: 'contest', installation_id: 'device', display_name: 'Alice', resource_id: 'contest-a', resource_name: 'Round A', state: 'pending' }], grants: [] }
  const fetchMock = vi.fn(async () => ({ ok: true, json: async () => overview }))
  vi.stubGlobal('fetch', fetchMock)
  render(<AccessSetup csrfToken="csrf" scope="contest" contestId="contest-a" />)
  const approve = await screen.findByRole('button', { name: 'Approve' }) as HTMLButtonElement
  expect(approve.disabled).toBe(true)
  fireEvent.change(screen.getByRole('combobox', { name: 'Contest permissions' }), { target: { value: choice } })
  fireEvent.click(approve)
  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith('/api/admin/access/requests/req/decision', expect.objectContaining({
    headers: expect.objectContaining({ 'X-CSRF-Token': 'csrf' }),
    body: JSON.stringify({ kind: 'contest', decision: 'approved', permissions }),
  })))
})

test('active contest permissions can be reduced or revoked without changing BADGES', async () => {
  const overview = { resources: [{ id: 'contest-a', kind: 'contest', name: 'Round A', code_configured: true }],
    requests: [], grants: [{ id: 'grant', kind: 'contest', installation_id: 'device', display_name: 'Alice', resource_id: 'contest-a',
      resource_name: 'Round A', role: 'registrar', permissions: ['registration', 'hall_admission'] }] }
  const fetchMock = vi.fn(async () => ({ ok: true, json: async () => overview }))
  vi.stubGlobal('fetch', fetchMock)
  vi.stubGlobal('confirm', vi.fn().mockReturnValue(true))
  render(<AccessSetup csrfToken="csrf" scope="contest" contestId="contest-a" />)
  const selector = await screen.findByRole('combobox', { name: 'Contest permissions' }) as HTMLSelectElement
  expect(selector.value).toBe('both')
  fireEvent.change(selector, { target: { value: 'hall_admission' } })
  fireEvent.click(screen.getByRole('button', { name: 'Save permissions' }))
  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith('/api/admin/access/grants/grant/action', expect.objectContaining({
    headers: expect.objectContaining({ 'X-CSRF-Token': 'csrf' }),
    body: JSON.stringify({ kind: 'contest', action: 'set_permissions', permissions: ['hall_admission'] }),
  })))
  fireEvent.click(screen.getByRole('button', { name: 'Revoke grant' }))
  await waitFor(() => expect(fetchMock).toHaveBeenCalledWith('/api/admin/access/grants/grant/action', expect.objectContaining({
    body: JSON.stringify({ kind: 'contest', action: 'revoke' }),
  })))
})
