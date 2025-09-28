import { useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { useMutation } from '@tanstack/react-query';
import { useToast } from '../components/ui/use-toast';

export interface ProofResponse {
  transaction: number[];
  metrics: {
    duration_ms: number;
    peak_memory_kb: number;
    proofs_generated: number;
  };
}

export interface ProofRequest {
  transaction: number[];
  networkId: string;
  platformHints: {
    low_memory: boolean;
    background_mode: boolean;
    max_parallel: number | null;
  };
}

export function useProofGeneration() {
  const [proofResult, setProofResult] = useState<ProofResponse | null>(null);
  const [progress, setProgress] = useState(0);
  const [isAnimating, setIsAnimating] = useState(false);
  const { toast } = useToast();

  const loadParamsMutation = useMutation({
    mutationFn: async () => {
      return await invoke("ensure_params_available");
    },
    onSuccess: () => {
      toast({
        title: "Parameters Loaded",
        description: "Proving parameters are ready for use",
      });
    },
    onError: (err) => {
      const errorMessage = err instanceof Error ? err.message : String(err);
      toast({
        variant: "destructive",
        title: "Failed to load parameters",
        description: errorMessage,
      });
    },
  });

  const proofMutation = useMutation({
    mutationFn: async (request: ProofRequest) => {
      setIsAnimating(true);

      const progressInterval = setInterval(() => {
        setProgress(prev => {
          if (prev >= 90) {
            clearInterval(progressInterval);
            return prev;
          }
          return prev + Math.random() * 15;
        });
      }, 500);

      try {
        const result = await invoke<ProofResponse>("prove_transaction", { ...request });
        clearInterval(progressInterval);
        setProgress(100);
        return result;
      } catch (error) {
        clearInterval(progressInterval);
        throw error;
      }
    },
    onSuccess: (data) => {
      setProofResult(data);
      setTimeout(() => {
        setIsAnimating(false);
        setProgress(0);
      }, 1000);
      toast({
        title: "Proof Generated",
        description: `Completed in ${data.metrics.duration_ms}ms`,
      });
    },
    onError: (err) => {
      setIsAnimating(false);
      setProgress(0);
      const errorMessage = err instanceof Error ? err.message : String(err);
      toast({
        variant: "destructive",
        title: "Proof Generation Failed",
        description: errorMessage,
      });
    },
  });

  const generateProof = (transaction: Uint8Array, networkId: string) => {
    const request: ProofRequest = {
      transaction: Array.from(transaction),
      networkId,
      platformHints: {
        low_memory: false,
        background_mode: false,
        max_parallel: null,
      },
    };
    proofMutation.mutate(request);
  };

  return {
    proofResult,
    progress,
    isAnimating,
    loadParams: loadParamsMutation.mutate,
    generateProof,
    isLoadingParams: loadParamsMutation.isPending,
    isGeneratingProof: proofMutation.isPending,
  };
}