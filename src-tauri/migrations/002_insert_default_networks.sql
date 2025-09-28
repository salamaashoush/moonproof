-- Insert default networks only if the table is empty
INSERT INTO networks (name, rpc_url, chain_id, is_default)
SELECT 'Mainnet', 'https://rpc.midnight.network', '1', 0
WHERE NOT EXISTS (SELECT 1 FROM networks);

INSERT INTO networks (name, rpc_url, chain_id, is_default)
SELECT 'Testnet', 'https://testnet.rpc.midnight.network', '2', 1
WHERE NOT EXISTS (SELECT 1 FROM networks WHERE id != (SELECT id FROM networks ORDER BY id LIMIT 1));