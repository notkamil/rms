ALTER TABLE badge_status_actions DROP CONSTRAINT badge_status_actions_action_check;
ALTER TABLE badge_status_actions ADD CONSTRAINT badge_status_actions_action_check CHECK (action IN
    ('accept', 'reject', 'cancel', 'print_confirm', 'send_to_desk', 'await_pickup', 'at_desk', 'hand_out',
     'set_status_pending', 'set_status_accepted', 'set_status_printed', 'set_status_sent_to_desk',
     'set_status_awaiting_pickup', 'set_status_at_desk', 'set_status_handed_out',
     'set_status_rejected', 'set_status_cancelled'));
