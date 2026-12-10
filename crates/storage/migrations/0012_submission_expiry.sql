CREATE INDEX submissions_delivery_ended_at ON submissions (delivery_ended_at)
    WHERE delivery_ended_at IS NOT NULL;
