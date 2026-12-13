import { useCallback, useEffect, useMemo, useState } from "react";
import { GitCommitHorizontal, Pencil, RotateCcw, Sparkles } from "lucide-react";
import {
  Badge,
  Button,
  Modal,
  ModelSelect,
  SectionCard,
  Textarea,
  notify,
  type ModelSelectOption,
} from "../../components/ui";
import { commitPromptLocale } from "../../i18n/runtime";
import { useI18n } from "../../i18n/store";
import { api, pluginText, type CommitSettingsView } from "../../shared/api";
import { useAppStore } from "../../shared/store/appStore";
import { modelProviderName } from "../../shared/utils/modelProvider";

function errorText(cause: unknown) {
  return cause instanceof Error ? cause.message : String(cause);
}

export function CommitSettingsCard() {
  const { models, plugins } = useAppStore();
  const { locale } = useI18n();
  const [view, setView] = useState<CommitSettingsView | null>(null);
  const [modelDraft, setModelDraft] = useState("");
  const [editing, setEditing] = useState(false);
  const [savingModel, setSavingModel] = useState(false);
  const [promptOpen, setPromptOpen] = useState(false);
  const [promptDraft, setPromptDraft] = useState("");
  const [savingPrompt, setSavingPrompt] = useState(false);

  useEffect(() => {
    let active = true;
    void (async () => {
      try {
        let loaded = await api.commitSettings(locale);
        const promptLocale = commitPromptLocale(locale);
        if (!loaded.prompt.trim() && loaded.prompt_locale !== promptLocale) {
          loaded = await api.setCommitSettings({
            model_id: loaded.model_id,
            prompt: "",
            prompt_locale: promptLocale,
          });
        }
        if (active) {
          setView(loaded);
          setModelDraft(loaded.model_id);
        }
      } catch (cause) {
        if (active) notify.error(errorText(cause));
      }
    })();
    return () => {
      active = false;
    };
  }, [locale]);

  const modelOptions = useMemo(() => {
    const options: ModelSelectOption[] = [
      { value: "", label: t("直连"), group: "Grok Build", brand: "cursor" },
    ];
    const seen = new Set<string>();
    for (const model of models) {
      seen.add(model.model_hash);
      options.push({
        value: model.model_hash,
        label:
          model.display_name && model.display_name !== model.model_id
            ? `${model.display_name}（${model.model_id}）`
            : model.display_name || model.model_id,
        description: model.model_id,
        group: modelProviderName(model),
        modelId: model.model_id,
        baseUrl: model.base_url,
        type: model.type,
      });
    }
    for (const plugin of plugins) {
      for (const provider of plugin.providers) {
        if (!provider.configured) continue;
        const group = pluginText(provider.displayName, locale) || plugin.name;
        for (const model of provider.models.filter((item) => item.enabled)) {
          seen.add(model.id);
          options.push({
            value: model.id,
            label: model.displayName,
            description: model.modelId,
            group,
            modelId: model.modelId,
          });
        }
      }
    }
    if (view?.model_id && !seen.has(view.model_id)) {
      options.push({ value: view.model_id, label: view.model_id, group: "Grok Build", brand: "cursor" });
    }
    return options;
  }, [locale, models, plugins, view]);

  const persist = useCallback(
    async (modelId: string, prompt: string) => {
      if (!view) return null;
      const normalizedPrompt =
        prompt.trim() === view.default_prompt.trim() ? "" : prompt.trim();
      return api.setCommitSettings({
        model_id: modelId,
        prompt: normalizedPrompt,
        prompt_locale: commitPromptLocale(locale),
      });
    },
    [view, locale],
  );

  const editModel = useCallback(() => {
    if (!view) return;
    setModelDraft(view.model_id);
    setEditing(true);
  }, [view]);

  const cancelModelEdit = useCallback(() => {
    setModelDraft(view?.model_id ?? "");
    setEditing(false);
  }, [view]);

  const saveModel = useCallback(async () => {
    if (!view) return;
    setSavingModel(true);
    try {
      const saved = await persist(modelDraft, view.prompt);
      if (saved) {
        setView(saved);
        setModelDraft(saved.model_id);
        setEditing(false);
      }
    } catch (cause) {
      notify.error(errorText(cause));
    } finally {
      setSavingModel(false);
    }
  }, [modelDraft, view, persist]);

  const openPrompt = useCallback(() => {
    if (!view) return;
    setPromptDraft(view.prompt || view.default_prompt);
    setPromptOpen(true);
  }, [view]);

  const savePrompt = useCallback(async () => {
    if (!view) return;
    setSavingPrompt(true);
    try {
      const saved = await persist(view.model_id, promptDraft);
      if (saved) setView(saved);
      setPromptOpen(false);
      notify.success(t("提示词设置已保存"));
    } catch (cause) {
      notify.error(errorText(cause));
    } finally {
      setSavingPrompt(false);
    }
  }, [view, promptDraft, persist]);

  const resetPrompt = useCallback(() => {
    if (!view) return;
    setPromptDraft(view.default_prompt);
  }, [view]);

  const selectedModelLabel =
    modelOptions.find((option) => option.value === view?.model_id)?.label ??
    view?.model_id ??
    t("加载中…");

  const hasCustomPrompt = Boolean(view?.prompt.trim());

  const action = editing ? (
    <div className="flex items-center gap-2">
      <Button variant="ghost" size="sm" disabled={savingModel} onClick={cancelModelEdit}>
        {t("取消")}
      </Button>
      <Button
        variant="primary"
        size="sm"
        loading={savingModel}
        disabled={savingModel}
        onClick={() => void saveModel()}
      >
        {savingModel ? t("保存中…") : t("保存")}
      </Button>
    </div>
  ) : (
    <div className="flex items-center gap-2">
      <Button variant="secondary" size="sm" disabled={!view} onClick={openPrompt}>
        <Sparkles className="h-3.5 w-3.5" />
        <span>{t("提示词设置")}</span>
      </Button>
      <Button variant="secondary" size="sm" disabled={!view} onClick={editModel}>
        <Pencil className="h-3.5 w-3.5" />
        <span>{t("编辑")}</span>
      </Button>
    </div>
  );

  return (
    <>
      <SectionCard
        icon={<GitCommitHorizontal className="h-4 w-4" />}
        title={t("Commit 提交代码模型设置")}
        action={action}
      >
        <div className="divide-y divide-border-subtle">
          <div className="flex flex-col gap-2 py-2.5 first:pt-0 sm:flex-row sm:items-center sm:justify-between">
            <span className="text-[13px] font-medium text-primary">{t("生成模型")}</span>
            {editing ? (
              <div className="w-full sm:w-80">
                <ModelSelect
                  value={modelDraft}
                  options={modelOptions}
                  disabled={savingModel}
                  ariaLabel={t("生成模型")}
                  onChange={setModelDraft}
                />
              </div>
            ) : (
              <span className="truncate text-xs text-secondary">{selectedModelLabel}</span>
            )}
          </div>
          <div className="flex items-center justify-between gap-4 py-2.5 last:pb-0">
            <span className="text-[13px] font-medium text-primary">{t("提交信息提示词")}</span>
            {view ? (
              <Badge variant={hasCustomPrompt ? "accent" : "neutral"} size="sm">
                {hasCustomPrompt ? t("自定义") : t("默认")}
              </Badge>
            ) : (
              <span className="text-xs text-subtle">{t("加载中…")}</span>
            )}
          </div>
        </div>
      </SectionCard>

      <Modal
        open={promptOpen}
        onOpenChange={setPromptOpen}
        title={t("提示词设置")}
        size="lg"
        preventClose={savingPrompt}
        footer={
          <>
            <Button
              variant="secondary"
              size="sm"
              disabled={savingPrompt}
              onClick={resetPrompt}
              className="mr-auto"
            >
              <RotateCcw className="h-3.5 w-3.5" />
              <span>{t("恢复默认")}</span>
            </Button>
            <Button
              variant="ghost"
              size="sm"
              disabled={savingPrompt}
              onClick={() => setPromptOpen(false)}
            >
              {t("取消")}
            </Button>
            <Button
              variant="primary"
              size="sm"
              loading={savingPrompt}
              disabled={savingPrompt}
              onClick={() => void savePrompt()}
            >
              {savingPrompt ? t("保存中…") : t("保存")}
            </Button>
          </>
        }
      >
        <Textarea
          mono
          rows={14}
          value={promptDraft}
          spellCheck={false}
          aria-label={t("提交信息提示词")}
          onChange={(event) => setPromptDraft(event.target.value)}
          className="min-h-[320px] leading-relaxed"
        />
      </Modal>
    </>
  );
}
