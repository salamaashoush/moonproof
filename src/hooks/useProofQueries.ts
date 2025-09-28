import { useMutation, useQuery } from '@tanstack/react-query';
import { invoke } from '@tauri-apps/api/core';
import { useToast } from '../components/ui/use-toast';
import { useAddTransaction, useUpdateTransaction } from './useTransactionQueries';
import { Transaction } from '../services/database';

export interface ProofMetrics {
  duration_ms: number;
  peak_memory_kb: number;
  proofs_generated: number;
}

export interface ProofResult {
  transaction: Uint8Array;
  proof: string;
  metrics: ProofMetrics;
}

export interface PlatformInfo {
  cpu_cores: number;
  cpu_physical: number;
  platform: string;
  arch: string;
}

// Query keys
export const proofKeys = {
  all: ['proofs'] as const,
  platformInfo: () => [...proofKeys.all, 'platform-info'] as const,
  systemInfo: () => [...proofKeys.all, 'system-info'] as const,
};

// Query for platform info
export function usePlatformInfo() {
  return useQuery({
    queryKey: proofKeys.platformInfo(),
    queryFn: async () => {
      const info = await invoke<string>('get_platform_info');
      return info;
    },
    staleTime: Infinity, // Platform info never changes
    gcTime: Infinity,
  });
}

// Query for system info
export function useSystemInfo() {
  return useQuery({
    queryKey: proofKeys.systemInfo(),
    queryFn: async () => {
      const info = await invoke<PlatformInfo>('get_system_info');
      return info;
    },
    staleTime: Infinity, // System info never changes
    gcTime: Infinity,
  });
}

// Mutation to load proving parameters
export function useLoadParams() {
  const { toast } = useToast();

  return useMutation({
    mutationFn: async () => {
      await invoke('ensure_params');
      return true;
    },
    onSuccess: () => {
      toast({
        title: 'Parameters Loaded',
        description: 'Proving parameters loaded successfully',
      });
    },
    onError: (error) => {
      toast({
        variant: 'destructive',
        title: 'Failed to load parameters',
        description: error instanceof Error ? error.message : String(error),
      });
    },
  });
}

// Mutation to generate proof with transaction tracking
export function useGenerateProof() {
  const { toast } = useToast();
  const addTransactionMutation = useAddTransaction();
  const updateTransactionMutation = useUpdateTransaction();

  return useMutation({
    mutationFn: async ({
      transaction,
      networkId,
      networkName
    }: {
      transaction: Uint8Array;
      networkId: string;
      networkName: string;
    }) => {
      // Generate a transaction hash (simple hash for demo)
      const hashArray = Array.from(transaction.slice(0, 8));
      const transactionHash = hashArray.map(b => b.toString(16).padStart(2, '0')).join('');

      // Create initial transaction record
      const transactionRecord: Omit<Transaction, 'id' | 'created_at' | 'updated_at'> = {
        transaction_hash: transactionHash,
        network_id: parseInt(networkId) || 1,
        network_name: networkName,
        transaction_data: transaction,
        status: 'proving',
      };

      // Save transaction as "proving"
      const transactionId = await addTransactionMutation.mutateAsync(transactionRecord);

      try {
        // Generate the proof
        const startTime = Date.now();
        const result = await invoke<ProofResult>('prove_transaction', {
          transaction: Array.from(transaction),
          networkId,
          platformHints: {
            lowMemory: false,
            backgroundMode: false,
            maxParallel: null,
          },
        });
        const endTime = Date.now();
        const duration = endTime - startTime;

        // Update transaction with successful result
        // Convert hex string to Uint8Array
        const proofBytes = new Uint8Array(
          result.proof.match(/.{1,2}/g)?.map(byte => parseInt(byte, 16)) || []
        );

        await updateTransactionMutation.mutateAsync({
          id: transactionId,
          updates: {
            status: 'completed',
            proof_data: proofBytes,
            duration_ms: duration,
          },
        });

        return { ...result, transactionId };
      } catch (error) {
        // Update transaction with error
        await updateTransactionMutation.mutateAsync({
          id: transactionId,
          updates: {
            status: 'failed',
            error_message: error instanceof Error ? error.message : String(error),
          },
        });
        throw error;
      }
    },
    onSuccess: (data) => {
      toast({
        title: 'Proof Generated',
        description: `Proof generated successfully in ${data.metrics.duration_ms}ms`,
      });
    },
    onError: (error) => {
      const errorMessage = error instanceof Error ? error.message : String(error);
      toast({
        variant: 'destructive',
        title: 'Failed to generate proof',
        description: errorMessage,
      });
    },
  });
}

// Mutation to generate incremental proof
export function useGenerateIncrementalProof() {
  const { toast } = useToast();

  return useMutation({
    mutationFn: async ({ transaction, networkId }: { transaction: Uint8Array; networkId: string }) => {
      const result = await invoke<ProofResult>('prove_incremental', {
        transaction: Array.from(transaction),
        networkId,
      });
      return result;
    },
    onSuccess: (data) => {
      toast({
        title: 'Incremental Proof Generated',
        description: `Proof generated successfully in ${data.metrics.duration_ms}ms`,
      });
    },
    onError: (error) => {
      const errorMessage = error instanceof Error ? error.message : String(error);
      toast({
        variant: 'destructive',
        title: 'Failed to generate incremental proof',
        description: errorMessage,
      });
    },
  });
}

// Mutation to check proof validity
export function useCheckProof() {
  const { toast } = useToast();

  return useMutation({
    mutationFn: async (proofBytes: Uint8Array) => {
      const result = await invoke<(number | null)[]>('check_proof', {
        proofBytes: Array.from(proofBytes),
      });
      return result;
    },
    onSuccess: () => {
      toast({
        title: 'Proof Valid',
        description: 'The proof is valid',
      });
    },
    onError: (error) => {
      const errorMessage = error instanceof Error ? error.message : String(error);
      toast({
        variant: 'destructive',
        title: 'Invalid Proof',
        description: errorMessage,
      });
    },
  });
}