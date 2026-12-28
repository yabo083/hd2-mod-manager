import { useEffect, useState } from "react";
import { Check, FolderPlus } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { ModGroup } from "@/lib/api";
import { ACCENT_PRESETS } from "@/lib/theme";
import { cn } from "@/lib/cn";
import { Button, Input, Modal } from "@/components/ui/primitives";

export function GroupEditModal({
  open,
  editingGroup,
  onClose,
  onSubmit,
}: {
  open: boolean;
  editingGroup: ModGroup | null;
  onClose: () => void;
  onSubmit: (name: string, color: string) => Promise<void>;
}) {
  const { t } = useTranslation();
  const [name, setName] = useState("");
  const [color, setColor] = useState("#6b9bb5");
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    if (!open) return;
    if (editingGroup) {
      setName(editingGroup.name);
      setColor(editingGroup.color || "#6b9bb5");
    } else {
      setName("");
      setColor("#6b9bb5");
    }
  }, [open, editingGroup]);

  const handleSave = async () => {
    const trimmed = name.trim();
    if (!trimmed || saving) return;
    setSaving(true);
    try {
      await onSubmit(trimmed, color);
      onClose();
    } catch {
      // Caller already surfaced toast; keep modal open for correction
    } finally {
      setSaving(false);
    }
  };

  return (
    <Modal
      open={open}
      onOpenChange={(v) => {
        if (!v && !saving) onClose();
      }}
      title={editingGroup ? t("groups.editTitle") : t("groups.createTitle")}
      description={t("groups.modalDesc")}
      maxWidth="max-w-md"
    >
      <div className="space-y-4">
        <div className="space-y-1.5">
          <label className="text-[11px] font-medium text-[var(--text-secondary)]">
            {t("groups.nameLabel")}
          </label>
          <Input
            autoFocus
            value={name}
            onChange={(e) => setName(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !e.nativeEvent.isComposing) {
                void handleSave();
              }
            }}
            placeholder={t("groups.namePlaceholder")}
          />
        </div>

        <div className="space-y-2">
          <div className="text-[11px] font-medium text-[var(--text-secondary)]">
            {t("groups.colorLabel")}
          </div>
          <div className="flex flex-wrap items-center gap-2">
            {ACCENT_PRESETS.map((preset) => {
              const selected = color.toLowerCase() === preset.hex.toLowerCase();
              return (
                <button
                  key={preset.id}
                  type="button"
                  title={preset.name}
                  onClick={() => setColor(preset.hex)}
                  className={cn(
                    "relative flex h-7 w-7 items-center justify-center rounded-full border-2 transition-transform cursor-pointer hover:scale-110",
                    selected
                      ? "border-[var(--text-primary)] scale-110"
                      : "border-transparent"
                  )}
                  style={{ backgroundColor: preset.hex }}
                >
                  {selected && <Check className="h-3.5 w-3.5 text-white drop-shadow" />}
                </button>
              );
            })}
          </div>
        </div>

        <div className="flex items-center justify-end gap-2 pt-1">
          <Button variant="ghost" disabled={saving} onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button
            variant="accent"
            disabled={!name.trim() || saving}
            onClick={() => void handleSave()}
          >
            <FolderPlus className="h-3.5 w-3.5" />
            {editingGroup ? t("common.confirm") : t("groups.createBtn")}
          </Button>
        </div>
      </div>
    </Modal>
  );
}
