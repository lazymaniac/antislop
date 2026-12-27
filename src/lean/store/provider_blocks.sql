CREATE TABLE IF NOT EXISTS provider_blocks(
    signature TEXT PRIMARY KEY,
    cause TEXT NOT NULL,
    reason TEXT NOT NULL,
    blocked_ms INTEGER NOT NULL,
    expires_ms INTEGER NOT NULL);
