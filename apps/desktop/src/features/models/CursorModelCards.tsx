import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import Sortable from "sortablejs";
import {
  Building2,
  ChevronDown,
  ChevronRight,
  Copy,
  Cpu,
  Globe,
  GripVertical,
  Link2,
  MoreHorizontal,
  Pencil,
  Play,
  Settings2,
  Sparkles,
  Square,
  Trash2,
} from "lucide-react";
import type { Model, PluginModelDescriptor, ProviderConnection } from "../../shared/api";
import { modelPresets, presetEndpoint, trimTrailingSlash } from "../../shared/utils/modelPresets";
import { modelProviderName } from "../../shared/utils/modelProvider";
import { cn } from "../../shared/lib/cn";
import {
  Badge,
  Button,
  Card,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  Tooltip,
} from "../../components/ui";
import { CursorModelTestResult, type CursorModelTestState } from "./CursorModelTestResult";

export type CursorModelGrouping = "flat" | "provider" | "type";

export type CursorModelGroup = {
  key: string;
  label: string;
  kind: "provider" | "openai" | "anthropic";
  models: Model[];
};

type CursorModelCardsProps = {
  models: Model[];
  pluginModels: PluginModelDescriptor[];
  providers?: ProviderConnection[];
  grouping: CursorModelGrouping;
  disabled: boolean;
  testingModelHashes: Set<string>;
  testResults: Map<string, CursorModelTestState>;
  onTest: (model: Model) => void;
  onEdit: (model: Model) => void;
  onDuplicate: (model: Model) => void;
  onDelete: (model: Model) => void;
  onTestPluginModel: (model: PluginModelDescriptor) => void;
  onReorder: (modelHashes: string[]) => void;
  onGroupSettings: (group: CursorModelGroup) => void;
};

type ModelGridProps = {
  models: Model[];
  sortable: boolean;
  disabled: boolean;
  providerNamesById: Map<string, string>;
  providerGroupsByKey: Map<string, CursorModelGroup>;
  testingModelHashes: Set<string>;
  testResults: Map<string, CursorModelTestState>;
  onTest: (model: Model) => void;
  onEdit: (model: Model) => void;
  onDuplicate: (model: Model) => void;
  onDelete: (model: Model) => void;
  onReorder: (modelHashes: string[]) => void;
  onGroupSettings: (group: CursorModelGroup) => void;
};

export function cursorModelGroups(
  models: Model[],
  grouping: Exclude<CursorModelGrouping, "flat">,
): CursorModelGroup[] {
  const groups = new Map<string, CursorModelGroup>();
  for (const model of models) {
    const descriptor = grouping === "provider" ? providerGroup(model) : typeGroup(model);
    const group = groups.get(descriptor.key);
    if (group) {
      group.models.push(model);
    } else {
      groups.set(descriptor.key, { ...descriptor, models: [model] });
    }
  }
  return [...groups.values()];
}

export function CursorModelCards(props: CursorModelCardsProps) {
  const providerNamesById = useMemo(
    () =>
      new Map(
        (props.providers ?? []).map((provider) => [provider.provider_id, provider.name]),
      ),
    [props.providers],
  );

  const providerGroupsByKey = useMemo(() => {
    const map = new Map<string, CursorModelGroup>();
    for (const group of cursorModelGroups(props.models, "provider")) {
      map.set(group.key, group);
    }
    return map;
  }, [props.models]);

  const builtins =
    props.grouping === "flat" ? (
      <ModelGrid
        models={props.models}
        sortable
        disabled={props.disabled}
        providerNamesById={providerNamesById}
        providerGroupsByKey={providerGroupsByKey}
        testingModelHashes={props.testingModelHashes}
        testResults={props.testResults}
        onTest={props.onTest}
        onEdit={props.onEdit}
        onDuplicate={props.onDuplicate}
        onDelete={props.onDelete}
        onReorder={props.onReorder}
        onGroupSettings={props.onGroupSettings}
      />
    ) : (
      <div className="flex flex-col gap-4">
        {cursorModelGroups(props.models, props.grouping).map((group) => (
          <CollapsibleGroup
            key={`${props.grouping}:${group.key}`}
            label={group.label}
            count={group.models.length}
            icon={groupIcon(group.kind)}
            defaultOpen
            onSettings={
              props.grouping === "provider" ? () => props.onGroupSettings(group) : undefined
            }
          >
            {group.models.map((model) => {
              const targetGroup = providerGroupsByKey.get(modelProviderName(model));
              return (
                <ModelListRow
                  key={model.model_hash}
                  model={model}
                  linkedProviderName={
                    model.provider_id ? providerNamesById.get(model.provider_id) : undefined
                  }
                  disabled={props.disabled}
                  testing={props.testingModelHashes.has(model.model_hash)}
                  result={props.testResults.get(model.model_hash)}
                  onTest={() => props.onTest(model)}
                  onEdit={() => props.onEdit(model)}
                  onDuplicate={() => props.onDuplicate(model)}
                  onDelete={() => props.onDelete(model)}
                  onGroupSettings={
                    targetGroup ? () => props.onGroupSettings(targetGroup) : undefined
                  }
                />
              );
            })}
          </CollapsibleGroup>
        ))}
      </div>
    );

  const plugins = pluginGroups(props.pluginModels);

  return (
    <div className="flex flex-col gap-5">
      {builtins}
      {plugins.map((group) => (
        <CollapsibleGroup
          key={`${props.grouping}:plugin:${group.pluginId}`}
          label={group.pluginName}
          count={group.models.length}
          icon={
            group.icon ? (
              <img src={group.icon} alt="" className="h-4 w-4 rounded-sm object-contain" />
            ) : (
              <Cpu className="h-4 w-4 text-secondary" />
            )
          }
          defaultOpen={props.grouping === "flat"}
        >
          {group.models.map((model) => (
            <PluginModelRow
              key={model.id}
              model={model}
              disabled={props.disabled}
              testing={props.testingModelHashes.has(model.id)}
              result={props.testResults.get(model.id)}
              onTest={() => props.onTestPluginModel(model)}
            />
          ))}
        </CollapsibleGroup>
      ))}
    </div>
  );
}

function groupIcon(kind: CursorModelGroup["kind"]) {
  if (kind === "anthropic") return <Sparkles className="h-4 w-4 text-warning" />;
  if (kind === "openai") return <Cpu className="h-4 w-4 text-accent" />;
  return <Building2 className="h-4 w-4 text-secondary" />;
}

function pluginGroups(models: PluginModelDescriptor[]) {
  const groups: {
    pluginId: string;
    pluginName: string;
    icon: string;
    models: PluginModelDescriptor[];
  }[] = [];
  for (const model of models) {
    let group = groups.find((candidate) => candidate.pluginId === model.pluginId);
    if (!group) {
      group = {
        pluginId: model.pluginId,
        pluginName: model.pluginName,
        icon: model.icon,
        models: [],
      };
      groups.push(group);
    }
    group.models.push(model);
  }
  return groups;
}

function CollapsibleGroup({
  label,
  count,
  icon,
  defaultOpen = true,
  onSettings,
  children,
}: {
  label: string;
  count: number;
  icon: ReactNode;
  defaultOpen?: boolean;
  onSettings?: () => void;
  children: ReactNode;
}) {
  const [open, setOpen] = useState(defaultOpen);

  return (
    <Card className="overflow-hidden">
      <div
        className={cn(
          "flex items-center justify-between gap-2 px-4 py-3 transition-colors hover:bg-hover/35",
          open && "border-b border-border-subtle",
        )}
      >
        <button
          type="button"
          aria-expanded={open}
          onClick={() => setOpen((current) => !current)}
          className="flex min-w-0 flex-1 items-center gap-2.5 text-left outline-none"
        >
          <span className="flex h-5 w-5 shrink-0 items-center justify-center text-subtle">
            {open ? (
              <ChevronDown className="h-4 w-4" />
            ) : (
              <ChevronRight className="h-4 w-4" />
            )}
          </span>
          <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg bg-muted">
            {icon}
          </span>
          <span className="truncate text-[13.5px] font-semibold text-primary">{label}</span>
          <Badge variant="neutral">{t("{count} 个模型", { count })}</Badge>
        </button>
        {onSettings && (
          <Button variant="ghost" size="xs" onClick={onSettings}>
            <Settings2 className="h-3.5 w-3.5" />
            <span>{t("分组设置")}</span>
          </Button>
        )}
      </div>
      {open && <div className="divide-y divide-border-subtle">{children}</div>}
    </Card>
  );
}

function ModelActionMenu({
  disabled,
  testing,
  onTest,
  onEdit,
  onDuplicate,
  onDelete,
  onGroupSettings,
}: {
  disabled: boolean;
  testing: boolean;
  onTest: () => void;
  onEdit: () => void;
  onDuplicate: () => void;
  onDelete: () => void;
  onGroupSettings?: () => void;
}) {
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button
          variant="ghost"
          size="icon-sm"
          aria-label={t("更多操作")}
          className="text-subtle hover:text-primary"
        >
          <MoreHorizontal className="h-4 w-4" />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end">
        <DropdownMenuItem disabled={disabled && !testing} onSelect={onTest}>
          {testing ? (
            <Square className="h-3.5 w-3.5 text-danger" />
          ) : (
            <Play className="h-3.5 w-3.5 text-accent" />
          )}
          <span>{testing ? t("取消测试") : t("测试连通性")}</span>
        </DropdownMenuItem>
        <DropdownMenuItem disabled={disabled} onSelect={onEdit}>
          <Pencil className="h-3.5 w-3.5" />
          <span>{t("编辑")}</span>
        </DropdownMenuItem>
        <DropdownMenuItem disabled={disabled} onSelect={onDuplicate}>
          <Copy className="h-3.5 w-3.5" />
          <span>{t("复制")}</span>
        </DropdownMenuItem>
        {onGroupSettings && (
          <DropdownMenuItem disabled={disabled} onSelect={onGroupSettings}>
            <Settings2 className="h-3.5 w-3.5" />
            <span>{t("分组设置")}</span>
          </DropdownMenuItem>
        )}
        <DropdownMenuSeparator />
        <DropdownMenuItem danger disabled={disabled} onSelect={onDelete}>
          <Trash2 className="h-3.5 w-3.5" />
          <span>{t("删除")}</span>
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

function ModelListRow({
  model,
  linkedProviderName,
  disabled,
  testing,
  result,
  onTest,
  onEdit,
  onDuplicate,
  onDelete,
  onGroupSettings,
}: {
  model: Model;
  linkedProviderName?: string;
  disabled: boolean;
  testing: boolean;
  result: CursorModelTestState | undefined;
  onTest: () => void;
  onEdit: () => void;
  onDuplicate: () => void;
  onDelete: () => void;
  onGroupSettings?: () => void;
}) {
  const presetIcon = findPresetIcon(model);
  const maxOutput = maxOutputTokens(model);
  const fullAddress = resolvedEndpointUrl(model);

  return (
    <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-3 transition-colors hover:bg-hover/35">
      <div className="flex min-w-0 flex-1 items-center gap-3">
        <ModelAvatar type={model.type} iconSrc={presetIcon} />
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-2">
            <span className="truncate text-[13px] font-semibold text-primary">
              {model.display_name}
            </span>
            <Badge variant={model.type === "anthropic" ? "warning" : "accent"}>
              {model.type === "anthropic" ? "Anthropic" : "OpenAI"}
            </Badge>
            {model.type === "openai" && !model.use_full_url && (
              <Badge variant="outline">
                {model.openai_endpoint === "/v1/chat/completions" ? "Chat" : "Responses"}
              </Badge>
            )}
            {model.use_full_url && <Badge variant="outline">{t("完整 URL")}</Badge>}
            {linkedProviderName && (
              <Badge variant="neutral">
                <Link2 className="h-2.5 w-2.5" />
                <span>{linkedProviderName}</span>
              </Badge>
            )}
            {model.context_window_tokens !== null && (
              <Badge variant="neutral">
                {t("上下文 {value}", { value: formatTokenCount(model.context_window_tokens) })}
              </Badge>
            )}
            {maxOutput !== null && (
              <Badge variant="neutral">
                {t("输出 {value}", { value: formatTokenCount(maxOutput) })}
              </Badge>
            )}
          </div>
          <div className="mt-0.5 flex flex-wrap items-center gap-2 text-[11.5px] text-secondary">
            <span className="truncate font-mono">{model.model_id}</span>
            <span className="h-3 w-px bg-border-default" />
            <Tooltip content={fullAddress} align="start">
              <span className="truncate font-mono text-subtle">{compactAddress(model)}</span>
            </Tooltip>
          </div>
        </div>
      </div>

      <div className="flex shrink-0 flex-wrap items-center gap-2">
        <CursorModelTestResult compact state={result} testing={testing} />
        <Button
          variant={testing ? "danger-ghost" : "secondary"}
          size="xs"
          disabled={disabled && !testing}
          onClick={onTest}
        >
          {testing ? <Square className="h-3 w-3" /> : <Play className="h-3 w-3" />}
          <span>{testing ? t("取消测试") : t("测试")}</span>
        </Button>
        <Button variant="ghost" size="xs" disabled={disabled} onClick={onEdit}>
          <Pencil className="h-3 w-3" />
          <span>{t("编辑")}</span>
        </Button>
        <ModelActionMenu
          disabled={disabled}
          testing={testing}
          onTest={onTest}
          onEdit={onEdit}
          onDuplicate={onDuplicate}
          onDelete={onDelete}
          onGroupSettings={onGroupSettings}
        />
      </div>
    </div>
  );
}

function PluginModelRow({
  model,
  disabled,
  testing,
  result,
  onTest,
}: {
  model: PluginModelDescriptor;
  disabled: boolean;
  testing: boolean;
  result: CursorModelTestState | undefined;
  onTest: () => void;
}) {
  return (
    <div className="flex flex-wrap items-center justify-between gap-3 px-4 py-3 transition-colors hover:bg-hover/35">
      <div className="min-w-0 flex-1">
        <div className="truncate text-[13px] font-semibold text-primary">
          {model.displayName}
        </div>
        <div className="mt-0.5 truncate font-mono text-[11.5px] text-secondary">
          {model.modelId}
        </div>
      </div>
      <div className="flex shrink-0 items-center gap-2">
        <CursorModelTestResult compact state={result} testing={testing} />
        <Button
          variant={testing ? "danger-ghost" : "secondary"}
          size="xs"
          disabled={disabled && !testing}
          onClick={onTest}
        >
          {testing ? <Square className="h-3 w-3" /> : <Play className="h-3 w-3" />}
          <span>{testing ? t("取消测试") : t("测试")}</span>
        </Button>
      </div>
    </div>
  );
}

function ModelGrid({
  models,
  sortable,
  disabled,
  providerNamesById,
  providerGroupsByKey,
  testingModelHashes,
  testResults,
  onTest,
  onEdit,
  onDuplicate,
  onDelete,
  onReorder,
  onGroupSettings,
}: ModelGridProps) {
  const sortableEnabled = sortable && models.length > 1;
  const gridRef = useRef<HTMLDivElement>(null);
  const sortableRef = useRef<Sortable | null>(null);
  const currentModelsRef = useRef(models);
  const reorderRef = useRef(onReorder);
  currentModelsRef.current = models;
  reorderRef.current = onReorder;

  useEffect(() => {
    if (!sortableEnabled || !gridRef.current) return;
    sortableRef.current = Sortable.create(gridRef.current, {
      animation: 160,
      dataIdAttr: "data-model-hash",
      draggable: "[data-sortable-card='true']",
      handle: "[data-sortable-handle='true']",
      ghostClass: "opacity-35",
      chosenClass: "scale-[1.01]",
      dragClass: "shadow-2xl",
      forceFallback: true,
      fallbackOnBody: true,
      fallbackTolerance: 3,
      onEnd: (event) => {
        const oldIndex = event.oldDraggableIndex ?? event.oldIndex;
        const newIndex = event.newDraggableIndex ?? event.newIndex;
        if (
          typeof oldIndex !== "number" ||
          typeof newIndex !== "number" ||
          oldIndex === newIndex
        ) {
          sortableRef.current?.sort(
            currentModelsRef.current.map((model) => model.model_hash),
            false,
          );
          return;
        }
        const reordered = currentModelsRef.current.slice();
        const [moved] = reordered.splice(oldIndex, 1);
        if (!moved || newIndex < 0 || newIndex > reordered.length) {
          sortableRef.current?.sort(
            currentModelsRef.current.map((model) => model.model_hash),
            false,
          );
          return;
        }
        reordered.splice(newIndex, 0, moved);
        reorderRef.current(reordered.map((model) => model.model_hash));
      },
    });
    return () => {
      sortableRef.current?.destroy();
      sortableRef.current = null;
    };
  }, [sortableEnabled]);

  useEffect(() => {
    sortableRef.current?.option("disabled", disabled);
    sortableRef.current?.sort(
      models.map((model) => model.model_hash),
      false,
    );
  }, [disabled, models]);

  return (
    <div ref={gridRef} className="grid grid-cols-1 gap-4 md:grid-cols-2 xl:grid-cols-3">
      {models.map((model) => {
        const result = testResults.get(model.model_hash);
        const testing = testingModelHashes.has(model.model_hash);
        const presetIcon = findPresetIcon(model);
        const maxOutput = maxOutputTokens(model);
        const providerLabel = modelProviderName(model);
        const linkedProviderName = model.provider_id
          ? providerNamesById.get(model.provider_id)
          : undefined;
        const targetGroup = providerGroupsByKey.get(providerLabel);
        const endpointLabel = endpointBadgeLabel(model);
        const fullAddress = resolvedEndpointUrl(model);

        return (
          <Card
            key={model.model_hash}
            data-model-hash={model.model_hash}
            data-sortable-card="true"
            className={cn(
              "group flex flex-col justify-between gap-3.5 p-4 transition-all duration-150",
              "hover:border-border-strong",
            )}
          >
            <div className="space-y-3">
              <div className="flex items-start justify-between gap-2">
                <div className="flex min-w-0 flex-1 items-start gap-2.5">
                  {sortableEnabled && (
                    <Tooltip content={t("拖动排序")}>
                      <button
                        type="button"
                        data-sortable-handle="true"
                        disabled={disabled}
                        aria-label={t("拖动排序")}
                        onClick={(event) => event.stopPropagation()}
                        className="-ml-1 mt-0.5 flex h-7 w-5 shrink-0 cursor-grab items-center justify-center rounded text-subtle/70 transition-colors hover:bg-hover hover:text-primary active:cursor-grabbing disabled:cursor-not-allowed disabled:opacity-40"
                      >
                        <GripVertical className="h-3.5 w-3.5" />
                      </button>
                    </Tooltip>
                  )}
                  <ModelAvatar type={model.type} iconSrc={presetIcon} />
                  <div className="min-w-0 flex-1">
                    <div
                      className="truncate text-[14px] font-semibold leading-5 text-primary"
                      title={model.display_name}
                    >
                      {model.display_name}
                    </div>
                    <div
                      className="mt-0.5 truncate font-mono text-[11.5px] text-secondary"
                      title={model.model_id}
                    >
                      {model.model_id}
                    </div>
                  </div>
                </div>
                <div className="flex shrink-0 items-center gap-1">
                  <Badge variant={model.type === "anthropic" ? "warning" : "accent"}>
                    {model.type === "anthropic" ? "Anthropic" : "OpenAI"}
                  </Badge>
                  <ModelActionMenu
                    disabled={disabled}
                    testing={testing}
                    onTest={() => onTest(model)}
                    onEdit={() => onEdit(model)}
                    onDuplicate={() => onDuplicate(model)}
                    onDelete={() => onDelete(model)}
                    onGroupSettings={
                      targetGroup ? () => onGroupSettings(targetGroup) : undefined
                    }
                  />
                </div>
              </div>

              <div className="space-y-2">
                <Tooltip content={fullAddress} align="start" className="max-w-sm break-all font-mono text-[11px]">
                  <div className="flex items-center gap-1.5 rounded-lg bg-muted/60 px-2.5 py-1.5 text-[11.5px] text-secondary">
                    <Globe className="h-3.5 w-3.5 shrink-0 text-subtle" />
                    <span className="truncate font-mono">{compactAddress(model)}</span>
                  </div>
                </Tooltip>

                <div className="flex flex-wrap items-center gap-1.5">
                  {linkedProviderName && (
                    <Badge variant="outline">
                      <Link2 className="h-2.5 w-2.5 text-accent" />
                      <span className="max-w-[120px] truncate">{linkedProviderName}</span>
                    </Badge>
                  )}
                  {model.group_name?.trim() && model.group_name.trim() !== linkedProviderName && (
                    <Badge variant="neutral">
                      <Building2 className="h-2.5 w-2.5" />
                      <span className="max-w-[120px] truncate">{model.group_name.trim()}</span>
                    </Badge>
                  )}
                  <Badge variant="outline">{endpointLabel}</Badge>
                  {model.context_window_tokens !== null && (
                    <Badge variant="neutral">
                      {t("上下文 {value}", {
                        value: formatTokenCount(model.context_window_tokens),
                      })}
                    </Badge>
                  )}
                  {maxOutput !== null && (
                    <Badge variant="neutral">
                      {t("输出 {value}", { value: formatTokenCount(maxOutput) })}
                    </Badge>
                  )}
                </div>
              </div>
            </div>

            <div className="space-y-3">
              <CursorModelTestResult state={result} testing={testing} />

              <div className="flex items-center justify-between gap-2 border-t border-border-subtle pt-3">
                <div className="flex items-center gap-1.5">
                  <Button
                    variant={testing ? "danger-ghost" : "secondary"}
                    size="xs"
                    disabled={disabled && !testing}
                    onClick={() => onTest(model)}
                  >
                    {testing ? (
                      <Square className="h-3 w-3" />
                    ) : (
                      <Play className="h-3 w-3" />
                    )}
                    <span>{testing ? t("取消测试") : t("测试")}</span>
                  </Button>
                  <Button
                    variant="ghost"
                    size="xs"
                    disabled={disabled}
                    onClick={() => onEdit(model)}
                  >
                    <Pencil className="h-3 w-3" />
                    <span>{t("编辑")}</span>
                  </Button>
                </div>

                <div className="flex items-center gap-1">
                  <Tooltip content={t("复制模型")}>
                    <span className="inline-flex">
                      <Button
                        variant="ghost"
                        size="icon-sm"
                        aria-label={t("复制")}
                        disabled={disabled}
                        onClick={() => onDuplicate(model)}
                      >
                        <Copy className="h-3.5 w-3.5" />
                      </Button>
                    </span>
                  </Tooltip>
                  <Tooltip content={t("删除模型")}>
                    <span className="inline-flex">
                      <Button
                        variant="danger-ghost"
                        size="icon-sm"
                        aria-label={t("删除")}
                        disabled={disabled}
                        onClick={() => onDelete(model)}
                      >
                        <Trash2 className="h-3.5 w-3.5" />
                      </Button>
                    </span>
                  </Tooltip>
                </div>
              </div>
            </div>
          </Card>
        );
      })}
    </div>
  );
}

function ModelAvatar({ type, iconSrc }: { type: Model["type"]; iconSrc: string | null }) {
  return (
    <div
      className={cn(
        "flex h-8 w-8 shrink-0 items-center justify-center rounded-lg border",
        iconSrc
          ? "border-border-subtle bg-muted/80"
          : type === "anthropic"
            ? "border-warning/25 bg-warning-soft text-warning"
            : "border-accent/25 bg-accent-soft text-accent",
      )}
    >
      {iconSrc ? (
        <img src={iconSrc} alt="" className="h-4 w-4 rounded-sm object-contain" />
      ) : type === "anthropic" ? (
        <Sparkles className="h-4 w-4" />
      ) : (
        <Cpu className="h-4 w-4" />
      )}
    </div>
  );
}

function findPresetIcon(model: Model): string | null {
  const normalized = trimTrailingSlash(model.base_url.trim());
  if (!normalized) return null;
  const preset = modelPresets.find(
    (candidate) =>
      trimTrailingSlash(presetEndpoint(candidate, "openai").baseUrl) === normalized ||
      trimTrailingSlash(presetEndpoint(candidate, "anthropic").baseUrl) === normalized,
  );
  return preset?.icon ?? null;
}

function maxOutputTokens(model: Model): number | null {
  return model.type === "openai" ? model.max_completion_tokens : model.anthropic_max_tokens;
}

function endpointBadgeLabel(model: Model): string {
  if (model.use_full_url) return t("完整 URL");
  if (model.type === "anthropic") return "Messages API";
  return model.openai_endpoint === "/v1/chat/completions" ? "Chat API" : "Responses API";
}

function compactAddress(model: Model): string {
  const raw = model.base_url.trim();
  if (!raw) return "--";
  try {
    const parsed = new URL(raw.includes("://") ? raw : `https://${raw}`);
    const path = parsed.pathname === "/" ? "" : parsed.pathname.replace(/\/+$/, "");
    return `${parsed.host}${path}`;
  } catch {
    return raw;
  }
}

function resolvedEndpointUrl(model: Model): string {
  const base = trimTrailingSlash(model.base_url.trim());
  if (model.use_full_url) return base;
  const suffix =
    model.type === "anthropic"
      ? "/v1/messages"
      : model.openai_endpoint || "/v1/responses";
  if (base.endsWith("/v1") && suffix.startsWith("/v1/")) {
    return `${base}${suffix.slice(3)}`;
  }
  return `${base}${suffix}`;
}

function formatTokenCount(tokens: number): string {
  if (tokens >= 1_000_000) {
    const millions = tokens / 1_000_000;
    return `${Number.isInteger(millions) ? millions : millions.toFixed(1)}M`;
  }
  if (tokens >= 1_000) {
    const thousands = tokens / 1_000;
    return `${Number.isInteger(thousands) ? thousands : thousands.toFixed(0)}K`;
  }
  return String(tokens);
}

function providerGroup(model: Model) {
  const label = modelProviderName(model);
  return { key: label, label, kind: "provider" as const };
}

function typeGroup(model: Model) {
  if (model.type === "anthropic") {
    return { key: "anthropic", label: "Anthropic", kind: "anthropic" as const };
  }
  if (model.openai_endpoint === "/v1/chat/completions") {
    return { key: "openai-chat", label: "OpenAI Chat", kind: "openai" as const };
  }
  return { key: "openai-responses", label: "OpenAI Responses", kind: "openai" as const };
}
