import { useEffect, useState } from "react";
import { api, type ProviderConnection, type ProviderConnectionInput } from "../../shared/api";
import { Button } from "../../shared/ui/Button";
import { ConfirmDialog } from "../../shared/ui/ConfirmDialog";
import { FormField, SecretTextInput, TextInput } from "../../shared/ui/FormControls";
import { JsonEditor } from "../../shared/ui/JsonEditor";
import { Modal } from "../../shared/ui/Modal";
import { Select } from "../../shared/ui/Select";
import { TitledCard } from "../../shared/ui/TitledCard";
import styles from "./CursorSettings.module.scss";

const emptyInput = (): ProviderConnectionInput => ({
  name: "",
  type: "openai",
  base_url: "",
  use_full_url: false,
  api_key: "",
  custom_headers_enabled: false,
  custom_headers: {},
});

export function ProviderConnectionsCard({ providers, disabled, onChanged }: {
  providers: ProviderConnection[];
  disabled: boolean;
  onChanged: () => void;
}) {
  const [open, setOpen] = useState(false);
  const [editing, setEditing] = useState<ProviderConnection | null>(null);
  const [draft, setDraft] = useState<ProviderConnectionInput>(emptyInput());
  const [headersText, setHeadersText] = useState("{}");
  const [busy, setBusy] = useState(false);
  const [deleting, setDeleting] = useState<ProviderConnection | null>(null);
  const openCreate = () => {
    setOpen(true);
    setEditing(null);
    setDraft(emptyInput());
    setHeadersText("{}");
  };
  const openEdit = (provider: ProviderConnection) => {
    setOpen(true);
    setEditing(provider);
    setDraft({
      name: provider.name,
      type: provider.type,
      base_url: provider.base_url,
      use_full_url: provider.use_full_url,
      api_key: provider.api_key,
      custom_headers_enabled: provider.custom_headers_enabled,
      custom_headers: provider.custom_headers,
    });
    setHeadersText(JSON.stringify(provider.custom_headers, null, 2));
  };
  const save = async () => {
    try {
      setBusy(true);
      const custom_headers = JSON.parse(headersText) as Record<string, string>;
      const input = { ...draft, custom_headers };
      if (editing) await api.updateProvider(editing.provider_id, input);
      else await api.createProvider(input);
      setOpen(false);
      setEditing(null);
      onChanged();
    } catch (cause) {
      window.alert(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusy(false);
    }
  };
  const remove = async () => {
    if (!deleting) return;
    try {
      setBusy(true);
      await api.deleteProvider(deleting.provider_id);
      setDeleting(null);
      onChanged();
    } catch (cause) {
      window.alert(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusy(false);
    }
  };
  useEffect(() => {
    if (!editing) return;
    setHeadersText(JSON.stringify(draft.custom_headers, null, 2));
  }, [draft.custom_headers, editing]);
  return <>
    <TitledCard title={t("供应商连接")} action={<Button size="small" disabled={disabled} onClick={openCreate}>{t("新增供应商")}</Button>}>
      <div className={styles.modelList}>
        {providers.length === 0 && <div className={styles.modelRow}>{t("尚未配置供应商连接")}</div>}
        {providers.map((provider) => <div className={styles.modelRow} key={provider.provider_id}>
          <div className={styles.modelRowName}>
            <strong className={styles.modelRowNameText}>{provider.name}</strong>
            <small className={styles.modelRowModelId}>{provider.type} · {provider.model_count} {t("个模型")}</small>
          </div>
          <Button size="small" disabled={disabled} onClick={() => openEdit(provider)}>{t("编辑")}</Button>
          <Button size="small" disabled={disabled || provider.model_count > 0} onClick={() => setDeleting(provider)}>{t("删除")}</Button>
        </div>)}
      </div>
    </TitledCard>
    <Modal open={open} title={editing ? t("编辑供应商") : t("新增供应商")} busy={busy} onClose={() => setOpen(false)} onSubmit={() => void save()} submitLabel={t("保存")}>
      <div className={styles.editor}>
        <FormField label={t("供应商名称")}><TextInput value={draft.name} onChange={(event) => setDraft({ ...draft, name: event.target.value })} /></FormField>
        <FormField label={t("协议类型")}><Select value={draft.type} ariaLabel={t("协议类型")} options={[{ value: "openai", label: "OpenAI" }, { value: "anthropic", label: "Anthropic" }]} onChange={(type) => setDraft({ ...draft, type: type as ProviderConnectionInput["type"] })} /></FormField>
        <FormField label={t("服务器地址")}><TextInput value={draft.base_url} onChange={(event) => setDraft({ ...draft, base_url: event.target.value })} /></FormField>
        <FormField label="API Key"><SecretTextInput autoComplete="off" value={draft.api_key} onChange={(event) => setDraft({ ...draft, api_key: event.target.value })} /></FormField>
        <FormField label={t("自定义 Headers")}><JsonEditor ariaLabel={t("自定义 Headers")} value={headersText} onChange={setHeadersText} /></FormField>
      </div>
    </Modal>
    <ConfirmDialog open={deleting !== null} title={t("删除供应商")} cancelLabel={t("取消")} confirmLabel={t("删除")} onCancel={() => setDeleting(null)} onConfirm={() => void remove()}>
      <p>{t("供应商仍被模型使用时无法删除。")}</p>
    </ConfirmDialog>
  </>;
}
