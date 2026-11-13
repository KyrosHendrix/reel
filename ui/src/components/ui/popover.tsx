import type { ComponentProps } from "react";
import { Popover as PopoverPrimitive } from "radix-ui";
import { cn } from "@/lib/utils";
import { surfaceVariants } from "@/components/ui/surface";

export const Popover = PopoverPrimitive.Root;
export const PopoverAnchor = PopoverPrimitive.Anchor;
export const PopoverClose = PopoverPrimitive.Close;

export function PopoverContent({
  className,
  align = "end",
  side = "top",
  sideOffset = 12,
  collisionPadding = 12,
  ...props
}: ComponentProps<typeof PopoverPrimitive.Content>) {
  return (
    <PopoverPrimitive.Portal>
      <PopoverPrimitive.Content
        data-slot="popover-content"
        align={align}
        side={side}
        sideOffset={sideOffset}
        collisionPadding={collisionPadding}
        className={cn(
          "z-50 w-[300px] max-w-[calc(100vw-24px)] origin-(--radix-popover-content-transform-origin) rounded-xl p-3.5 outline-none",
          surfaceVariants({ depth: "menu" }),
          className,
        )}
        {...props}
      />
    </PopoverPrimitive.Portal>
  );
}
