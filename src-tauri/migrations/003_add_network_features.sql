-- Add additional columns for future network features
ALTER TABLE networks ADD COLUMN explorer_url TEXT;
ALTER TABLE networks ADD COLUMN native_currency_symbol TEXT DEFAULT 'MID';
ALTER TABLE networks ADD COLUMN native_currency_decimals INTEGER DEFAULT 18;
ALTER TABLE networks ADD COLUMN block_time_seconds INTEGER DEFAULT 12;

-- Add trigger to update updated_at on row changes
CREATE TRIGGER IF NOT EXISTS update_networks_updated_at
AFTER UPDATE ON networks
FOR EACH ROW
BEGIN
    UPDATE networks SET updated_at = CURRENT_TIMESTAMP WHERE id = NEW.id;
END;