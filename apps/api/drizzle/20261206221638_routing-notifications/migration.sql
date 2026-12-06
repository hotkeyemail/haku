CREATE FUNCTION notify_haku_routing_change() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    PERFORM pg_notify('haku_routing_changed', '');
    RETURN NULL;
END;
$$;
--> statement-breakpoint
CREATE TRIGGER notify_haku_routing_change
AFTER INSERT OR UPDATE OR DELETE ON domains
FOR EACH ROW EXECUTE FUNCTION notify_haku_routing_change();
