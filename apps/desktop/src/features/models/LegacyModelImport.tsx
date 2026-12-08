import { useState, type ReactNode } from "react";
import { FileCode2, Info } from "lucide-react";
import { useI18n } from "../../i18n/store";
import { api, type LegacyModelImportPreview } from "../../shared/api";
import { appStore } from "../../shared/store/appStore";
import { Badge, ConfirmDialog, notify } from "../../components/ui";

export function LegacyModelImport({
  children,
}: {
  children: (state: { busy: boolean; previewing: boolean; open: () => void }) => ReactNode;
}) {
  useI18n();
  const [preview, setPreview] = useState<LegacyModelImportPreview | null>(null);
  const [previewing, setPreviewing] = useState(false);
  const [importing, setImporting] = useState(false);

  const open = async () => {
    try {
      setPreviewing(true);
      setPreview(await api.previewV0049Models());
    } catch (cause) {
      notify.error(errorText(cause));
    } finally {
      setPreviewing(false);
    }
  };

  const confirm = async () => {
    try {
      setImporting(true);
      const result = await appStore.importV0049Models();
      if (!result) return;
      setPreview(null);
      if (result.imported > 0) {
        notify.success(
          t("导入完成：新增 {imported} 个模型，跳过 {skipped} 个已存在模型", {
            imported: result.imported,
            skipped: result.skipped,
          }),
        );
      } else {
        notify.info(
          t("配置中的 {count} 个模型均已存在，无需重复导入", { count: result.skipped }),
        );
      }
    } catch (cause) {
      notify.error(errorText(cause));
    } finally {
      setImporting(false);
    }
  };

  return (
    <>
      {children({
        busy: previewing || importing,
        previewing,
        open: () => void open(),
      })}
      <ConfirmDialog
        open={preview !== null}
        title={t("确认导入旧版模型配置")}
        description={t("检测到 v0.0.49 旧版配置文件，请核对将要导入的模型列表。")}
        size="lg"
        busy={importing}
        confirmDisabled={preview !== null && preview.total === 0}
        cancelLabel={t("取消")}
        confirmLabel={t("确认导入")}
        onCancel={() => setPreview(null)}
        onConfirm={() => void confirm()}
      >
        {preview && (
          <div className="space-y-4">
            <div className="rounded-xl border border-border-default bg-muted/70 px-3.5 py-2.5">
              <div className="mb-1 flex items-center gap-1.5 text-[11px] font-medium text-secondary">
                <FileCode2 className="h-3.5 w-3.5 text-subtle" />
                <span>{t("配置文件")}</span>
              </div>
              <code className="block break-all font-mono text-xs text-primary select-all">
                {preview.source}
              </code>
            </div>

            <div className="grid grid-cols-3 gap-2.5">
              <div className="rounded-xl border border-border-default bg-surface px-3.5 py-3">
                <div className="text-[11px] text-secondary">{t("配置模型")}</div>
                <div className="mt-1 flex items-center gap-2">
                  <span className="text-lg font-semibold tabular-nums text-primary">
                    {preview.total}
                  </span>
                  <Badge variant="neutral">{t("总计")}</Badge>
                </div>
              </div>
              <div className="rounded-xl border border-success/25 bg-success-soft/40 px-3.5 py-3">
                <div className="text-[11px] text-secondary">{t("将新增")}</div>
                <div className="mt-1 flex items-center gap-2">
                  <span className="text-lg font-semibold tabular-nums text-success">
                    {preview.new_models}
                  </span>
                  <Badge variant="success">{t("新增")}</Badge>
                </div>
              </div>
              <div className="rounded-xl border border-border-default bg-surface px-3.5 py-3">
                <div className="text-[11px] text-secondary">{t("已存在")}</div>
                <div className="mt-1 flex items-center gap-2">
                  <span className="text-lg font-semibold tabular-nums text-secondary">
                    {preview.existing_models}
                  </span>
                  <Badge variant="outline">{t("跳过")}</Badge>
                </div>
              </div>
            </div>

            <div className="max-h-64 overflow-y-auto rounded-xl border border-border-default bg-surface divide-y divide-border-subtle">
              {preview.models.length === 0 ? (
                <div className="px-4 py-8 text-center text-xs text-subtle">
                  {t("配置文件中没有可导入的模型")}
                </div>
              ) : (
                preview.models.map((model) => (
                  <div
                    key={model.model_hash}
                    className="flex items-center justify-between gap-3 px-3.5 py-2.5"
                  >
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-2">
                        <span className="truncate text-xs font-semibold text-primary">
                          {model.display_name}
                        </span>
                        <Badge variant={model.type === "anthropic" ? "warning" : "accent"}>
                          {model.type === "anthropic" ? "Anthropic" : "OpenAI"}
                        </Badge>
                      </div>
                      <div className="mt-0.5 truncate font-mono text-[11px] text-secondary">
                        {model.model_id}
                      </div>
                    </div>
                    <Badge variant={model.existing ? "neutral" : "success"}>
                      {model.existing ? t("已存在，跳过") : t("新增")}
                    </Badge>
                  </div>
                ))
              )}
            </div>

            <div className="flex items-start gap-2 text-xs text-subtle">
              <Info className="mt-0.5 h-3.5 w-3.5 shrink-0" />
              <span>{t("重复导入相同配置不会创建重复模型；已经存在的模型会自动跳过。")}</span>
            </div>
          </div>
        )}
      </ConfirmDialog>
    </>
  );
}

function errorText(cause: unknown) {
  return cause instanceof Error ? cause.message : String(cause);
}
