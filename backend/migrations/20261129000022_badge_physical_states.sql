ALTER TABLE badge_requests DROP CONSTRAINT badge_requests_status_check;
ALTER TABLE badge_requests ADD CONSTRAINT badge_requests_status_check CHECK (status IN
    ('Pending', 'Accepted', 'Printed', 'Sent to desk', 'Awaiting pickup', 'At desk', 'Handed out', 'Rejected', 'Cancelled'));

ALTER TABLE badge_requests DROP CONSTRAINT badge_requests_observed_status_check;
ALTER TABLE badge_requests ADD CONSTRAINT badge_requests_observed_status_check CHECK (observed_status IN
    ('Pending', 'Accepted', 'Printed', 'Sent to desk', 'Awaiting pickup', 'At desk', 'Handed out', 'Rejected', 'Cancelled'));

ALTER TABLE badge_outbox DROP CONSTRAINT badge_outbox_desired_status_check;
ALTER TABLE badge_outbox ADD CONSTRAINT badge_outbox_desired_status_check CHECK (desired_status IN
    ('Pending', 'Accepted', 'Printed', 'Sent to desk', 'Awaiting pickup', 'At desk', 'Handed out', 'Rejected', 'Cancelled'));

ALTER TABLE badge_access_grants DROP CONSTRAINT badge_access_grants_role_check;
ALTER TABLE badge_access_requests DROP CONSTRAINT badge_access_requests_assigned_role_check;
UPDATE badge_access_grants SET role = 'registrar' WHERE role = 'requester';
UPDATE badge_access_requests SET assigned_role = 'registrar' WHERE assigned_role = 'requester';
ALTER TABLE badge_access_grants ADD CONSTRAINT badge_access_grants_role_check CHECK (role IN ('registrar', 'printer'));
ALTER TABLE badge_access_requests ADD CONSTRAINT badge_access_requests_assigned_role_check CHECK (assigned_role IN ('registrar', 'printer'));
