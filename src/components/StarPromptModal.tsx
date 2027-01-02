import { ExternalLink, Star } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button, Modal } from "@/components/ui/primitives";

export const HD2MM_GITHUB_URL = "https://github.com/yabo083/hd2-mod-manager";

export function StarPromptModal({
  open,
  canDismiss,
  onClose,
  onStar,
  onSnooze,
  onDismiss,
}: {
  open: boolean;
  /** When `false` (already starred/dismissed and opened manually), hide "Don't show again" and don't snooze on close. */
  canDismiss: boolean;
  onClose: () => void;
  onStar: () => void;
  onSnooze: () => void;
  onDismiss: () => void;
}) {
  const { t } = useTranslation();

  return (
    <Modal
      open={open}
      onOpenChange={(nextOpen) => {
        // Esc / backdrop / header × dismisses for the current session without silently writing
        // a 7-day snooze; explicit "Later" and "Don't show again" buttons persist preferences.
        if (!nextOpen) onClose();
      }}
      title={t("starPrompt.title")}
      description={t("starPrompt.subtitle")}
      maxWidth="max-w-md"
    >
      <div className="space-y-4">
        <div className="flex items-start gap-3">
          <div className="flex h-10 w-10 shrink-0 items-center justify-center rounded-xl border border-[var(--accent-border)] bg-[var(--accent-soft)] text-[var(--accent)]">
            <Star className="h-5 w-5 fill-current" />
          </div>
          <p className="text-[13px] leading-relaxed text-[var(--text-primary)]">
            {t("starPrompt.message")}
          </p>
        </div>

        {/* Clickable GitHub Repository Link Card (uses Tauri opener, never raw external anchor) */}
        <button
          type="button"
          onClick={onStar}
          className="group flex w-full items-center justify-between gap-3 rounded-xl border border-[var(--border-strong)] bg-[var(--surface-subtle)] px-3.5 py-2.5 text-left transition-colors hover:border-[var(--accent)] hover:bg-[var(--accent-soft)]/50 cursor-pointer"
        >
          <div className="min-w-0 flex-1">
            <div className="text-[11px] font-medium text-[var(--text-muted)]">
              {t("starPrompt.repoLabel")}
            </div>
            <div className="truncate font-mono-code text-xs font-medium text-[var(--text-primary)] group-hover:text-[var(--accent)]">
              {HD2MM_GITHUB_URL}
            </div>
          </div>
          <ExternalLink className="h-3.5 w-3.5 shrink-0 text-[var(--text-muted)] transition-colors group-hover:text-[var(--accent)]" />
        </button>

        <div className="flex items-center justify-between gap-2 pt-1">
          {canDismiss ? (
            <Button type="button" variant="ghost" size="sm" onClick={onDismiss}>
              {t("starPrompt.dontShowAgain")}
            </Button>
          ) : (
            <div />
          )}
          <div className="flex items-center gap-2">
            <Button
              type="button"
              variant="ghost"
              size="sm"
              onClick={canDismiss ? onSnooze : onClose}
            >
              {canDismiss ? t("starPrompt.later") : t("common.close")}
            </Button>
            <Button type="button" variant="accent" size="sm" onClick={onStar}>
              <Star className="h-3.5 w-3.5 fill-current" />
              {t("starPrompt.starCta")}
            </Button>
          </div>
        </div>
      </div>
    </Modal>
  );
}
