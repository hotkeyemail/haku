CREATE FUNCTION public.void_moved_domain_activations() RETURNS trigger
LANGUAGE plpgsql SET search_path = pg_catalog, pg_temp AS $$
BEGIN
    DELETE FROM public.sending_activations WHERE domain = OLD.name;
    RETURN NULL;
END;
$$;
--> statement-breakpoint
CREATE TRIGGER void_moved_domain_activations
AFTER UPDATE OF instance_id ON public.domains
FOR EACH ROW WHEN (OLD.instance_id IS DISTINCT FROM NEW.instance_id)
EXECUTE FUNCTION public.void_moved_domain_activations();
--> statement-breakpoint
DELETE FROM public.sending_activations AS activation
WHERE NOT EXISTS (
    SELECT 1 FROM public.domains AS domain
    WHERE domain.name = activation.domain AND domain.instance_id = activation.instance_id
);
