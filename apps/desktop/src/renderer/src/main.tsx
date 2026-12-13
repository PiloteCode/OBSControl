import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { createRoot } from 'react-dom/client';
import { Toaster } from 'sonner';
import { TooltipProvider } from '@/components/ui/tooltip';
import { App } from './App';
import './styles/globals.css';

const queryClient = new QueryClient({
	defaultOptions: { queries: { refetchOnWindowFocus: false, staleTime: 500 } },
});

createRoot(document.getElementById('root') as HTMLElement).render(
	<QueryClientProvider client={queryClient}>
		<TooltipProvider>
			<App />
			<Toaster
				theme="dark"
				position="bottom-right"
				toastOptions={{
					classNames: {
						toast: 'rounded-lg border border-border bg-popover text-popover-foreground text-[13px]',
						description: 'text-muted-foreground',
					},
				}}
			/>
		</TooltipProvider>
	</QueryClientProvider>,
);
