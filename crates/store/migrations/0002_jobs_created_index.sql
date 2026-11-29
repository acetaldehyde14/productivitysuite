-- The System page lists the newest jobs every few seconds.
CREATE INDEX jobs_created ON jobs (created_at, id);
