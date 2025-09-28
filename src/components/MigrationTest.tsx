import { useEffect, useState } from 'react';
import Database from '@tauri-apps/plugin-sql';
import { Card, CardContent, CardHeader, CardTitle } from './ui/card';
import { CheckCircle, XCircle, Info } from 'lucide-react';

export function MigrationTest() {
  const [testResults, setTestResults] = useState<{
    status: 'loading' | 'success' | 'error';
    message: string;
    details?: any;
  }>({ status: 'loading', message: 'Running migration tests...' });

  useEffect(() => {
    async function testMigrations() {
      try {
        // Load the database (migrations should run automatically)
        const db = await Database.load('sqlite:midnight-prover.db');

        // Check if networks table exists
        const networks = await db.select('SELECT * FROM networks');

        // Check table structure
        const tableInfo = await db.select("PRAGMA table_info(networks)");
        const columnNames = tableInfo.map((col: any) => col.name);

        // Check for migration tracking table
        const tables = await db.select("SELECT name FROM sqlite_master WHERE type='table'");
        const tableNames = tables.map((t: any) => t.name);

        const migrationTable = tableNames.find((name: string) =>
          name.includes('migration') ||
          name.includes('_tauri') ||
          name.includes('__diesel')
        );

        let migrations = [];
        if (migrationTable) {
          migrations = await db.select(`SELECT * FROM ${migrationTable}`);
        }

        setTestResults({
          status: 'success',
          message: 'Migrations completed successfully!',
          details: {
            networksCount: networks.length,
            columns: columnNames,
            tables: tableNames,
            migrations: migrations
          }
        });
      } catch (error: any) {
        setTestResults({
          status: 'error',
          message: `Migration test failed: ${error.message}`,
          details: error
        });
      }
    }

    testMigrations();
  }, []);

  return (
    <Card className="w-full max-w-2xl mx-auto">
      <CardHeader>
        <CardTitle className="flex items-center gap-2">
          {testResults.status === 'loading' && <Info className="h-5 w-5 animate-pulse" />}
          {testResults.status === 'success' && <CheckCircle className="h-5 w-5 text-green-500" />}
          {testResults.status === 'error' && <XCircle className="h-5 w-5 text-red-500" />}
          Migration Test Results
        </CardTitle>
      </CardHeader>
      <CardContent>
        <p className={`mb-4 ${
          testResults.status === 'success' ? 'text-green-600' :
          testResults.status === 'error' ? 'text-red-600' :
          ''
        }`}>
          {testResults.message}
        </p>

        {testResults.details && (
          <div className="space-y-4">
            {testResults.details.networksCount !== undefined && (
              <div>
                <h3 className="font-semibold mb-2">Networks Table</h3>
                <p>Found {testResults.details.networksCount} networks</p>
              </div>
            )}

            {testResults.details.columns && (
              <div>
                <h3 className="font-semibold mb-2">Table Columns</h3>
                <div className="flex flex-wrap gap-2">
                  {testResults.details.columns.map((col: string) => (
                    <span key={col} className="px-2 py-1 bg-gray-100 rounded text-sm">
                      {col}
                    </span>
                  ))}
                </div>
              </div>
            )}

            {testResults.details.migrations && testResults.details.migrations.length > 0 && (
              <div>
                <h3 className="font-semibold mb-2">Applied Migrations</h3>
                <pre className="bg-gray-100 p-3 rounded overflow-x-auto text-xs">
                  {JSON.stringify(testResults.details.migrations, null, 2)}
                </pre>
              </div>
            )}
          </div>
        )}
      </CardContent>
    </Card>
  );
}