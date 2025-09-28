import { createFileRoute } from '@tanstack/react-router';
import { TransactionsView } from '@/components/views/TransactionsView';

export const Route = createFileRoute('/_layout/transactions')({
  component: TransactionsPage,
});

function TransactionsPage() {
  return <TransactionsView />;
}