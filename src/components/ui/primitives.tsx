import * as React from "react";
import * as SwitchPrimitive from "@radix-ui/react-switch";
import * as CheckboxPrimitive from "@radix-ui/react-checkbox";
import * as DialogPrimitive from "@radix-ui/react-dialog";
import * as DropdownMenuPrimitive from "@radix-ui/react-dropdown-menu";
import * as SelectPrimitive from "@radix-ui/react-select";
import { Check, ChevronDown, X } from "lucide-react";
import { motion } from "motion/react";
import { cn } from "@/lib/cn";

export interface ButtonProps extends React.ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: "primary" | "accent" | "secondary" | "ghost" | "danger" | "danger-ghost";
  size?: "sm" | "md" | "icon";
}

export const Button = React.forwardRef<HTMLButtonElement, ButtonProps>(
  ({ className, variant = "secondary", size = "md", ...props }, ref) => {
    const variants: Record<NonNullable<ButtonProps["variant"]>, string> = {
      primary:
        "bg-[var(--cta-bg)] hover:bg-[var(--cta-hover)] text-[var(--cta-fg)] border border-transparent shadow-xs font-medium",
      accent:
        "bg-[var(--accent-solid)] hover:bg-[var(--accent-hover)] accent-contrast-fg border border-transparent shadow-xs font-semibold",
      secondary:
        "bg-[var(--surface-card)] hover:bg-[var(--surface-subtle)] text-[var(--text-primary)] border border-[var(--border-strong)] shadow-[0_1px_2px_rgba(0,0,0,0.03)]",
      ghost:
        "bg-transparent hover:bg-[var(--surface-subtle)] text-[var(--text-secondary)] hover:text-[var(--text-primary)] border border-transparent",
      danger:
        "bg-rose-600 hover:bg-rose-700 text-white border border-transparent font-medium",
      "danger-ghost":
        "bg-rose-500/8 hover:bg-rose-600 text-rose-600 dark:text-rose-400 hover:text-white border border-rose-500/18 hover:border-transparent font-medium",
    };

    const sizes: Record<NonNullable<ButtonProps["size"]>, string> = {
      sm: "h-7 px-2.5 text-xs rounded-lg gap-1.5",
      md: "h-8 px-3 text-[12.5px] rounded-lg gap-1.5",
      icon: "h-8 w-8 rounded-lg justify-center p-0",
    };

    return (
      <button
        ref={ref}
        className={cn(
          "inline-flex items-center justify-center whitespace-nowrap transition-all duration-150 active:scale-[0.975] cursor-pointer disabled:opacity-45 disabled:pointer-events-none select-none",
          variants[variant],
          sizes[size],
          className
        )}
        {...props}
      />
    );
  }
);
Button.displayName = "Button";

export interface BadgeProps extends React.HTMLAttributes<HTMLSpanElement> {
  tone?: "neutral" | "ok" | "warn" | "danger" | "accent";
}

export function Badge({ className, tone = "neutral", ...props }: BadgeProps) {
  const tones: Record<NonNullable<BadgeProps["tone"]>, string> = {
    neutral: "bg-[var(--surface-subtle)] text-[var(--text-secondary)] border-transparent",
    ok: "bg-emerald-500/10 text-emerald-700 dark:text-emerald-400 border-emerald-500/18",
    warn: "bg-[var(--accent-soft)] text-[var(--accent)] border-[var(--accent-border)]",
    danger: "bg-rose-500/10 text-rose-700 dark:text-rose-400 border-rose-500/18",
    accent: "bg-[var(--accent-soft)] text-[var(--accent)] border-[var(--accent-border)]",
  };
  return (
    <span
      className={cn(
        "inline-flex items-center gap-1 h-5 px-2 rounded-full text-[11px] font-medium border leading-none whitespace-nowrap shrink-0",
        tones[tone],
        className
      )}
      {...props}
    />
  );
}

export function SegmentedControl<T extends string>({
  value,
  onChange,
  options,
  layoutId,
  className,
}: {
  value: T;
  onChange: (val: T) => void;
  options: ReadonlyArray<{ value: T; label: string }>;
  layoutId: string;
  className?: string;
}) {
  return (
    <div
      className={cn(
        "inline-flex h-8 items-center rounded-lg border border-[var(--border-hairline)] bg-[var(--surface-subtle)] p-0.5",
        className
      )}
    >
      {options.map((opt) => {
        const active = opt.value === value;
        return (
          <button
            key={opt.value}
            type="button"
            onClick={() => onChange(opt.value)}
            className={cn(
              "relative flex h-7 flex-1 items-center justify-center rounded-md px-2.5 text-xs font-medium transition-colors cursor-pointer whitespace-nowrap",
              active
                ? "text-[var(--text-primary)]"
                : "text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
            )}
          >
            {active && (
              <motion.span
                layoutId={layoutId}
                transition={{ type: "spring", stiffness: 480, damping: 36 }}
                className="absolute inset-0 rounded-md bg-[var(--surface-elevated)] shadow-[0_1px_2px_rgba(0,0,0,0.08)] border border-[var(--border-hairline)]"
              />
            )}
            <span className="relative z-10">{opt.label}</span>
          </button>
        );
      })}
    </div>
  );
}

export function Select({
  value,
  onValueChange,
  options,
  placeholder,
  className,
}: {
  value: string;
  onValueChange: (val: string) => void;
  options: ReadonlyArray<{ value: string; label: string }>;
  placeholder?: string;
  className?: string;
}) {
  return (
    <SelectPrimitive.Root value={value} onValueChange={onValueChange}>
      <SelectPrimitive.Trigger
        className={cn(
          "inline-flex h-8 items-center justify-between gap-2 rounded-lg border border-[var(--border-strong)] bg-[var(--surface-card)] px-2.5 text-xs font-medium text-[var(--text-primary)] transition-colors hover:bg-[var(--surface-subtle)] focus:outline-none focus:border-[var(--accent)] cursor-pointer whitespace-nowrap",
          className
        )}
      >
        <SelectPrimitive.Value placeholder={placeholder} />
        <SelectPrimitive.Icon>
          <ChevronDown className="h-3.5 w-3.5 text-[var(--text-muted)]" />
        </SelectPrimitive.Icon>
      </SelectPrimitive.Trigger>
      <SelectPrimitive.Portal>
        <SelectPrimitive.Content
          position="popper"
          sideOffset={4}
          className="z-50 min-w-[var(--radix-select-trigger-width)] overflow-hidden rounded-xl border border-[var(--border-strong)] bg-[var(--surface-elevated)] p-1 shadow-xl backdrop-blur-xl"
        >
          <SelectPrimitive.Viewport>
            {options.map((opt) => (
              <SelectPrimitive.Item
                key={opt.value}
                value={opt.value}
                className="relative flex h-8 select-none items-center rounded-lg pl-7 pr-3 text-xs text-[var(--text-primary)] outline-none data-[highlighted]:bg-[var(--surface-subtle)] data-[highlighted]:text-[var(--text-primary)] cursor-pointer"
              >
                <span className="absolute left-2 flex h-3.5 w-3.5 items-center justify-center">
                  <SelectPrimitive.ItemIndicator>
                    <Check className="h-3.5 w-3.5 text-[var(--accent)]" />
                  </SelectPrimitive.ItemIndicator>
                </span>
                <SelectPrimitive.ItemText>{opt.label}</SelectPrimitive.ItemText>
              </SelectPrimitive.Item>
            ))}
          </SelectPrimitive.Viewport>
        </SelectPrimitive.Content>
      </SelectPrimitive.Portal>
    </SelectPrimitive.Root>
  );
}

export const Switch = React.forwardRef<
  React.ComponentRef<typeof SwitchPrimitive.Root>,
  React.ComponentPropsWithoutRef<typeof SwitchPrimitive.Root>
>(({ className, ...props }, ref) => (
  <SwitchPrimitive.Root
    ref={ref}
    className={cn(
      "peer inline-flex h-[19px] w-[34px] shrink-0 cursor-pointer items-center rounded-full border border-transparent transition-colors duration-200 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-border)] disabled:cursor-not-allowed disabled:opacity-50",
      "data-[state=checked]:bg-[var(--accent-solid)] data-[state=unchecked]:bg-zinc-300 dark:data-[state=unchecked]:bg-zinc-700",
      className
    )}
    {...props}
  >
    <SwitchPrimitive.Thumb
      className={cn(
        "pointer-events-none block h-[15px] w-[15px] rounded-full bg-white data-[state=checked]:bg-[var(--accent-fg)] shadow-sm transition-transform duration-200 ease-[cubic-bezier(0.22,1,0.36,1)]",
        "data-[state=checked]:translate-x-[16px] data-[state=unchecked]:translate-x-[1px]"
      )}
    />
  </SwitchPrimitive.Root>
));
Switch.displayName = "Switch";

export const Checkbox = React.forwardRef<
  React.ComponentRef<typeof CheckboxPrimitive.Root>,
  React.ComponentPropsWithoutRef<typeof CheckboxPrimitive.Root>
>(({ className, ...props }, ref) => (
  <CheckboxPrimitive.Root
    ref={ref}
    className={cn(
      "peer h-[18px] w-[18px] shrink-0 rounded-[5px] border border-[var(--border-strong)] bg-[var(--surface-card)] transition-colors cursor-pointer flex items-center justify-center",
      "data-[state=checked]:bg-[var(--cta-bg)] data-[state=checked]:border-[var(--cta-bg)] data-[state=checked]:text-[var(--cta-fg)]",
      "data-[state=indeterminate]:bg-[var(--cta-bg)] data-[state=indeterminate]:border-[var(--cta-bg)] data-[state=indeterminate]:text-[var(--cta-fg)]",
      "hover:border-[var(--accent)] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--accent)]",
      className
    )}
    {...props}
  >
    <CheckboxPrimitive.Indicator className="flex items-center justify-center">
      {props.checked === "indeterminate" ? (
        <span className="block h-[2px] w-2.5 rounded-full bg-current" />
      ) : (
        <Check className="h-3.5 w-3.5 stroke-[2.8]" />
      )}
    </CheckboxPrimitive.Indicator>
  </CheckboxPrimitive.Root>
));
Checkbox.displayName = "Checkbox";

export const Input = React.forwardRef<
  HTMLInputElement,
  React.InputHTMLAttributes<HTMLInputElement>
>(({ className, ...props }, ref) => (
  <input
    ref={ref}
    className={cn(
      "h-8 w-full rounded-lg border border-[var(--border-strong)] bg-[var(--surface-card)] px-3 text-[12.5px] text-[var(--text-primary)] placeholder:text-[var(--text-muted)] transition-colors",
      "focus:outline-none focus:border-[var(--accent)] focus:ring-2 focus:ring-[var(--accent-soft)]",
      className
    )}
    {...props}
  />
));
Input.displayName = "Input";

export const Textarea = React.forwardRef<
  HTMLTextAreaElement,
  React.TextareaHTMLAttributes<HTMLTextAreaElement>
>(({ className, ...props }, ref) => (
  <textarea
    ref={ref}
    className={cn(
      "w-full rounded-lg border border-[var(--border-strong)] bg-[var(--surface-card)] px-3 py-2 text-[12.5px] text-[var(--text-primary)] placeholder:text-[var(--text-muted)] transition-colors resize-none",
      "focus:outline-none focus:border-[var(--accent)] focus:ring-2 focus:ring-[var(--accent-soft)]",
      className
    )}
    {...props}
  />
));
Textarea.displayName = "Textarea";

/**
 * Brand-consistent native `<input type="range">` slider preserving full keyboard, pointer,
 * touch, and screen-reader semantics while styling track, fill, and thumb via `.hd2-slider`.
 */
export function Slider({
  value,
  min = 0,
  max = 100,
  step = 1,
  disabled = false,
  onChange,
  valueText,
  className,
  "aria-label": ariaLabel,
}: {
  value: number;
  min?: number;
  max?: number;
  step?: number;
  disabled?: boolean;
  onChange: (nextValue: number) => void;
  valueText?: string;
  className?: string;
  "aria-label"?: string;
}) {
  const clamped = Math.max(min, Math.min(max, value));
  const style = {
    "--attr-min": String(min),
    "--attr-max": String(max),
    "--control-value": String(clamped),
  } as React.CSSProperties;

  return (
    <input
      type="range"
      min={min}
      max={max}
      step={step}
      value={clamped}
      disabled={disabled}
      aria-label={ariaLabel}
      aria-valuetext={valueText}
      style={style}
      onChange={(e) => onChange(Number(e.target.value))}
      className={cn("hd2-slider", className)}
    />
  );
}

export function Modal({
  open,
  onOpenChange,
  title,
  description,
  children,
  maxWidth = "max-w-xl",
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title: string;
  description?: string;
  children: React.ReactNode;
  maxWidth?: string;
}) {
  return (
    <DialogPrimitive.Root open={open} onOpenChange={onOpenChange}>
      <DialogPrimitive.Portal>
        <DialogPrimitive.Overlay asChild>
          <motion.div
            initial={{ opacity: 0 }}
            animate={{ opacity: 1 }}
            transition={{ duration: 0.14 }}
            className="fixed inset-0 z-50 bg-black/40 backdrop-blur-[4px]"
          />
        </DialogPrimitive.Overlay>
        <DialogPrimitive.Content asChild>
          <motion.div
            initial={{ opacity: 0, scale: 0.96, y: 8 }}
            animate={{ opacity: 1, scale: 1, y: 0 }}
            transition={{ type: "spring", stiffness: 460, damping: 34 }}
            className={cn(
              "fixed left-1/2 top-1/2 z-50 w-[92vw] -translate-x-1/2 -translate-y-1/2 rounded-2xl border border-[var(--border-strong)] bg-[var(--surface-elevated)] p-5 shadow-2xl focus:outline-none",
              maxWidth
            )}
          >
            <div className="mb-4 flex items-start justify-between gap-4">
              <div className="min-w-0 flex-1">
                <DialogPrimitive.Title className="truncate text-[15.5px] font-semibold tracking-[-0.015em] text-[var(--text-primary)]">
                  {title}
                </DialogPrimitive.Title>
                {description && (
                  <DialogPrimitive.Description className="mt-1 text-xs text-[var(--text-secondary)]">
                    {description}
                  </DialogPrimitive.Description>
                )}
              </div>
              <DialogPrimitive.Close asChild>
                <Button variant="ghost" size="icon" className="shrink-0" aria-label="关闭">
                  <X className="h-4 w-4" />
                </Button>
              </DialogPrimitive.Close>
            </div>
            {children}
          </motion.div>
        </DialogPrimitive.Content>
      </DialogPrimitive.Portal>
    </DialogPrimitive.Root>
  );
}

/**
 * Default to `modal={false}` (matching `ContextMenu`) so launching a Radix `<Modal>` from a
 * `DropdownMenuItem` `onSelect` never races with `DismissableLayer`'s `body { pointer-events: none }`
 * lock and permanently freezes the window.
 */
export function DropdownMenu({
  modal = false,
  ...props
}: React.ComponentPropsWithoutRef<typeof DropdownMenuPrimitive.Root>) {
  return <DropdownMenuPrimitive.Root modal={modal} {...props} />;
}
export const DropdownMenuTrigger = DropdownMenuPrimitive.Trigger;

export function DropdownMenuContent({
  className,
  align = "end",
  sideOffset = 6,
  onCloseAutoFocus,
  children,
  ...props
}: React.ComponentPropsWithoutRef<typeof DropdownMenuPrimitive.Content>) {
  return (
    <DropdownMenuPrimitive.Portal>
      <DropdownMenuPrimitive.Content
        align={align}
        sideOffset={sideOffset}
        collisionPadding={8}
        onCloseAutoFocus={(e) => {
          onCloseAutoFocus?.(e);
          // Only suppress trigger refocus when selecting a menu item opened a blocking Dialog,
          // preserving normal keyboard focus return for non-dialog items and Escape dismissal.
          if (document.querySelector('[role="dialog"], [role="alertdialog"]')) {
            e.preventDefault();
          }
        }}
        className={cn(
          "z-[60] min-w-[186px] max-w-[260px] overflow-hidden rounded-xl border border-[var(--border-strong)] bg-[var(--surface-elevated)]/96 p-1.5 shadow-[0_14px_38px_rgba(0,0,0,0.22)] backdrop-blur-2xl outline-none",
          className
        )}
        {...props}
      >
        {children}
      </DropdownMenuPrimitive.Content>
    </DropdownMenuPrimitive.Portal>
  );
}

export function DropdownMenuLabel({
  className,
  ...props
}: React.ComponentPropsWithoutRef<typeof DropdownMenuPrimitive.Label>) {
  return (
    <DropdownMenuPrimitive.Label
      className={cn(
        "truncate px-2.5 pt-1 pb-1.5 text-[11px] font-semibold text-[var(--text-muted)]",
        className
      )}
      {...props}
    />
  );
}

export function DropdownMenuSeparator({
  className,
  ...props
}: React.ComponentPropsWithoutRef<typeof DropdownMenuPrimitive.Separator>) {
  return (
    <DropdownMenuPrimitive.Separator
      className={cn("my-1 h-px bg-[var(--border-hairline)]", className)}
      {...props}
    />
  );
}

export function DropdownMenuItem({
  className,
  danger,
  ...props
}: React.ComponentPropsWithoutRef<typeof DropdownMenuPrimitive.Item> & {
  danger?: boolean;
}) {
  return (
    <DropdownMenuPrimitive.Item
      className={cn(
        "flex h-8 w-full select-none items-center gap-2.5 rounded-lg px-2.5 text-left text-[12.5px] transition-colors outline-none cursor-pointer data-[disabled]:pointer-events-none data-[disabled]:opacity-40",
        danger
          ? "text-rose-600 dark:text-rose-400 data-[highlighted]:bg-rose-500/12"
          : "text-[var(--text-primary)] data-[highlighted]:bg-[var(--surface-subtle)]",
        className
      )}
      {...props}
    />
  );
}
