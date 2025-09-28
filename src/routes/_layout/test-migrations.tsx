import { createFileRoute } from '@tanstack/react-router';
import { MigrationTest } from '@/components/MigrationTest';

export const Route = createFileRoute('/_layout/test-migrations')({
  component: TestMigrationsPage,
});

function TestMigrationsPage() {
  return (
    <div className="container mx-auto p-6">
      <h1 className="text-2xl font-bold mb-6">Database Migration Test</h1>
      <MigrationTest />
    </div>
  );
}