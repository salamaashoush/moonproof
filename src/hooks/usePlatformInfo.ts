import { invoke } from '@tauri-apps/api/core';
import { useQuery } from '@tanstack/react-query';

export function usePlatformInfo() {
  const { data: platformInfo, isLoading, refetch } = useQuery({
    queryKey: ['platformInfo'],
    queryFn: async () => {
      const info = await invoke<string>("get_platform_info");
      return info;
    },
    staleTime: 5 * 60 * 1000, // 5 minutes
  });

  return {
    platformInfo,
    isLoading,
    refetch,
  };
}