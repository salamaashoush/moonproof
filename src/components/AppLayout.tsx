import { useState } from 'react';
import { Activity, Settings, Menu, X, Moon, Sun, Shield, Network, Receipt } from 'lucide-react';
import { Button } from './ui/button';
import { useTheme } from './theme-provider';
import { cn } from '../lib/utils';

interface AppLayoutProps {
  children: React.ReactNode;
  activeTab: string;
  onTabChange: (tab: string) => void;
}

const navigation = [
  { id: 'dashboard', label: 'Dashboard', icon: Activity },
  { id: 'prover', label: 'Prover', icon: Shield },
  { id: 'transactions', label: 'Transactions', icon: Receipt },
  { id: 'networks', label: 'Networks', icon: Network },
  { id: 'settings', label: 'Settings', icon: Settings },
];

export function AppLayout({ children, activeTab, onTabChange }: AppLayoutProps) {
  const [mobileMenuOpen, setMobileMenuOpen] = useState(false);
  const { theme, setTheme } = useTheme();

  return (
    <div className="h-screen flex flex-col bg-background">
      {/* Desktop Sidebar */}
      <aside className="hidden md:flex md:flex-col md:w-64 md:fixed md:inset-y-0 bg-card border-r">
        <div className="flex items-center h-16 px-4 border-b">
          <Shield className="h-6 w-6 text-primary mr-2" />
          <h1 className="text-lg font-semibold">Midnight Prover</h1>
        </div>

        <nav className="flex-1 p-4 space-y-1">
          {navigation.map((item) => (
            <button
              key={item.id}
              onClick={() => onTabChange(item.id)}
              className={cn(
                "w-full flex items-center px-3 py-2 text-sm font-medium rounded-md transition-colors",
                activeTab === item.id
                  ? "bg-primary text-primary-foreground"
                  : "text-muted-foreground hover:bg-accent hover:text-accent-foreground"
              )}
            >
              <item.icon className="h-4 w-4 mr-3" />
              {item.label}
            </button>
          ))}
        </nav>

        <div className="p-4 border-t">
          <div className="flex items-center justify-between">
            <span className="text-xs text-muted-foreground">Theme</span>
            <div className="flex gap-1">
              <Button
                variant={theme === "light" ? "default" : "ghost"}
                size="icon"
                onClick={() => setTheme("light")}
                className="h-7 w-7"
              >
                <Sun className="h-3 w-3" />
              </Button>
              <Button
                variant={theme === "dark" ? "default" : "ghost"}
                size="icon"
                onClick={() => setTheme("dark")}
                className="h-7 w-7"
              >
                <Moon className="h-3 w-3" />
              </Button>
            </div>
          </div>
        </div>
      </aside>

      {/* Mobile Header */}
      <header className="md:hidden flex items-center justify-between h-14 px-4 border-b bg-card">
        <div className="flex items-center">
          <Shield className="h-5 w-5 text-primary mr-2" />
          <h1 className="text-base font-semibold">Midnight Prover</h1>
        </div>
        <Button
          variant="ghost"
          size="icon"
          onClick={() => setMobileMenuOpen(!mobileMenuOpen)}
        >
          {mobileMenuOpen ? <X className="h-5 w-5" /> : <Menu className="h-5 w-5" />}
        </Button>
      </header>

      {/* Mobile Menu Overlay */}
      {mobileMenuOpen && (
        <div className="md:hidden fixed inset-0 z-50 bg-background/80 backdrop-blur-sm">
          <div className="fixed inset-y-0 right-0 w-64 bg-card border-l shadow-xl">
            <div className="flex items-center justify-between h-14 px-4 border-b">
              <span className="font-semibold">Menu</span>
              <Button
                variant="ghost"
                size="icon"
                onClick={() => setMobileMenuOpen(false)}
              >
                <X className="h-5 w-5" />
              </Button>
            </div>
            <nav className="p-4 space-y-1">
              {navigation.map((item) => (
                <button
                  key={item.id}
                  onClick={() => {
                    onTabChange(item.id);
                    setMobileMenuOpen(false);
                  }}
                  className={cn(
                    "w-full flex items-center px-3 py-2 text-sm font-medium rounded-md transition-colors",
                    activeTab === item.id
                      ? "bg-primary text-primary-foreground"
                      : "text-muted-foreground hover:bg-accent hover:text-accent-foreground"
                  )}
                >
                  <item.icon className="h-4 w-4 mr-3" />
                  {item.label}
                </button>
              ))}
            </nav>
            <div className="p-4 border-t">
              <div className="flex items-center justify-between">
                <span className="text-xs text-muted-foreground">Theme</span>
                <div className="flex gap-1">
                  <Button
                    variant={theme === "light" ? "default" : "ghost"}
                    size="icon"
                    onClick={() => setTheme("light")}
                    className="h-7 w-7"
                  >
                    <Sun className="h-3 w-3" />
                  </Button>
                  <Button
                    variant={theme === "dark" ? "default" : "ghost"}
                    size="icon"
                    onClick={() => setTheme("dark")}
                    className="h-7 w-7"
                  >
                    <Moon className="h-3 w-3" />
                  </Button>
                </div>
              </div>
            </div>
          </div>
        </div>
      )}

      {/* Main Content */}
      <main className="flex-1 md:pl-64 overflow-auto">
        {children}
      </main>
    </div>
  );
}