-- Phase 2 round 4: the kill switch (`ca stop-all`). A database VM stopped by it has
-- service_instances.status 'stopped'; the shared storage VM has this flag. Reconcile leaves both
-- alone, and the next deploy that needs them clears the mark.
ALTER TABLE storage_nodes ADD COLUMN stopped boolean NOT NULL DEFAULT false;
