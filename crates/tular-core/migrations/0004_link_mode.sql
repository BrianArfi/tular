-- Referral links on the site's own domain.
-- auto: own domain once the widget has been seen on the landing page; direct: always; tular: always /r/.
ALTER TABLE programs ADD COLUMN link_mode TEXT NOT NULL DEFAULT 'auto' CHECK (link_mode IN ('auto','direct','tular'));
-- Landing page (no query) where the widget last reported itself.
ALTER TABLE programs ADD COLUMN widget_page TEXT;
