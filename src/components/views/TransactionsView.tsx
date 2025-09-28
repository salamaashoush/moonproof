import { useState } from 'react';
import {
  Receipt,
  Clock,
  CheckCircle,
  XCircle,
  Loader2,
  Eye,
  Trash2,
  Calendar,
  Hash,
  Timer,
  Activity,
  AlertCircle,
  Copy
} from 'lucide-react';
import { Button } from '../ui/button';
import { Card, CardContent, CardHeader, CardTitle } from '../ui/card';
import { Badge } from '../ui/badge';
import { Dialog, DialogContent, DialogHeader, DialogTitle, DialogTrigger } from '../ui/dialog';
import { ScrollArea } from '../ui/scroll-area';
import { useToast } from '../ui/use-toast';
import {
  useTransactions,
  useTransactionStats,
  useDeleteTransaction,
  useTransaction,
} from '../../hooks/useTransactionQueries';
import { Transaction } from '../../services/database';

function TransactionStatusBadge({ status }: { status: Transaction['status'] }) {
  const config = {
    pending: {
      icon: Clock,
      variant: 'secondary' as const,
      label: 'Pending'
    },
    proving: {
      icon: Loader2,
      variant: 'default' as const,
      label: 'Proving',
      animate: true
    },
    completed: {
      icon: CheckCircle,
      variant: 'success' as const,
      label: 'Completed'
    },
    failed: {
      icon: XCircle,
      variant: 'destructive' as const,
      label: 'Failed'
    },
  };

  const { icon: Icon, variant, label, animate } = config[status];

  return (
    <Badge variant={variant} className="flex items-center gap-1">
      <Icon className={`h-3 w-3 ${animate ? 'animate-spin' : ''}`} />
      {label}
    </Badge>
  );
}

function TransactionDetailsDialog({ transaction }: { transaction: Transaction }) {
  const { toast } = useToast();

  const copyToClipboard = (text: string, label: string) => {
    navigator.clipboard.writeText(text);
    toast({
      title: 'Copied',
      description: `${label} copied to clipboard`,
    });
  };

  const formatBytes = (bytes: Uint8Array, maxLength = 32) => {
    const hex = Array.from(bytes)
      .map(b => b.toString(16).padStart(2, '0'))
      .join('');
    return hex.length > maxLength ? `${hex.slice(0, maxLength)}...` : hex;
  };

  return (
    <DialogContent className="max-w-4xl max-h-[80vh]">
      <DialogHeader>
        <DialogTitle className="flex items-center gap-2">
          <Receipt className="h-5 w-5" />
          Transaction Details
        </DialogTitle>
      </DialogHeader>
      <ScrollArea className="max-h-[60vh]">
        <div className="space-y-6 p-1">
          {/* Header Info */}
          <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
            <div className="space-y-2">
              <label className="text-sm font-medium flex items-center gap-2">
                <Hash className="h-4 w-4" />
                Transaction Hash
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={() => copyToClipboard(transaction.transaction_hash, 'Transaction hash')}
                >
                  <Copy className="h-3 w-3" />
                </Button>
              </label>
              <p className="font-mono text-sm bg-muted p-2 rounded break-all">
                {transaction.transaction_hash}
              </p>
            </div>
            <div className="space-y-2">
              <label className="text-sm font-medium">Status</label>
              <div>
                <TransactionStatusBadge status={transaction.status} />
              </div>
            </div>
          </div>

          {/* Network & Timing */}
          <div className="grid grid-cols-1 md:grid-cols-3 gap-4">
            <div className="space-y-2">
              <label className="text-sm font-medium">Network</label>
              <p className="font-semibold">{transaction.network_name}</p>
            </div>
            <div className="space-y-2">
              <label className="text-sm font-medium flex items-center gap-2">
                <Calendar className="h-4 w-4" />
                Created
              </label>
              <p className="text-sm">
                {transaction.created_at ?
                  new Date(transaction.created_at).toLocaleString() :
                  'Unknown'
                }
              </p>
            </div>
            {transaction.duration_ms && (
              <div className="space-y-2">
                <label className="text-sm font-medium flex items-center gap-2">
                  <Timer className="h-4 w-4" />
                  Duration
                </label>
                <p className="text-sm">{transaction.duration_ms}ms</p>
              </div>
            )}
          </div>

          {/* Error Message */}
          {transaction.error_message && (
            <div className="space-y-2">
              <label className="text-sm font-medium text-destructive flex items-center gap-2">
                <AlertCircle className="h-4 w-4" />
                Error
              </label>
              <div className="bg-destructive/10 border border-destructive/20 rounded p-3">
                <p className="text-sm text-destructive">{transaction.error_message}</p>
              </div>
            </div>
          )}

          {/* Transaction Data */}
          <div className="space-y-2">
            <label className="text-sm font-medium flex items-center gap-2">
              Transaction Data
              <Button
                variant="ghost"
                size="sm"
                onClick={() => copyToClipboard(formatBytes(transaction.transaction_data, 1000), 'Transaction data')}
              >
                <Copy className="h-3 w-3" />
              </Button>
            </label>
            <div className="bg-muted p-3 rounded font-mono text-xs break-all max-h-32 overflow-y-auto">
              {formatBytes(transaction.transaction_data, 200)}
            </div>
          </div>

          {/* Proof Data */}
          {transaction.proof_data && (
            <div className="space-y-2">
              <label className="text-sm font-medium flex items-center gap-2">
                Proof Data
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={() => copyToClipboard(formatBytes(transaction.proof_data!, 1000), 'Proof data')}
                >
                  <Copy className="h-3 w-3" />
                </Button>
              </label>
              <div className="bg-muted p-3 rounded font-mono text-xs break-all max-h-32 overflow-y-auto">
                {formatBytes(transaction.proof_data, 200)}
              </div>
            </div>
          )}
        </div>
      </ScrollArea>
    </DialogContent>
  );
}

function StatsCard({ title, value, icon: Icon, description }: {
  title: string;
  value: string | number;
  icon: any;
  description?: string;
}) {
  return (
    <Card>
      <CardContent className="p-4">
        <div className="flex items-center justify-between">
          <div>
            <p className="text-sm text-muted-foreground">{title}</p>
            <p className="text-2xl font-bold">{value}</p>
            {description && (
              <p className="text-xs text-muted-foreground mt-1">{description}</p>
            )}
          </div>
          <Icon className="h-8 w-8 text-muted-foreground" />
        </div>
      </CardContent>
    </Card>
  );
}

export function TransactionsView() {
  const [selectedTransaction, setSelectedTransaction] = useState<Transaction | null>(null);
  const { data: transactions = [], isLoading, error } = useTransactions();
  const stats = useTransactionStats();
  const deleteTransactionMutation = useDeleteTransaction();

  const formatDuration = (ms: number) => {
    if (ms < 1000) return `${ms}ms`;
    if (ms < 60000) return `${(ms / 1000).toFixed(1)}s`;
    return `${(ms / 60000).toFixed(1)}m`;
  };

  const formatDate = (dateString: string) => {
    const date = new Date(dateString);
    const now = new Date();
    const diffMs = now.getTime() - date.getTime();
    const diffMins = Math.floor(diffMs / 60000);
    const diffHours = Math.floor(diffMins / 60);
    const diffDays = Math.floor(diffHours / 24);

    if (diffMins < 1) return 'Just now';
    if (diffMins < 60) return `${diffMins}m ago`;
    if (diffHours < 24) return `${diffHours}h ago`;
    if (diffDays < 7) return `${diffDays}d ago`;
    return date.toLocaleDateString();
  };

  if (isLoading) {
    return (
      <div className="h-full p-4 md:p-6 flex items-center justify-center">
        <div className="text-center">
          <Receipt className="h-12 w-12 text-muted-foreground animate-pulse mx-auto mb-4" />
          <p className="text-muted-foreground">Loading transactions...</p>
        </div>
      </div>
    );
  }

  if (error) {
    return (
      <div className="h-full p-4 md:p-6 flex items-center justify-center">
        <div className="text-center">
          <Receipt className="h-12 w-12 text-destructive mx-auto mb-4" />
          <p className="text-destructive">Failed to load transactions</p>
          <p className="text-sm text-muted-foreground mt-2">{String(error)}</p>
        </div>
      </div>
    );
  }

  return (
    <div className="h-full p-4 md:p-6 space-y-6">
      {/* Header */}
      <div>
        <h2 className="text-2xl font-bold">Transaction History</h2>
        <p className="text-muted-foreground mt-1">View and manage your proof generation history</p>
      </div>

      {/* Stats */}
      <div className="grid grid-cols-1 md:grid-cols-4 gap-4">
        <StatsCard
          title="Total Transactions"
          value={stats.total}
          icon={Receipt}
        />
        <StatsCard
          title="Success Rate"
          value={`${stats.successRate.toFixed(1)}%`}
          icon={Activity}
          description={`${stats.completed}/${stats.total} completed`}
        />
        <StatsCard
          title="Average Duration"
          value={formatDuration(stats.averageDuration)}
          icon={Timer}
        />
        <StatsCard
          title="Active"
          value={stats.proving + stats.pending}
          icon={Clock}
          description={`${stats.proving} proving, ${stats.pending} pending`}
        />
      </div>

      {/* Transactions List */}
      <Card>
        <CardHeader>
          <CardTitle className="flex items-center gap-2">
            <Receipt className="h-5 w-5" />
            Recent Transactions
          </CardTitle>
        </CardHeader>
        <CardContent>
          {transactions.length === 0 ? (
            <div className="text-center py-12">
              <Receipt className="h-12 w-12 text-muted-foreground mx-auto mb-4" />
              <p className="text-muted-foreground">No transactions yet</p>
              <p className="text-sm text-muted-foreground mt-2">
                Generate your first proof to see transaction history
              </p>
            </div>
          ) : (
            <div className="space-y-3">
              {transactions.map((transaction) => (
                <div
                  key={transaction.id}
                  className="flex items-center justify-between p-4 border rounded-lg hover:bg-muted/50"
                >
                  <div className="flex items-center gap-4 flex-1 min-w-0">
                    <div className="p-2 bg-muted rounded-lg">
                      <Receipt className="h-5 w-5 text-primary" />
                    </div>
                    <div className="flex-1 min-w-0">
                      <div className="flex items-center gap-2 mb-1">
                        <p className="font-mono text-sm font-medium truncate">
                          {transaction.transaction_hash.slice(0, 16)}...
                        </p>
                        <TransactionStatusBadge status={transaction.status} />
                      </div>
                      <div className="flex items-center gap-4 text-sm text-muted-foreground">
                        <span>{transaction.network_name}</span>
                        {transaction.created_at && (
                          <span>{formatDate(transaction.created_at)}</span>
                        )}
                        {transaction.duration_ms && (
                          <span>{formatDuration(transaction.duration_ms)}</span>
                        )}
                      </div>
                    </div>
                  </div>
                  <div className="flex gap-1">
                    <Dialog>
                      <DialogTrigger asChild>
                        <Button
                          variant="ghost"
                          size="sm"
                          onClick={() => setSelectedTransaction(transaction)}
                        >
                          <Eye className="h-4 w-4" />
                        </Button>
                      </DialogTrigger>
                      {selectedTransaction && (
                        <TransactionDetailsDialog transaction={selectedTransaction} />
                      )}
                    </Dialog>
                    <Button
                      variant="ghost"
                      size="sm"
                      onClick={() => transaction.id && deleteTransactionMutation.mutate(transaction.id)}
                      disabled={deleteTransactionMutation.isPending}
                    >
                      {deleteTransactionMutation.isPending ? (
                        <Loader2 className="h-4 w-4 animate-spin" />
                      ) : (
                        <Trash2 className="h-4 w-4" />
                      )}
                    </Button>
                  </div>
                </div>
              ))}
            </div>
          )}
        </CardContent>
      </Card>
    </div>
  );
}