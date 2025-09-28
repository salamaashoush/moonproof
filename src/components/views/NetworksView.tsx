import { useState } from 'react';
import { Plus, Edit2, Trash2, Save, X, Globe, Server, Loader2 } from 'lucide-react';
import { Button } from '../ui/button';
import { Input } from '../ui/input';
import { Label } from '../ui/label';
import { Card, CardContent, CardHeader, CardTitle } from '../ui/card';
import { Network } from '../../services/database';
import { useToast } from '../ui/use-toast';
import {
  useNetworks,
  useAddNetwork,
  useUpdateNetwork,
  useDeleteNetwork,
  useSetDefaultNetwork,
} from '../../hooks/useNetworkQueries';

export function NetworksView() {
  const [editingId, setEditingId] = useState<number | null>(null);
  const [isAdding, setIsAdding] = useState(false);
  const [formData, setFormData] = useState<Omit<Network, 'id'>>({
    name: '',
    rpc_url: '',
    chain_id: '',
    is_default: false,
  });
  const { toast } = useToast();

  // Query hooks
  const { data: networks = [], isLoading, error } = useNetworks();
  const addNetworkMutation = useAddNetwork();
  const updateNetworkMutation = useUpdateNetwork();
  const deleteNetworkMutation = useDeleteNetwork();
  const setDefaultNetworkMutation = useSetDefaultNetwork();

  const handleAdd = () => {
    setIsAdding(true);
    setFormData({ name: '', rpc_url: '', chain_id: '', is_default: false });
    setEditingId(null);
  };

  const handleEdit = (network: Network) => {
    if (network.id) {
      setEditingId(network.id);
      setFormData({
        name: network.name,
        rpc_url: network.rpc_url,
        chain_id: network.chain_id,
        is_default: network.is_default,
      });
      setIsAdding(false);
    }
  };

  const handleSave = async () => {
    if (!formData.name || !formData.rpc_url || !formData.chain_id) {
      toast({
        variant: 'destructive',
        title: 'Validation Error',
        description: 'Please fill in all fields',
      });
      return;
    }

    if (isAdding) {
      await addNetworkMutation.mutateAsync(formData);
      setIsAdding(false);
      setFormData({ name: '', rpc_url: '', chain_id: '', is_default: false });
    } else if (editingId !== null) {
      await updateNetworkMutation.mutateAsync({
        id: editingId,
        network: formData,
      });
      setEditingId(null);
      setFormData({ name: '', rpc_url: '', chain_id: '', is_default: false });
    }
  };

  const handleCancel = () => {
    setIsAdding(false);
    setEditingId(null);
    setFormData({ name: '', rpc_url: '', chain_id: '', is_default: false });
  };

  const handleDelete = (network: Network) => {
    if (!network.id) return;

    if (network.is_default) {
      toast({
        variant: 'destructive',
        title: 'Cannot Delete',
        description: 'Cannot delete the default network',
      });
      return;
    }

    if (confirm(`Are you sure you want to delete ${network.name}?`)) {
      deleteNetworkMutation.mutate(network.id);
    }
  };

  const handleSetDefault = (network: Network) => {
    if (!network.id) return;
    setDefaultNetworkMutation.mutate(network.id);
  };

  if (isLoading) {
    return (
      <div className="h-full p-4 md:p-6 flex items-center justify-center">
        <div className="text-center">
          <Globe className="h-12 w-12 text-muted-foreground animate-pulse mx-auto mb-4" />
          <p className="text-muted-foreground">Loading networks...</p>
        </div>
      </div>
    );
  }

  if (error) {
    return (
      <div className="h-full p-4 md:p-6 flex items-center justify-center">
        <div className="text-center">
          <Globe className="h-12 w-12 text-destructive mx-auto mb-4" />
          <p className="text-destructive">Failed to load networks</p>
          <p className="text-sm text-muted-foreground mt-2">{String(error)}</p>
        </div>
      </div>
    );
  }

  return (
    <div className="h-full p-4 md:p-6 space-y-6">
      {/* Header */}
      <div className="flex items-center justify-between">
        <div>
          <h2 className="text-2xl font-bold">Networks</h2>
          <p className="text-muted-foreground mt-1">Manage blockchain network configurations</p>
        </div>
        {!isAdding && editingId === null && (
          <Button onClick={handleAdd} size="sm">
            <Plus className="h-4 w-4 mr-2" />
            Add Network
          </Button>
        )}
      </div>

      {/* Add/Edit Form */}
      {(isAdding || editingId !== null) && (
        <Card>
          <CardHeader>
            <CardTitle>{isAdding ? 'Add Network' : 'Edit Network'}</CardTitle>
          </CardHeader>
          <CardContent className="space-y-4">
            <div className="grid gap-4 md:grid-cols-3">
              <div className="space-y-2">
                <Label htmlFor="name">Network Name</Label>
                <Input
                  id="name"
                  placeholder="e.g., Mainnet"
                  value={formData.name}
                  onChange={(e) => setFormData({ ...formData, name: e.target.value })}
                />
              </div>
              <div className="space-y-2">
                <Label htmlFor="rpc">RPC URL</Label>
                <Input
                  id="rpc"
                  placeholder="https://rpc.example.com"
                  value={formData.rpc_url}
                  onChange={(e) => setFormData({ ...formData, rpc_url: e.target.value })}
                />
              </div>
              <div className="space-y-2">
                <Label htmlFor="chainId">Chain ID</Label>
                <Input
                  id="chainId"
                  placeholder="1"
                  value={formData.chain_id}
                  onChange={(e) => setFormData({ ...formData, chain_id: e.target.value })}
                />
              </div>
            </div>
            <div className="flex gap-2">
              <Button
                onClick={handleSave}
                size="sm"
                disabled={addNetworkMutation.isPending || updateNetworkMutation.isPending}
              >
                {(addNetworkMutation.isPending || updateNetworkMutation.isPending) ? (
                  <>
                    <Loader2 className="h-4 w-4 mr-2 animate-spin" />
                    Saving...
                  </>
                ) : (
                  <>
                    <Save className="h-4 w-4 mr-2" />
                    Save
                  </>
                )}
              </Button>
              <Button onClick={handleCancel} variant="outline" size="sm">
                <X className="h-4 w-4 mr-2" />
                Cancel
              </Button>
            </div>
          </CardContent>
        </Card>
      )}

      {/* Networks List */}
      <div className="grid gap-4">
        {networks.map((network) => (
          <Card key={network.id} className={network.is_default ? 'border-primary' : ''}>
            <CardContent className="p-4">
              <div className="flex items-center justify-between">
                <div className="flex items-center gap-4">
                  <div className="p-2 bg-muted rounded-lg">
                    <Globe className="h-5 w-5 text-primary" />
                  </div>
                  <div>
                    <div className="flex items-center gap-2">
                      <p className="font-semibold">{network.name}</p>
                      {network.is_default && (
                        <span className="text-xs bg-primary/10 text-primary px-2 py-0.5 rounded">
                          Default
                        </span>
                      )}
                    </div>
                    <p className="text-sm text-muted-foreground">Chain ID: {network.chain_id}</p>
                    <p className="text-xs text-muted-foreground font-mono">{network.rpc_url}</p>
                  </div>
                </div>
                <div className="flex gap-1">
                  {!network.is_default && (
                    <Button
                      variant="ghost"
                      size="sm"
                      onClick={() => handleSetDefault(network)}
                      title="Set as default"
                      disabled={setDefaultNetworkMutation.isPending}
                    >
                      {setDefaultNetworkMutation.isPending ? (
                        <Loader2 className="h-4 w-4 animate-spin" />
                      ) : (
                        <Server className="h-4 w-4" />
                      )}
                    </Button>
                  )}
                  <Button
                    variant="ghost"
                    size="sm"
                    onClick={() => handleEdit(network)}
                    disabled={editingId !== null || isAdding || deleteNetworkMutation.isPending}
                  >
                    <Edit2 className="h-4 w-4" />
                  </Button>
                  {!network.is_default && (
                    <Button
                      variant="ghost"
                      size="sm"
                      onClick={() => handleDelete(network)}
                      disabled={
                        editingId !== null ||
                        isAdding ||
                        deleteNetworkMutation.isPending ||
                        (deleteNetworkMutation.variables === network.id && deleteNetworkMutation.isPending)
                      }
                    >
                      {deleteNetworkMutation.variables === network.id && deleteNetworkMutation.isPending ? (
                        <Loader2 className="h-4 w-4 animate-spin" />
                      ) : (
                        <Trash2 className="h-4 w-4" />
                      )}
                    </Button>
                  )}
                </div>
              </div>
            </CardContent>
          </Card>
        ))}
      </div>

      {networks.length === 0 && !isAdding && (
        <div className="text-center py-12">
          <Globe className="h-12 w-12 text-muted-foreground mx-auto mb-4" />
          <p className="text-muted-foreground">No networks configured</p>
          <Button onClick={handleAdd} className="mt-4">
            <Plus className="h-4 w-4 mr-2" />
            Add Your First Network
          </Button>
        </div>
      )}
    </div>
  );
}