-- i18n: account (panel/emails) and site (portal, emails, widget) language.
ALTER TABLE accounts ADD COLUMN locale TEXT NOT NULL DEFAULT 'id' CHECK (locale IN ('id','en'));
ALTER TABLE sites ADD COLUMN locale TEXT NOT NULL DEFAULT 'id' CHECK (locale IN ('id','en'));

-- Own SMTP per site: URL encrypted with the `aes` subkey, optional From header.
ALTER TABLE sites ADD COLUMN smtp_url_enc TEXT;
ALTER TABLE sites ADD COLUMN mail_from TEXT;

-- Emails sent through a site's own SMTP are not counted against the plan quota or the daily cap.
ALTER TABLE jobs ADD COLUMN via_own_smtp INTEGER NOT NULL DEFAULT 0;
