-- Create networks table
CREATE TABLE IF NOT EXISTS networks (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    rpc_url TEXT NOT NULL,
    chain_id TEXT NOT NULL,
    is_default BOOLEAN DEFAULT 0,
    created_at DATETIME DEFAULT CURRENT_TIMESTAMP,
    updated_at DATETIME DEFAULT CURRENT_TIMESTAMP
);

-- Create index for faster default network queries
CREATE INDEX IF NOT EXISTS idx_networks_default ON networks(is_default);

-- Create index for chain_id lookups
CREATE INDEX IF NOT EXISTS idx_networks_chain_id ON networks(chain_id);