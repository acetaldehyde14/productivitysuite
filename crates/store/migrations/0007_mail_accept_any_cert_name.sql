-- Per account: accept a valid certificate made out to a different server
-- name. Shared hosts often serve mail.<customer domain> with a certificate
-- for their own server. Off unless the user turns it on.
ALTER TABLE mail_accounts ADD COLUMN accept_any_cert_name INTEGER NOT NULL DEFAULT 0;
