import { cva } from "class-variance-authority";

export const surfaceVariants = cva(
  "border border-[#ffffff29] border-t-[#ffffff52] bg-[#18181cce] bg-[linear-gradient(160deg,#ffffff24,#ffffff06_48%,#ffffff0c)] font-medium text-[#fffffff5] shadow-glass backdrop-blur-[24px] backdrop-saturate-[160%] [--muted-foreground:#c4c4cb] supports-[backdrop-filter:blur(24px)]:bg-[#18181c85] [@media(prefers-reduced-transparency:reduce),(prefers-contrast:more)]:border-white/50 [@media(prefers-reduced-transparency:reduce),(prefers-contrast:more)]:bg-[#242428] [@media(prefers-reduced-transparency:reduce),(prefers-contrast:more)]:bg-none [@media(prefers-reduced-transparency:reduce),(prefers-contrast:more)]:backdrop-filter-none",
  {
    variants: {
      depth: {
        default: "",
        deep: "shadow-glass-deep backdrop-blur-[32px] supports-[backdrop-filter:blur(24px)]:bg-[#1c1c20b8]",
        menu: "rounded-xl supports-[backdrop-filter:blur(24px)]:bg-[#1c1c20b3]",
        small:
          "shadow-glass-small backdrop-blur-[16px] supports-[backdrop-filter:blur(24px)]:bg-[#202024c7]",
      },
    },
    defaultVariants: { depth: "default" },
  },
);

export const chromeClasses =
  "transition-opacity duration-150 ease-out group-data-[chrome=hidden]/player:pointer-events-none group-data-[chrome=hidden]/player:opacity-0 group-data-[chrome=hidden]/player:duration-[320ms]";
