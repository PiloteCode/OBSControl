import { Slider as SliderPrimitive } from 'radix-ui';
import type { ComponentProps } from 'react';
import { cn } from '@/lib/utils';

export function Slider({ className, 'aria-label': ariaLabel, ...props }: ComponentProps<typeof SliderPrimitive.Root>) {
	return (
		<SliderPrimitive.Root data-slot="slider" className={cn('relative flex h-4 w-full touch-none items-center select-none', className)} {...props}>
			<SliderPrimitive.Track className="relative h-1 w-full grow overflow-hidden rounded-full bg-secondary">
				<SliderPrimitive.Range className="absolute h-full bg-foreground/70" />
			</SliderPrimitive.Track>
			<SliderPrimitive.Thumb aria-label={ariaLabel} className="block size-3 rounded-full border border-border-strong bg-foreground outline-none focus-visible:ring-2 focus-visible:ring-ring" />
		</SliderPrimitive.Root>
	);
}
