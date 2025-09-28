import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { databaseService, Transaction } from '../services/database';
import { useToast } from '../components/ui/use-toast';

// Query keys factory for transactions
export const transactionKeys = {
  all: ['transactions'] as const,
  lists: () => [...transactionKeys.all, 'list'] as const,
  list: (filters?: { limit?: number; offset?: number; status?: Transaction['status'] }) =>
    [...transactionKeys.lists(), filters] as const,
  details: () => [...transactionKeys.all, 'detail'] as const,
  detail: (id: number) => [...transactionKeys.details(), id] as const,
};

// Get all transactions with pagination
export function useTransactions(options?: { limit?: number; offset?: number }) {
  return useQuery({
    queryKey: transactionKeys.list(options),
    queryFn: () => databaseService.getAllTransactions(options?.limit, options?.offset),
    staleTime: 1000 * 60 * 2, // 2 minutes
  });
}

// Get transactions by status
export function useTransactionsByStatus(status: Transaction['status']) {
  return useQuery({
    queryKey: transactionKeys.list({ status }),
    queryFn: () => databaseService.getTransactionsByStatus(status),
    staleTime: 1000 * 60 * 2, // 2 minutes
  });
}

// Get single transaction by ID
export function useTransaction(id: number) {
  return useQuery({
    queryKey: transactionKeys.detail(id),
    queryFn: () => databaseService.getTransactionById(id),
    enabled: !!id,
    staleTime: 1000 * 60 * 5, // 5 minutes
  });
}

// Add new transaction
export function useAddTransaction() {
  const queryClient = useQueryClient();
  const { toast } = useToast();

  return useMutation({
    mutationFn: (transaction: Omit<Transaction, 'id' | 'created_at' | 'updated_at'>) =>
      databaseService.addTransaction(transaction),
    onSuccess: (transactionId, variables) => {
      // Invalidate all transaction lists
      queryClient.invalidateQueries({ queryKey: transactionKeys.lists() });

      toast({
        title: 'Transaction Added',
        description: `Transaction ${variables.transaction_hash.slice(0, 8)}... has been recorded`,
      });
    },
    onError: (error) => {
      toast({
        variant: 'destructive',
        title: 'Error',
        description: `Failed to add transaction: ${error.message}`,
      });
    },
  });
}

// Update transaction
export function useUpdateTransaction() {
  const queryClient = useQueryClient();
  const { toast } = useToast();

  return useMutation({
    mutationFn: ({ id, updates }: {
      id: number;
      updates: Partial<Pick<Transaction, 'status' | 'proof_data' | 'duration_ms' | 'error_message'>>
    }) => databaseService.updateTransaction(id, updates),
    onSuccess: (_, { id, updates }) => {
      // Invalidate affected queries
      queryClient.invalidateQueries({ queryKey: transactionKeys.lists() });
      queryClient.invalidateQueries({ queryKey: transactionKeys.detail(id) });

      if (updates.status === 'completed') {
        toast({
          title: 'Transaction Completed',
          description: 'Proof generation completed successfully',
        });
      } else if (updates.status === 'failed') {
        toast({
          variant: 'destructive',
          title: 'Transaction Failed',
          description: updates.error_message || 'Proof generation failed',
        });
      }
    },
    onError: (error) => {
      toast({
        variant: 'destructive',
        title: 'Error',
        description: `Failed to update transaction: ${error.message}`,
      });
    },
  });
}

// Delete transaction
export function useDeleteTransaction() {
  const queryClient = useQueryClient();
  const { toast } = useToast();

  return useMutation({
    mutationFn: (id: number) => databaseService.deleteTransaction(id),
    onSuccess: (_, id) => {
      // Remove from cache and invalidate lists
      queryClient.removeQueries({ queryKey: transactionKeys.detail(id) });
      queryClient.invalidateQueries({ queryKey: transactionKeys.lists() });

      toast({
        title: 'Transaction Deleted',
        description: 'Transaction has been removed from history',
      });
    },
    onError: (error) => {
      toast({
        variant: 'destructive',
        title: 'Error',
        description: `Failed to delete transaction: ${error.message}`,
      });
    },
  });
}

// Utility hook to get transaction statistics
export function useTransactionStats() {
  const { data: allTransactions } = useTransactions();

  const stats = {
    total: allTransactions?.length || 0,
    completed: allTransactions?.filter(tx => tx.status === 'completed').length || 0,
    failed: allTransactions?.filter(tx => tx.status === 'failed').length || 0,
    pending: allTransactions?.filter(tx => tx.status === 'pending').length || 0,
    proving: allTransactions?.filter(tx => tx.status === 'proving').length || 0,
  };

  return {
    ...stats,
    successRate: stats.total > 0 ? (stats.completed / stats.total) * 100 : 0,
    averageDuration: allTransactions?.filter(tx => tx.duration_ms)
      .reduce((acc, tx) => acc + (tx.duration_ms || 0), 0) /
      (allTransactions?.filter(tx => tx.duration_ms).length || 1) || 0,
  };
}