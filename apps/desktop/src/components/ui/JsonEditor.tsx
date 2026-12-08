import { useEffect, useRef, useState } from "react";
import type * as Monaco from "monaco-editor/editor/editor.api";
import EditorWorker from "monaco-editor/editor/editor.worker?worker";
import JsonWorker from "monaco-editor/language/json/json.worker?worker";
import { Check, Copy, WrapText } from "lucide-react";
import { cn } from "../../shared/lib/cn";

type MonacoApi = typeof Monaco;

let monacoPromise: Promise<MonacoApi> | null = null;

function loadMonaco() {
  if (!monacoPromise) {
    self.MonacoEnvironment = {
      getWorker: (_moduleId, label) => (label === "json" ? new JsonWorker() : new EditorWorker()),
    };
    monacoPromise = Promise.all([
      import("monaco-editor/editor/editor.api"),
      import("monaco-editor/language/json/monaco.contribution"),
    ]).then(([monaco]) => monaco);
  }
  return monacoPromise;
}

function tryFormatJson(value: string) {
  try {
    return JSON.stringify(JSON.parse(value), null, 2);
  } catch {
    return null;
  }
}

export function formatStructuredText(value: string) {
  const whole = tryFormatJson(value);
  if (whole !== null) return whole;

  let changed = false;
  const formatted = value
    .split("\n")
    .map((line) => {
      const match = /^(\s*data:\s*)(.*)$/.exec(line);
      if (!match || match[2] === "[DONE]") return line;
      const payload = tryFormatJson(match[2]);
      if (payload === null) return line;
      changed = true;
      return `${match[1]}${payload}`;
    })
    .join("\n");
  return changed ? formatted : value;
}

function hexByte(value: number) {
  return Math.round(Math.min(255, Math.max(0, value))).toString(16).padStart(2, "0");
}

function monacoColor(value: string, fallback: string) {
  const color = value.trim() || fallback;
  const hex = /^#([\da-f]{3,4}|[\da-f]{6}|[\da-f]{8})$/i.exec(color);
  if (hex) {
    const digits = hex[1];
    return digits.length <= 4
      ? `#${[...digits].map((digit) => digit.repeat(2)).join("")}`
      : `#${digits}`;
  }

  const rgb = /^rgba?\((.*)\)$/i.exec(color);
  if (rgb) {
    const parts = rgb[1].replace(/\s*[,/]\s*/g, " ").trim().split(/\s+/);
    if (parts.length === 3 || parts.length === 4) {
      const channels = parts.slice(0, 3).map((part) => {
        const number = Number.parseFloat(part);
        return part.endsWith("%") ? number * 2.55 : number;
      });
      const alphaPart = parts[3];
      const alpha =
        alphaPart == null
          ? 255
          : (alphaPart.endsWith("%")
              ? Number.parseFloat(alphaPart) / 100
              : Number.parseFloat(alphaPart)) * 255;
      if ([...channels, alpha].every(Number.isFinite)) {
        return `#${channels.map(hexByte).join("")}${alpha === 255 ? "" : hexByte(alpha)}`;
      }
    }
  }

  return fallback;
}

function themeColor(styles: CSSStyleDeclaration, name: string, fallback: string) {
  return monacoColor(styles.getPropertyValue(name), fallback);
}

function applyEditorTheme(monaco: MonacoApi) {
  const rootStyles = getComputedStyle(document.documentElement);
  const light = document.documentElement.dataset.theme === "default-light";
  monaco.editor.defineTheme("modelbridge-editor", {
    base: light ? "vs" : "vs-dark",
    inherit: true,
    rules: [],
    colors: {
      "editor.background": themeColor(rootStyles, "--editor-bg", light ? "#f8fafc" : "#11151d"),
      "editor.foreground": themeColor(rootStyles, "--editor-fg", light ? "#0f172a" : "#e2e8f0"),
      "editorCursor.foreground": themeColor(rootStyles, "--editor-cursor", light ? "#0f172a" : "#f8fafc"),
      "editorLineNumber.foreground": themeColor(rootStyles, "--editor-line-number", light ? "#94a3b8" : "#475569"),
      "editorLineNumber.activeForeground": themeColor(rootStyles, "--editor-line-number-active", light ? "#334155" : "#cbd5e1"),
      "editor.selectionBackground": themeColor(rootStyles, "--editor-selection", light ? "#2563eb33" : "#3b82f647"),
    },
  });
  monaco.editor.setTheme("modelbridge-editor");
}

export interface JsonEditorProps {
  value: string;
  onChange?: (value: string) => void;
  readOnly?: boolean;
  autoFormat?: boolean;
  height?: number | string;
  ariaLabel: string;
  className?: string;
}

export function JsonEditor({
  value,
  onChange,
  readOnly = false,
  autoFormat = true,
  height = 180,
  ariaLabel,
  className,
}: JsonEditorProps) {
  const hostRef = useRef<HTMLDivElement>(null);
  const editorRef = useRef<Monaco.editor.IStandaloneCodeEditor | null>(null);
  const modelRef = useRef<Monaco.editor.ITextModel | null>(null);
  const onChangeRef = useRef(onChange);
  const valueRef = useRef(value);
  const readOnlyRef = useRef(readOnly);
  const autoFormatRef = useRef(autoFormat);
  const changingRef = useRef(false);
  const [copied, setCopied] = useState(false);

  onChangeRef.current = onChange;
  valueRef.current = value;
  readOnlyRef.current = readOnly;
  autoFormatRef.current = autoFormat;

  const format = () => {
    const model = modelRef.current;
    if (!model) return;
    const current = model.getValue();
    const formatted = formatStructuredText(current);
    if (formatted === current) return;
    changingRef.current = true;
    model.setValue(formatted);
    changingRef.current = false;
    if (!readOnlyRef.current) onChangeRef.current?.(formatted);
  };

  const copyContent = () => {
    const content = modelRef.current?.getValue() ?? valueRef.current;
    if (!navigator.clipboard) return;
    void navigator.clipboard.writeText(content).then(() => {
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1500);
    });
  };

  useEffect(() => {
    const host = hostRef.current;
    if (!host) return;
    let disposed = false;
    let contentSubscription: Monaco.IDisposable | null = null;
    let blurSubscription: Monaco.IDisposable | null = null;
    let themeObserver: MutationObserver | null = null;

    void loadMonaco().then((monaco) => {
      if (disposed || !hostRef.current) return;
      applyEditorTheme(monaco);
      const initial =
        readOnlyRef.current && autoFormatRef.current
          ? formatStructuredText(valueRef.current)
          : valueRef.current;
      const model = monaco.editor.createModel(initial, "json");
      const editor = monaco.editor.create(hostRef.current, {
        model,
        readOnly: readOnlyRef.current,
        domReadOnly: readOnlyRef.current,
        ariaLabel,
        automaticLayout: true,
        fontFamily: 'ui-monospace, "SF Mono", Menlo, Monaco, Consolas, monospace',
        fontSize: 12,
        lineHeight: 19,
        tabSize: 2,
        minimap: { enabled: false },
        scrollBeyondLastLine: false,
        folding: true,
        glyphMargin: false,
        lineDecorationsWidth: 8,
        lineNumbersMinChars: 3,
        overviewRulerBorder: false,
        overviewRulerLanes: 0,
        renderLineHighlight: "none",
        wordWrap: "off",
        padding: { top: 10, bottom: 12 },
        stickyScroll: { enabled: false },
        contextmenu: true,
        formatOnPaste: !readOnlyRef.current,
        formatOnType: !readOnlyRef.current,
        scrollbar: { alwaysConsumeMouseWheel: false },
      });
      editorRef.current = editor;
      modelRef.current = model;
      const remeasure = () => {
        if (disposed) return;
        monaco.editor.remeasureFonts();
        editor.layout();
      };
      requestAnimationFrame(remeasure);
      void document.fonts?.ready.then(remeasure);
      contentSubscription = model.onDidChangeContent(() => {
        if (!changingRef.current) onChangeRef.current?.(model.getValue());
      });
      blurSubscription = editor.onDidBlurEditorWidget(() => {
        if (!readOnlyRef.current && autoFormatRef.current) format();
      });
      themeObserver = new MutationObserver(() => applyEditorTheme(monaco));
      themeObserver.observe(document.documentElement, {
        attributes: true,
        attributeFilter: ["data-theme"],
      });
    });

    return () => {
      disposed = true;
      themeObserver?.disconnect();
      blurSubscription?.dispose();
      contentSubscription?.dispose();
      editorRef.current?.dispose();
      modelRef.current?.dispose();
      editorRef.current = null;
      modelRef.current = null;
    };
  }, []);

  useEffect(() => {
    const model = modelRef.current;
    const next = readOnly && autoFormat ? formatStructuredText(value) : value;
    if (!model || model.getValue() === next) return;
    changingRef.current = true;
    model.setValue(next);
    changingRef.current = false;
  }, [autoFormat, readOnly, value]);

  useEffect(() => {
    editorRef.current?.updateOptions({ readOnly, domReadOnly: readOnly, ariaLabel });
  }, [ariaLabel, readOnly]);

  const styleHeight = typeof height === "number" ? `${height}px` : height;

  return (
    <div
      className={cn(
        "group relative w-full overflow-hidden rounded-lg border border-border-default bg-[var(--editor-bg)]",
        className,
      )}
      style={{ height: styleHeight }}
    >
      <div className="absolute right-2 top-2 z-10 flex items-center gap-1 opacity-85 transition-opacity group-hover:opacity-100">
        <button
          type="button"
          onClick={format}
          className="inline-flex h-6 items-center gap-1 rounded-md border border-border-default bg-elevated/90 px-2 text-[11px] font-medium text-secondary backdrop-blur-sm transition-colors hover:bg-hover hover:text-primary"
        >
          <WrapText className="h-3 w-3" />
          <span>{t("格式化")}</span>
        </button>
        <button
          type="button"
          onClick={copyContent}
          aria-label={t("复制")}
          className="inline-flex h-6 w-6 items-center justify-center rounded-md border border-border-default bg-elevated/90 text-secondary backdrop-blur-sm transition-colors hover:bg-hover hover:text-primary"
        >
          {copied ? <Check className="h-3 w-3 text-success" /> : <Copy className="h-3 w-3" />}
        </button>
      </div>
      <div ref={hostRef} className="h-full w-full" />
    </div>
  );
}
