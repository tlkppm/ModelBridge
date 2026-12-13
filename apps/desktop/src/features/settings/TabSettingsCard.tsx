import { Pencil, Waypoints } from "lucide-react";
import {
  Badge,
  Button,
  FormField,
  Input,
  SectionCard,
  Select,
} from "../../components/ui";
import type { TabMode, TabSettings } from "../../shared/api";

export function TabSettingsCard({
  settings,
  draft,
  editing,
  saving,
  onDraftChange,
  onEdit,
  onCancel,
  onSave,
}: {
  settings: TabSettings | null;
  draft: TabSettings;
  editing: boolean;
  saving: boolean;
  onDraftChange: (settings: TabSettings) => void;
  onEdit: () => void;
  onCancel: () => void;
  onSave: () => void;
}) {
  const modeLabel = (mode: TabMode) => (mode === "direct" ? t("直连") : t("自定义"));

  const action = editing ? (
    <div className="flex items-center gap-2">
      <Button variant="ghost" size="sm" disabled={saving} onClick={onCancel}>
        {t("取消")}
      </Button>
      <Button variant="primary" size="sm" loading={saving} disabled={saving} onClick={onSave}>
        {saving ? t("保存中…") : t("保存")}
      </Button>
    </div>
  ) : (
    <Button variant="secondary" size="sm" disabled={!settings} onClick={onEdit}>
      <Pencil className="h-3.5 w-3.5" />
      <span>{t("编辑")}</span>
    </Button>
  );

  return (
    <SectionCard
      icon={<Waypoints className="h-4 w-4" />}
      title={t("TAB 设置")}
      description={t("控制 Grok Build TAB 相关接口的连接方式。")}
      action={action}
    >
      {editing ? (
        <div className="space-y-4">
          <FormField label={t("TAB 选择")}>
            <Select
              value={draft.mode}
              ariaLabel={t("TAB 选择")}
              disabled={saving}
              options={[
                { value: "direct", label: t("直连") },
                { value: "custom", label: t("自定义") },
              ]}
              onValueChange={(mode) =>
                onDraftChange({ ...draft, mode: mode as TabMode })
              }
            />
          </FormField>

          {draft.mode === "custom" && (
            <FormField
              label={t("TAB 服务地址")}
              hint={t("原接口路径会追加到此服务地址。")}
            >
              <Input
                mono
                value={draft.address}
                disabled={saving}
                spellCheck={false}
                placeholder="https://tab.leokun.cn"
                aria-label={t("TAB 服务地址")}
                onChange={(event) =>
                  onDraftChange({ ...draft, address: event.target.value })
                }
                onKeyDown={(event) => {
                  if (event.key === "Enter") onSave();
                }}
              />
            </FormField>
          )}
        </div>
      ) : (
        <div className="divide-y divide-border-subtle">
          <div className="flex items-center justify-between gap-4 py-2.5 first:pt-0 last:pb-0">
            <span className="text-[13px] font-medium text-primary">{t("TAB 选择")}</span>
            {settings ? (
              <Badge variant={settings.mode === "custom" ? "accent" : "neutral"} size="sm">
                {modeLabel(settings.mode)}
              </Badge>
            ) : (
              <span className="text-xs text-subtle">{t("加载中…")}</span>
            )}
          </div>

          {settings?.mode === "custom" && (
            <div className="flex items-center justify-between gap-4 py-2.5 last:pb-0">
              <span className="text-[13px] font-medium text-primary">{t("TAB 服务地址")}</span>
              <span className="truncate font-mono text-xs text-secondary">
                {settings.address}
              </span>
            </div>
          )}
        </div>
      )}
    </SectionCard>
  );
}
