import { Network, Pencil } from "lucide-react";
import {
  Badge,
  Button,
  Checkbox,
  FormField,
  Input,
  SecretInput,
  SectionCard,
  Select,
} from "../../components/ui";
import type { ProxySettings, ProxySettingsInput } from "../../shared/api";

export function ProxySettingsCard({
  settings,
  draft,
  editing,
  saving,
  onDraftChange,
  onEdit,
  onCancel,
  onSave,
}: {
  settings: ProxySettings | null;
  draft: ProxySettingsInput;
  editing: boolean;
  saving: boolean;
  onDraftChange: (draft: ProxySettingsInput) => void;
  onEdit: () => void;
  onCancel: () => void;
  onSave: () => void;
}) {
  const custom = draft.mode === "custom";
  const modeLabel = (mode: ProxySettingsInput["mode"]) =>
    mode === "default" ? t("默认") : t("自定义");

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
      icon={<Network className="h-4 w-4" />}
      title={t("代理设置")}
      action={action}
    >
      {editing ? (
        <div className="space-y-4">
          <FormField label={t("代理方式")}>
            <Select
              ariaLabel={t("代理方式")}
              value={draft.mode}
              disabled={saving}
              options={[
                { value: "default", label: t("默认") },
                { value: "custom", label: t("自定义") },
              ]}
              onValueChange={(mode) =>
                onDraftChange({ ...draft, mode: mode as ProxySettingsInput["mode"] })
              }
            />
          </FormField>

          {custom && (
            <div className="space-y-4 rounded-lg border border-border-subtle bg-muted/45 p-4">
              <FormField label={t("代理地址")}>
                <Input
                  mono
                  value={draft.address}
                  disabled={saving}
                  spellCheck={false}
                  placeholder="http://127.0.0.1:7890"
                  onChange={(event) =>
                    onDraftChange({ ...draft, address: event.target.value })
                  }
                />
              </FormField>

              <Checkbox
                checked={draft.auth_enabled}
                disabled={saving}
                label={t("代理需要认证")}
                onCheckedChange={(auth_enabled) =>
                  onDraftChange({ ...draft, auth_enabled })
                }
              />

              {draft.auth_enabled && (
                <div className="grid gap-4 sm:grid-cols-2">
                  <FormField label={t("用户名")}>
                    <Input
                      value={draft.username}
                      disabled={saving}
                      autoComplete="off"
                      onChange={(event) =>
                        onDraftChange({ ...draft, username: event.target.value })
                      }
                    />
                  </FormField>
                  <FormField label={t("密码")}>
                    <SecretInput
                      value={draft.password ?? ""}
                      disabled={saving}
                      autoComplete="new-password"
                      placeholder={
                        settings?.has_password ? t("留空表示保留当前密码") : ""
                      }
                      onChange={(event) =>
                        onDraftChange({ ...draft, password: event.target.value })
                      }
                    />
                  </FormField>
                </div>
              )}
            </div>
          )}
        </div>
      ) : (
        <div className="divide-y divide-border-subtle">
          <div className="flex items-center justify-between gap-4 py-2.5 first:pt-0 last:pb-0">
            <span className="text-[13px] font-medium text-primary">{t("代理方式")}</span>
            {settings ? (
              <Badge variant={settings.mode === "custom" ? "accent" : "neutral"} size="sm">
                {modeLabel(settings.mode)}
              </Badge>
            ) : (
              <span className="text-xs text-subtle">{t("加载中…")}</span>
            )}
          </div>

          {settings?.mode === "custom" && (
            <>
              <div className="flex items-center justify-between gap-4 py-2.5">
                <span className="text-[13px] font-medium text-primary">{t("代理地址")}</span>
                <span className="truncate font-mono text-xs text-secondary">
                  {settings.address}
                </span>
              </div>
              <div className="flex items-center justify-between gap-4 py-2.5">
                <span className="text-[13px] font-medium text-primary">{t("认证")}</span>
                <Badge variant={settings.auth_enabled ? "success" : "neutral"} size="sm">
                  {settings.auth_enabled ? t("已启用") : t("未启用")}
                </Badge>
              </div>
              {settings.auth_enabled && (
                <>
                  <div className="flex items-center justify-between gap-4 py-2.5">
                    <span className="text-[13px] font-medium text-primary">{t("用户名")}</span>
                    <span className="font-mono text-xs text-secondary">
                      {settings.username || "-"}
                    </span>
                  </div>
                  <div className="flex items-center justify-between gap-4 py-2.5 last:pb-0">
                    <span className="text-[13px] font-medium text-primary">{t("密码")}</span>
                    <Badge variant={settings.has_password ? "success" : "neutral"} size="sm">
                      {settings.has_password ? t("已设置") : t("未设置")}
                    </Badge>
                  </div>
                </>
              )}
            </>
          )}
        </div>
      )}
    </SectionCard>
  );
}
