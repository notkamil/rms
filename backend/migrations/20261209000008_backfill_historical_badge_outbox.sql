-- Historical rows imported after the original tracking migration also need a
-- confirmed baseline before an admin or phone can change their Status.
UPDATE badge_requests
SET observed_status = status,
    observed_at = COALESCE(observed_at, created_at)
WHERE historical AND observed_status IS NULL;

INSERT INTO badge_outbox (
    id, badge_request_id, state, desired_status, desired_version,
    delivered_version, last_delivered_status, last_delivered_at
)
SELECT gen_random_uuid(), r.id, 'delivered', r.status, r.version,
       r.version, r.status, COALESCE(r.observed_at, r.created_at)
FROM badge_requests r
LEFT JOIN badge_outbox o ON o.badge_request_id = r.id
WHERE r.historical AND o.id IS NULL;
