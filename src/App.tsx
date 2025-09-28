import { useState } from 'react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { AppLayout } from './components/AppLayout';
import { ProverView } from './components/views/ProverView';
import { DashboardView } from './components/views/DashboardView';
import { SettingsView } from './components/views/SettingsView';
import { NetworksView } from './components/views/NetworksView';
import { TransactionsView } from './components/views/TransactionsView';

// Create a client with optimized defaults for Tauri app
const queryClient = new QueryClient({
  defaultOptions: {
    queries: {
      // Since this is a local app, we can be more aggressive with caching
      staleTime: 1000 * 60 * 5, // 5 minutes
      gcTime: 1000 * 60 * 10, // 10 minutes (formerly cacheTime)
      retry: 2,
      retryDelay: (attemptIndex) => Math.min(1000 * 2 ** attemptIndex, 30000),
      refetchOnWindowFocus: false, // Disable for desktop app
      refetchOnMount: true,
      refetchOnReconnect: false, // Not relevant for desktop app
    },
    mutations: {
      retry: 1,
      retryDelay: 1000,
    },
  },
});

function App() {
  const [activeTab, setActiveTab] = useState('dashboard');

  const renderContent = () => {
    switch (activeTab) {
      case 'dashboard':
        return <DashboardView />;
      case 'prover':
        return <ProverView />;
      case 'transactions':
        return <TransactionsView />;
      case 'networks':
        return <NetworksView />;
      case 'settings':
        return <SettingsView />;
      default:
        return <DashboardView />;
    }
  };

  return (
    <QueryClientProvider client={queryClient}>
      <AppLayout activeTab={activeTab} onTabChange={setActiveTab}>
        {renderContent()}
      </AppLayout>
    </QueryClientProvider>
  );
}

export default App;