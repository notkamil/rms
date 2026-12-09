ALTER TABLE badge_status_actions DROP CONSTRAINT badge_status_actions_action_check;
ALTER TABLE badge_status_actions ADD CONSTRAINT badge_status_actions_action_check CHECK (action IN
    ('accept', 'reject', 'cancel', 'print_confirm', 'send_to_desk', 'await_pickup', 'at_desk', 'hand_out'));
