import type { OptionChoice, OptionGroup } from "@/lib/api";
import { toAssetUrl } from "@/lib/format";
import { cn } from "@/lib/cn";
import { Checkbox } from "@/components/ui/primitives";

function joinModAsset(modDir: string, rel: string | null): string | null {
  if (!rel) return null;
  const sep = modDir.includes("\\") ? "\\" : "/";
  const cleaned = rel.replace(/[\\/]+/g, sep);
  return toAssetUrl(`${modDir}${sep}${cleaned}`);
}

function updateGroupChoice(
  groups: OptionGroup[],
  groupId: string,
  choiceId: string,
  nextSelected: boolean,
  isSingleRadio: boolean
): OptionGroup[] {
  return groups.map((g) => {
    if (g.id === groupId) {
      return {
        ...g,
        choices: g.choices.map((c) => {
          if (isSingleRadio) {
            return { ...c, selected: c.id === choiceId };
          }
          if (c.id === choiceId) {
            return { ...c, selected: nextSelected };
          }
          return c;
        }),
      };
    }
    return {
      ...g,
      choices: g.choices.map((c) =>
        c.children.length > 0
          ? {
              ...c,
              children: updateGroupChoice(
                c.children,
                groupId,
                choiceId,
                nextSelected,
                isSingleRadio
              ),
            }
          : c
      ),
    };
  });
}

export function OptionTree({
  modDir,
  groups,
  onChange,
}: {
  modDir: string;
  groups: OptionGroup[];
  onChange: (nextGroups: OptionGroup[]) => void;
}) {
  if (groups.length === 0) {
    return (
      <div className="rounded-xl border border-[var(--border-hairline)] bg-[var(--surface-card)] px-4 py-8 text-center text-xs text-[var(--text-muted)]">
        该 Mod 无可选差分配置项
      </div>
    );
  }

  const handleToggle = (group: OptionGroup, choice: OptionChoice, checked: boolean) => {
    const useRadio = !group.multiple && group.choices.length > 1;
    const next = updateGroupChoice(groups, group.id, choice.id, checked, useRadio);
    onChange(next);
  };

  const renderGroup = (group: OptionGroup, depth = 0, pathKey = "root") => {
    const useRadio = !group.multiple && group.choices.length > 1;
    return (
      <div
        key={`${pathKey}:${depth}:${group.id}`}
        className={cn(
          "rounded-xl border border-[var(--border-hairline)] bg-[var(--surface-card)] p-3",
          depth > 0 && "mt-2 bg-[var(--surface-subtle)]"
        )}
      >
        <div className="mb-2">
          <div className="text-[13px] font-semibold text-[var(--text-primary)]">
            {group.name || "选项组"}
          </div>
          {group.description.trim() && (
            <div className="mt-0.5 text-[11.5px] text-[var(--text-secondary)]">
              {group.description}
            </div>
          )}
        </div>

        <div className="space-y-1.5">
          {group.choices.map((choice) => {
            const imgUrl = joinModAsset(modDir, choice.image);
            return (
              <div key={choice.id}>
                <label
                  className={cn(
                    "flex items-center gap-2.5 rounded-lg px-2 py-1.5 transition-colors cursor-pointer",
                    choice.selected
                      ? "bg-[var(--surface-selected)]"
                      : "hover:bg-[var(--surface-subtle)]"
                  )}
                >
                  {useRadio ? (
                    <input
                      type="radio"
                      // Scoped by the full tree path so sibling nested single-select groups
                      // with the same group id never share a radio group name.
                      name={`radio-${pathKey}-${group.id}`}
                      checked={choice.selected}
                      onChange={() => handleToggle(group, choice, true)}
                      className="h-4 w-4 accent-[#18181b] dark:accent-[#f5c518] cursor-pointer shrink-0"
                    />
                  ) : (
                    <Checkbox
                      checked={choice.selected}
                      onCheckedChange={(v) => handleToggle(group, choice, v === true)}
                    />
                  )}

                  {imgUrl && (
                    <img
                      src={imgUrl}
                      alt=""
                      className="h-9 w-9 shrink-0 rounded-md object-cover border border-[var(--border-hairline)]"
                    />
                  )}

                  <div className="min-w-0 flex-1">
                    <div className="truncate text-[12.5px] font-medium text-[var(--text-primary)]">
                      {choice.name || choice.id}
                    </div>
                    {choice.description.trim() && (
                      <div className="text-[11px] text-[var(--text-secondary)] line-clamp-2">
                        {choice.description}
                      </div>
                    )}
                  </div>
                </label>

                {choice.selected && choice.children.length > 0 && (
                  <div className="pl-4">
                    {choice.children.map((sub) =>
                      renderGroup(sub, depth + 1, `${pathKey}/${group.id}/${choice.id}`)
                    )}
                  </div>
                )}
              </div>
            );
          })}
        </div>
      </div>
    );
  };

  return <div className="space-y-2.5">{groups.map((g) => renderGroup(g, 0, "root"))}</div>;
}
