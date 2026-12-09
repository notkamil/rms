import { afterEach, expect, test, vi } from 'vitest'
import { displayTime, offsetLabel, validDisplayOffset } from './displayTime'

afterEach(() => vi.unstubAllEnvs())

test('fixed offset formats one UTC instant independently of browser zone', () => {
  vi.stubEnv('TZ', 'America/Los_Angeles')
  const instant = Date.parse('2026-11-29T11:17:22.627Z')
  expect(displayTime(instant, 180)).toBe('29.11.26 14:17:22 UTC+3')
  expect(displayTime(instant, -210)).toBe('29.11.26 07:47:22 UTC-3:30')
  expect(displayTime(instant, 345)).toBe('29.11.26 17:02:22 UTC+5:45')
  expect(offsetLabel(0)).toBe('UTC+0')
  expect(validDisplayOffset(-720)).toBe(true)
  expect(validDisplayOffset(840)).toBe(true)
  expect(validDisplayOffset(841)).toBe(false)
  expect(validDisplayOffset(31)).toBe(false)
})
