import Database from '@tauri-apps/plugin-sql';

export interface MigrationInfo {
  version: number;
  applied_at?: string;
}

export async function getMigrationStatus(): Promise<{
  current_version: number;
  migrations_applied: MigrationInfo[];
  needs_migration: boolean;
}> {
  try {
    const db = await Database.load('sqlite:midnight-prover.db');

    // Check if migrations table exists
    const migrationsTableExists = await db.select<any[]>(`
      SELECT name FROM sqlite_master
      WHERE type='table' AND name='_migrations'
    `);

    if (!migrationsTableExists || migrationsTableExists.length === 0) {
      return {
        current_version: 0,
        migrations_applied: [],
        needs_migration: true,
      };
    }

    // Get applied migrations
    const migrations = await db.select<MigrationInfo[]>(`
      SELECT version, applied_at FROM _migrations
      ORDER BY version DESC
    `);

    const currentVersion = migrations && migrations.length > 0
      ? migrations[0].version
      : 0;

    // We have 3 migrations defined, so check if we're up to date
    const targetVersion = 3;

    return {
      current_version: currentVersion,
      migrations_applied: migrations || [],
      needs_migration: currentVersion < targetVersion,
    };
  } catch (error) {
    console.error('Failed to get migration status:', error);
    throw error;
  }
}

export async function runPendingMigrations(): Promise<void> {
  // This is handled automatically by the SQL plugin when the database is loaded
  // But we can force a re-initialization if needed
  await Database.load('sqlite:midnight-prover.db');
  console.log('Migrations checked/applied');
}