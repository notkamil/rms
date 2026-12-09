export const BADGE_STATUSES = [
  'Pending', 'Accepted', 'Printed', 'Sent to desk', 'Awaiting pickup',
  'At desk', 'Handed out', 'Rejected', 'Cancelled',
] as const

export type BadgeRequest = {
  id: string
  category: { id: string; name: string; color_hex: string }
  number: string | null
  name: string | null
  surname: string | null
  univ: string | null
  team: string | null
  source: string
  created_by_name: string | null
  contest_name: string | null
  status: string
  intended_status: string
  version: number
  cancellation_queued: boolean
  delivery: string
  delivery_reason: string | null
  created_at: string
  last_updated_at: string
  by_whom: string
}

export type BadgeCursor = { before_ms: number; before_id: string }

export function badgeDelivery(request: BadgeRequest): string {
  if (request.delivery === 'delivered') return 'In Sheets'
  if (request.delivery === 'blocked') return request.delivery_reason === 'sheet_status_changed'
    ? 'Status changed in Sheets · needs attention' : 'Sheets delivery blocked'
  return 'At server · on way to Sheets'
}
