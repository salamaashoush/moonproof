import Database from '@tauri-apps/plugin-sql';

export interface Network {
  id?: number;
  name: string;
  rpc_url: string;
  chain_id: string;
  is_default: boolean;
  // Optional fields from migration 003
  explorer_url?: string;
  native_currency_symbol?: string;
  native_currency_decimals?: number;
  block_time_seconds?: number;
  created_at?: string;
  updated_at?: string;
}

export interface Transaction {
  id?: number;
  transaction_hash: string;
  network_id: number;
  network_name: string;
  transaction_data: Uint8Array;
  proof_data?: Uint8Array;
  status: 'pending' | 'proving' | 'completed' | 'failed';
  duration_ms?: number;
  error_message?: string;
  created_at?: string;
  updated_at?: string;
}

class DatabaseService {
  private db: Database | null = null;
  private static readonly DB_NAME = 'sqlite:midnight-prover.db';

  async init(): Promise<void> {
    try {
      // Load the SQLite database with migrations
      // The plugin will automatically run migrations from src-tauri/migrations/
      this.db = await Database.load(DatabaseService.DB_NAME);

      // The migrations will handle:
      // 1. Creating the networks table with indexes
      // 2. Inserting default networks if needed
      // 3. Adding additional features columns
      // All handled automatically by the SQL plugin

      console.log('Database initialized with migrations');
    } catch (error) {
      console.error('Failed to initialize database:', error);
      throw error;
    }
  }

  async getAllNetworks(): Promise<Network[]> {
    if (!this.db) {
      await this.init();
    }

    const result = await this.db!.select<any[]>('SELECT * FROM networks ORDER BY id');
    return (result || []).map(network => ({
      ...network,
      is_default: Boolean(network.is_default)
    }));
  }

  async addNetwork(network: Omit<Network, 'id'>): Promise<void> {
    if (!this.db) {
      await this.init();
    }

    await this.db!.execute(
      `INSERT INTO networks (name, rpc_url, chain_id, is_default)
       VALUES ($1, $2, $3, $4)`,
      [network.name, network.rpc_url, network.chain_id, network.is_default ? 1 : 0]
    );
  }

  async updateNetwork(id: number, network: Omit<Network, 'id'>): Promise<void> {
    if (!this.db) {
      await this.init();
    }

    await this.db!.execute(
      `UPDATE networks
       SET name = $1, rpc_url = $2, chain_id = $3, is_default = $4
       WHERE id = $5`,
      [network.name, network.rpc_url, network.chain_id, network.is_default ? 1 : 0, id]
    );
  }

  async deleteNetwork(id: number): Promise<void> {
    if (!this.db) {
      await this.init();
    }

    await this.db!.execute('DELETE FROM networks WHERE id = $1', [id]);
  }

  async setDefaultNetwork(id: number): Promise<void> {
    if (!this.db) {
      await this.init();
    }

    // First, set all networks to not default
    await this.db!.execute('UPDATE networks SET is_default = 0');

    // Then set the selected network as default
    await this.db!.execute('UPDATE networks SET is_default = 1 WHERE id = $1', [id]);
  }

  async getDefaultNetwork(): Promise<Network | null> {
    if (!this.db) {
      await this.init();
    }

    const result = await this.db!.select<any[]>('SELECT * FROM networks WHERE is_default = 1 LIMIT 1');
    if (result && result.length > 0) {
      return {
        ...result[0],
        is_default: Boolean(result[0].is_default)
      };
    }
    return null;
  }

  // Transaction methods
  async getAllTransactions(limit?: number, offset?: number): Promise<Transaction[]> {
    if (!this.db) {
      await this.init();
    }

    const limitClause = limit ? `LIMIT ${limit}` : '';
    const offsetClause = offset ? `OFFSET ${offset}` : '';

    const result = await this.db!.select<any[]>(
      `SELECT * FROM transactions ORDER BY created_at DESC ${limitClause} ${offsetClause}`
    );

    return (result || []).map(tx => ({
      ...tx,
      transaction_data: new Uint8Array(tx.transaction_data),
      proof_data: tx.proof_data ? new Uint8Array(tx.proof_data) : undefined,
    }));
  }

  async getTransactionById(id: number): Promise<Transaction | null> {
    if (!this.db) {
      await this.init();
    }

    const result = await this.db!.select<any[]>('SELECT * FROM transactions WHERE id = $1', [id]);
    if (result && result.length > 0) {
      const tx = result[0];
      return {
        ...tx,
        transaction_data: new Uint8Array(tx.transaction_data),
        proof_data: tx.proof_data ? new Uint8Array(tx.proof_data) : undefined,
      };
    }
    return null;
  }

  async addTransaction(transaction: Omit<Transaction, 'id' | 'created_at' | 'updated_at'>): Promise<number> {
    if (!this.db) {
      await this.init();
    }

    const result = await this.db!.execute(
      `INSERT INTO transactions (transaction_hash, network_id, network_name, transaction_data, proof_data, status, duration_ms, error_message)
       VALUES ($1, $2, $3, $4, $5, $6, $7, $8)`,
      [
        transaction.transaction_hash,
        transaction.network_id,
        transaction.network_name,
        Array.from(transaction.transaction_data),
        transaction.proof_data ? Array.from(transaction.proof_data) : null,
        transaction.status,
        transaction.duration_ms || null,
        transaction.error_message || null,
      ]
    );

    return result.lastInsertId;
  }

  async updateTransaction(id: number, updates: Partial<Pick<Transaction, 'status' | 'proof_data' | 'duration_ms' | 'error_message'>>): Promise<void> {
    if (!this.db) {
      await this.init();
    }

    const setParts: string[] = [];
    const values: any[] = [];
    let paramIndex = 1;

    if (updates.status !== undefined) {
      setParts.push(`status = $${paramIndex++}`);
      values.push(updates.status);
    }

    if (updates.proof_data !== undefined) {
      setParts.push(`proof_data = $${paramIndex++}`);
      values.push(updates.proof_data ? Array.from(updates.proof_data) : null);
    }

    if (updates.duration_ms !== undefined) {
      setParts.push(`duration_ms = $${paramIndex++}`);
      values.push(updates.duration_ms);
    }

    if (updates.error_message !== undefined) {
      setParts.push(`error_message = $${paramIndex++}`);
      values.push(updates.error_message);
    }

    setParts.push(`updated_at = $${paramIndex++}`);
    values.push(new Date().toISOString());

    if (setParts.length === 1) return; // Only updated_at, no real changes

    values.push(id);

    await this.db!.execute(
      `UPDATE transactions SET ${setParts.join(', ')} WHERE id = $${paramIndex}`,
      values
    );
  }

  async deleteTransaction(id: number): Promise<void> {
    if (!this.db) {
      await this.init();
    }

    await this.db!.execute('DELETE FROM transactions WHERE id = $1', [id]);
  }

  async getTransactionsByStatus(status: Transaction['status']): Promise<Transaction[]> {
    if (!this.db) {
      await this.init();
    }

    const result = await this.db!.select<any[]>(
      'SELECT * FROM transactions WHERE status = $1 ORDER BY created_at DESC',
      [status]
    );

    return (result || []).map(tx => ({
      ...tx,
      transaction_data: new Uint8Array(tx.transaction_data),
      proof_data: tx.proof_data ? new Uint8Array(tx.proof_data) : undefined,
    }));
  }
}

export const databaseService = new DatabaseService();