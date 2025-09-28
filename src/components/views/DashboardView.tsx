import { Cpu, RefreshCw, Code2 } from 'lucide-react';
import { Button } from '../ui/button';
import { Skeleton } from '../ui/skeleton';
import { usePlatformInfo } from '../../hooks/usePlatformInfo';

export function DashboardView() {
  const { platformInfo, isLoading, refetch } = usePlatformInfo();

  return (
    <div className="h-full p-4 md:p-6 space-y-6">
      {/* Header */}
      <div>
        <h2 className="text-2xl font-bold">System Dashboard</h2>
        <p className="text-muted-foreground mt-1">Platform information and system status</p>
      </div>

      {/* Platform Info */}
      <div className="space-y-4">
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-2">
            <Cpu className="h-5 w-5 text-primary" />
            <h3 className="font-semibold">System Information</h3>
          </div>
          <Button
            variant="ghost"
            size="sm"
            onClick={() => refetch()}
            disabled={isLoading}
          >
            <RefreshCw className={cn("h-4 w-4", isLoading && "animate-spin")} />
          </Button>
        </div>

        {isLoading ? (
          <div className="space-y-3">
            <Skeleton className="h-4 w-full" />
            <Skeleton className="h-4 w-3/4" />
            <Skeleton className="h-4 w-1/2" />
          </div>
        ) : (
          <div className="bg-card border rounded-lg p-4">
            <div className="flex items-start gap-2">
              <Code2 className="h-4 w-4 mt-1 text-muted-foreground" />
              <pre className="text-sm font-mono text-muted-foreground whitespace-pre-wrap">
                {platformInfo || "No platform information available"}
              </pre>
            </div>
          </div>
        )}

        {/* System Status */}
        <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-4">
          <StatusCard
            title="Cache Status"
            value="Enabled"
            status="success"
            description="Key caching active"
          />
          <StatusCard
            title="Processing Mode"
            value="Multi-threaded"
            status="success"
            description="Parallel processing enabled"
          />
          <StatusCard
            title="Connection"
            value="Local"
            status="info"
            description="Running locally"
          />
        </div>
      </div>
    </div>
  );
}

interface StatusCardProps {
  title: string;
  value: string;
  status: 'success' | 'warning' | 'error' | 'info';
  description?: string;
}

function StatusCard({ title, value, status, description }: StatusCardProps) {
  const statusColors = {
    success: 'bg-green-500',
    warning: 'bg-yellow-500',
    error: 'bg-red-500',
    info: 'bg-blue-500',
  };

  return (
    <div className="bg-card border rounded-lg p-4">
      <div className="flex items-start justify-between mb-2">
        <span className="text-sm font-medium text-muted-foreground">{title}</span>
        <div className={cn("h-2 w-2 rounded-full", statusColors[status])} />
      </div>
      <p className="text-lg font-semibold">{value}</p>
      {description && (
        <p className="text-xs text-muted-foreground mt-1">{description}</p>
      )}
    </div>
  );
}

import { cn } from '../../lib/utils';