import { useQuery, useMutation, useQueryClient } from '@tanstack/react-query';
import { databaseService, Network } from '../services/database';
import { useToast } from '../components/ui/use-toast';

// Query keys following TanStack Query best practices
export const networkKeys = {
  all: ['networks'] as const,
  lists: () => [...networkKeys.all, 'list'] as const,
  list: () => [...networkKeys.lists()] as const,
  details: () => [...networkKeys.all, 'detail'] as const,
  detail: (id: number) => [...networkKeys.details(), id] as const,
  default: () => [...networkKeys.all, 'default'] as const,
};

// Query to fetch all networks
export function useNetworks() {
  return useQuery({
    queryKey: networkKeys.list(),
    queryFn: () => databaseService.getAllNetworks(),
    staleTime: 1000 * 60 * 5, // Consider data fresh for 5 minutes
    gcTime: 1000 * 60 * 10, // Keep in cache for 10 minutes (formerly cacheTime)
    retry: 2,
    retryDelay: (attemptIndex) => Math.min(1000 * 2 ** attemptIndex, 30000),
  });
}

// Query to fetch default network
export function useDefaultNetwork() {
  return useQuery({
    queryKey: networkKeys.default(),
    queryFn: () => databaseService.getDefaultNetwork(),
    staleTime: 1000 * 60 * 5,
    gcTime: 1000 * 60 * 10,
  });
}

// Mutation to add a network
export function useAddNetwork() {
  const queryClient = useQueryClient();
  const { toast } = useToast();

  return useMutation({
    mutationFn: (network: Omit<Network, 'id'>) =>
      databaseService.addNetwork(network),
    onSuccess: (_, variables) => {
      // Invalidate and refetch networks list
      queryClient.invalidateQueries({ queryKey: networkKeys.lists() });

      // If the new network is default, invalidate default query
      if (variables.is_default) {
        queryClient.invalidateQueries({ queryKey: networkKeys.default() });
      }

      toast({
        title: 'Network Added',
        description: `${variables.name} has been added successfully`,
      });
    },
    onError: (error) => {
      toast({
        variant: 'destructive',
        title: 'Failed to add network',
        description: error instanceof Error ? error.message : String(error),
      });
    },
  });
}

// Mutation to update a network
export function useUpdateNetwork() {
  const queryClient = useQueryClient();
  const { toast } = useToast();

  return useMutation({
    mutationFn: ({ id, network }: { id: number; network: Omit<Network, 'id'> }) =>
      databaseService.updateNetwork(id, network),
    onMutate: async ({ id, network }) => {
      // Cancel any outgoing refetches
      await queryClient.cancelQueries({ queryKey: networkKeys.lists() });

      // Snapshot the previous value
      const previousNetworks = queryClient.getQueryData(networkKeys.list());

      // Optimistically update the cache
      queryClient.setQueryData(networkKeys.list(), (old: Network[] | undefined) => {
        if (!old) return old;
        return old.map((n) =>
          n.id === id ? { ...n, ...network } : n
        );
      });

      // Return a context object with the snapshotted value
      return { previousNetworks };
    },
    onSuccess: (_, variables) => {
      // Invalidate to ensure we have the latest data from the server
      queryClient.invalidateQueries({ queryKey: networkKeys.lists() });

      // If the updated network affects default status, invalidate default query
      if (variables.network.is_default) {
        queryClient.invalidateQueries({ queryKey: networkKeys.default() });
      }

      toast({
        title: 'Network Updated',
        description: `${variables.network.name} has been updated successfully`,
      });
    },
    onError: (error, _, context) => {
      // If the mutation fails, use the context returned from onMutate to roll back
      if (context?.previousNetworks) {
        queryClient.setQueryData(networkKeys.list(), context.previousNetworks);
      }

      toast({
        variant: 'destructive',
        title: 'Failed to update network',
        description: error instanceof Error ? error.message : String(error),
      });
    },
    onSettled: () => {
      // Always refetch after error or success
      queryClient.invalidateQueries({ queryKey: networkKeys.lists() });
    },
  });
}

// Mutation to delete a network
export function useDeleteNetwork() {
  const queryClient = useQueryClient();
  const { toast } = useToast();

  return useMutation({
    mutationFn: (id: number) => databaseService.deleteNetwork(id),
    onMutate: async (deletedId) => {
      // Cancel any outgoing refetches
      await queryClient.cancelQueries({ queryKey: networkKeys.lists() });

      // Snapshot the previous value
      const previousNetworks = queryClient.getQueryData(networkKeys.list());

      // Optimistically update the cache
      queryClient.setQueryData(networkKeys.list(), (old: Network[] | undefined) => {
        if (!old) return old;
        return old.filter((n) => n.id !== deletedId);
      });

      // Return a context object with the snapshotted value
      return { previousNetworks };
    },
    onSuccess: () => {
      toast({
        title: 'Network Deleted',
        description: 'The network has been deleted',
      });
    },
    onError: (error, _, context) => {
      // If the mutation fails, use the context returned from onMutate to roll back
      if (context?.previousNetworks) {
        queryClient.setQueryData(networkKeys.list(), context.previousNetworks);
      }

      toast({
        variant: 'destructive',
        title: 'Failed to delete network',
        description: error instanceof Error ? error.message : String(error),
      });
    },
    onSettled: () => {
      // Always refetch after error or success
      queryClient.invalidateQueries({ queryKey: networkKeys.lists() });
      queryClient.invalidateQueries({ queryKey: networkKeys.default() });
    },
  });
}

// Mutation to set default network
export function useSetDefaultNetwork() {
  const queryClient = useQueryClient();
  const { toast } = useToast();

  return useMutation({
    mutationFn: (id: number) => databaseService.setDefaultNetwork(id),
    onMutate: async (newDefaultId) => {
      // Cancel any outgoing refetches
      await queryClient.cancelQueries({ queryKey: networkKeys.lists() });

      // Snapshot the previous value
      const previousNetworks = queryClient.getQueryData(networkKeys.list());

      // Optimistically update the cache
      queryClient.setQueryData(networkKeys.list(), (old: Network[] | undefined) => {
        if (!old) return old;
        return old.map((n) => ({
          ...n,
          is_default: n.id === newDefaultId,
        }));
      });

      // Return a context object with the snapshotted value
      return { previousNetworks };
    },
    onSuccess: (_, id) => {
      // Get the network data to show in toast
      const networks = queryClient.getQueryData<Network[]>(networkKeys.list());
      const network = networks?.find(n => n.id === id);

      toast({
        title: 'Default Network Set',
        description: network ? `${network.name} is now the default network` : 'Default network has been updated',
      });

      // Invalidate both lists and default queries
      queryClient.invalidateQueries({ queryKey: networkKeys.lists() });
      queryClient.invalidateQueries({ queryKey: networkKeys.default() });
    },
    onError: (error, _, context) => {
      // If the mutation fails, use the context returned from onMutate to roll back
      if (context?.previousNetworks) {
        queryClient.setQueryData(networkKeys.list(), context.previousNetworks);
      }

      toast({
        variant: 'destructive',
        title: 'Failed to set default network',
        description: error instanceof Error ? error.message : String(error),
      });
    },
    onSettled: () => {
      // Always refetch after error or success
      queryClient.invalidateQueries({ queryKey: networkKeys.lists() });
      queryClient.invalidateQueries({ queryKey: networkKeys.default() });
    },
  });
}