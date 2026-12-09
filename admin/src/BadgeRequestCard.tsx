import { displayTime } from './displayTime'
import { badgeDelivery, type BadgeRequest } from './badgeTypes'
import { BadgeDeliveryIcon, BadgeStatusIcon } from './BadgeIcons'

export function BadgeRequestCard({ request, displayOffsetMinutes, href }: {
  request: BadgeRequest; displayOffsetMinutes: number; href?: string
}) {
  const name = [request.name, request.surname].filter(Boolean).join(' ')
  const body = <>
    <strong className="badge-card-category">{request.category.name}</strong>
    <span className="badge-card-name">{request.number ? `${request.number} · ` : ''}{name || 'Name not set'}</span>
    <span className="badge-card-status"><BadgeStatusIcon status={request.status} />{request.status}</span>
    <span className={`badge-card-delivery ${request.delivery === 'blocked' ? 'error' : ''}`}><BadgeDeliveryIcon delivery={request.delivery} />{badgeDelivery(request)}</span>
    {request.cancellation_queued && <span>Cancellation queued</span>}
    <small>Created: {displayTime(Date.parse(request.created_at), displayOffsetMinutes)}</small>
  </>
  const style = { '--badge-category-color': request.category.color_hex } as React.CSSProperties
  return href
    ? <a className="badge-request-card" style={style} href={href}>{body}</a>
    : <div className="badge-request-card" style={style}>{body}</div>
}
