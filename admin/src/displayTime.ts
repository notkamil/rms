export const INITIAL_DISPLAY_OFFSET_MINUTES = 180

export function validDisplayOffset(minutes: number): boolean {
  return Number.isInteger(minutes) && minutes >= -720 && minutes <= 840 && minutes % 15 === 0
}

export function offsetLabel(minutes: number): string {
  const sign = minutes < 0 ? '-' : '+'
  const absolute = Math.abs(minutes)
  const suffix = absolute % 60 === 0 ? String(absolute / 60) : `${Math.floor(absolute / 60)}:${String(absolute % 60).padStart(2, '0')}`
  return `UTC${sign}${suffix}`
}

export function displayTime(milliseconds: number, configuredOffsetMinutes: number): string {
  if (!validDisplayOffset(configuredOffsetMinutes)) throw new Error('Invalid display offset')
  const local = new Date(milliseconds + configuredOffsetMinutes * 60_000)
  if (Number.isNaN(local.getTime())) throw new Error('Invalid time')
  const pad = (value: number) => String(value).padStart(2, '0')
  return `${pad(local.getUTCDate())}.${pad(local.getUTCMonth() + 1)}.${pad(local.getUTCFullYear() % 100)} ` +
    `${pad(local.getUTCHours())}:${pad(local.getUTCMinutes())}:${pad(local.getUTCSeconds())} ${offsetLabel(configuredOffsetMinutes)}`
}
