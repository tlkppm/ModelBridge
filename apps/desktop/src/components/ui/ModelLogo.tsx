import type { CSSProperties } from "react";
import { Cpu } from "lucide-react";
import anthropicSvg from "@lobehub/icons-static-svg/icons/anthropic.svg";
import antigravityColorSvg from "@lobehub/icons-static-svg/icons/antigravity-color.svg";
import azureColorSvg from "@lobehub/icons-static-svg/icons/azure-color.svg";
import baichuanColorSvg from "@lobehub/icons-static-svg/icons/baichuan-color.svg";
import bedrockColorSvg from "@lobehub/icons-static-svg/icons/bedrock-color.svg";
import chatglmColorSvg from "@lobehub/icons-static-svg/icons/chatglm-color.svg";
import claudeColorSvg from "@lobehub/icons-static-svg/icons/claude-color.svg";
import codexColorSvg from "@lobehub/icons-static-svg/icons/codex-color.svg";
import cohereColorSvg from "@lobehub/icons-static-svg/icons/cohere-color.svg";
import cursorSvg from "@lobehub/icons-static-svg/icons/cursor.svg";
import deepseekColorSvg from "@lobehub/icons-static-svg/icons/deepseek-color.svg";
import doubaoColorSvg from "@lobehub/icons-static-svg/icons/doubao-color.svg";
import fireworksColorSvg from "@lobehub/icons-static-svg/icons/fireworks-color.svg";
import geminiColorSvg from "@lobehub/icons-static-svg/icons/gemini-color.svg";
import githubSvg from "@lobehub/icons-static-svg/icons/github.svg";
import grokSvg from "@lobehub/icons-static-svg/icons/grok.svg";
import groqSvg from "@lobehub/icons-static-svg/icons/groq.svg";
import huggingfaceColorSvg from "@lobehub/icons-static-svg/icons/huggingface-color.svg";
import hunyuanColorSvg from "@lobehub/icons-static-svg/icons/hunyuan-color.svg";
import kimiSvg from "@lobehub/icons-static-svg/icons/kimi.svg";
import metaColorSvg from "@lobehub/icons-static-svg/icons/meta-color.svg";
import microsoftColorSvg from "@lobehub/icons-static-svg/icons/microsoft-color.svg";
import minimaxColorSvg from "@lobehub/icons-static-svg/icons/minimax-color.svg";
import mistralColorSvg from "@lobehub/icons-static-svg/icons/mistral-color.svg";
import nvidiaColorSvg from "@lobehub/icons-static-svg/icons/nvidia-color.svg";
import ollamaSvg from "@lobehub/icons-static-svg/icons/ollama.svg";
import openaiSvg from "@lobehub/icons-static-svg/icons/openai.svg";
import openrouterSvg from "@lobehub/icons-static-svg/icons/openrouter.svg";
import perplexityColorSvg from "@lobehub/icons-static-svg/icons/perplexity-color.svg";
import qwenColorSvg from "@lobehub/icons-static-svg/icons/qwen-color.svg";
import siliconcloudColorSvg from "@lobehub/icons-static-svg/icons/siliconcloud-color.svg";
import sparkColorSvg from "@lobehub/icons-static-svg/icons/spark-color.svg";
import stepfunColorSvg from "@lobehub/icons-static-svg/icons/stepfun-color.svg";
import togetherColorSvg from "@lobehub/icons-static-svg/icons/together-color.svg";
import vertexaiColorSvg from "@lobehub/icons-static-svg/icons/vertexai-color.svg";
import volcengineColorSvg from "@lobehub/icons-static-svg/icons/volcengine-color.svg";
import wenxinColorSvg from "@lobehub/icons-static-svg/icons/wenxin-color.svg";
import xiaomimimoSvg from "@lobehub/icons-static-svg/icons/xiaomimimo.svg";
import yiSvg from "@lobehub/icons-static-svg/icons/yi.svg";
import { cn } from "../../shared/lib/cn";

export type ModelBrandKey =
  | "openai"
  | "claude"
  | "anthropic"
  | "gemini"
  | "deepseek"
  | "grok"
  | "qwen"
  | "kimi"
  | "zhipu"
  | "minimax"
  | "doubao"
  | "volcengine"
  | "meta"
  | "mistral"
  | "codex"
  | "perplexity"
  | "cohere"
  | "stepfun"
  | "wenxin"
  | "hunyuan"
  | "microsoft"
  | "azure"
  | "spark"
  | "baichuan"
  | "nvidia"
  | "huggingface"
  | "siliconcloud"
  | "together"
  | "fireworks"
  | "bedrock"
  | "vertexai"
  | "antigravity"
  | "cursor"
  | "openrouter"
  | "groq"
  | "ollama"
  | "yi"
  | "xiaomimimo"
  | "github";

type BrandAsset = {
  src: string;
  mode: "color" | "mono";
  label: string;
};

const BRAND_ASSETS: Record<ModelBrandKey, BrandAsset> = {
  openai: { src: openaiSvg, mode: "mono", label: "OpenAI" },
  claude: { src: claudeColorSvg, mode: "color", label: "Claude" },
  anthropic: { src: anthropicSvg, mode: "mono", label: "Anthropic" },
  gemini: { src: geminiColorSvg, mode: "color", label: "Gemini" },
  deepseek: { src: deepseekColorSvg, mode: "color", label: "DeepSeek" },
  grok: { src: grokSvg, mode: "mono", label: "Grok" },
  qwen: { src: qwenColorSvg, mode: "color", label: "Qwen" },
  kimi: { src: kimiSvg, mode: "mono", label: "Kimi" },
  zhipu: { src: chatglmColorSvg, mode: "color", label: "Zhipu GLM" },
  minimax: { src: minimaxColorSvg, mode: "color", label: "MiniMax" },
  doubao: { src: doubaoColorSvg, mode: "color", label: "Doubao" },
  volcengine: { src: volcengineColorSvg, mode: "color", label: "Volcengine" },
  meta: { src: metaColorSvg, mode: "color", label: "Meta Llama" },
  mistral: { src: mistralColorSvg, mode: "color", label: "Mistral" },
  codex: { src: codexColorSvg, mode: "color", label: "Codex" },
  perplexity: { src: perplexityColorSvg, mode: "color", label: "Perplexity" },
  cohere: { src: cohereColorSvg, mode: "color", label: "Cohere" },
  stepfun: { src: stepfunColorSvg, mode: "color", label: "StepFun" },
  wenxin: { src: wenxinColorSvg, mode: "color", label: "Wenxin" },
  hunyuan: { src: hunyuanColorSvg, mode: "color", label: "Hunyuan" },
  microsoft: { src: microsoftColorSvg, mode: "color", label: "Microsoft" },
  azure: { src: azureColorSvg, mode: "color", label: "Azure" },
  spark: { src: sparkColorSvg, mode: "color", label: "Spark" },
  baichuan: { src: baichuanColorSvg, mode: "color", label: "Baichuan" },
  nvidia: { src: nvidiaColorSvg, mode: "color", label: "NVIDIA" },
  huggingface: { src: huggingfaceColorSvg, mode: "color", label: "Hugging Face" },
  siliconcloud: { src: siliconcloudColorSvg, mode: "color", label: "SiliconFlow" },
  together: { src: togetherColorSvg, mode: "color", label: "Together" },
  fireworks: { src: fireworksColorSvg, mode: "color", label: "Fireworks" },
  bedrock: { src: bedrockColorSvg, mode: "color", label: "AWS Bedrock" },
  vertexai: { src: vertexaiColorSvg, mode: "color", label: "Vertex AI" },
  antigravity: { src: antigravityColorSvg, mode: "color", label: "Antigravity" },
  cursor: { src: cursorSvg, mode: "mono", label: "Cursor" },
  openrouter: { src: openrouterSvg, mode: "mono", label: "OpenRouter" },
  groq: { src: groqSvg, mode: "mono", label: "Groq" },
  ollama: { src: ollamaSvg, mode: "mono", label: "Ollama" },
  yi: { src: yiSvg, mode: "mono", label: "Yi" },
  xiaomimimo: { src: xiaomimimoSvg, mode: "mono", label: "MiMo" },
  github: { src: githubSvg, mode: "mono", label: "GitHub" },
};

const MODEL_NAME_RULES: Array<[RegExp, ModelBrandKey]> = [
  [/claude|sonnet|opus|haiku|fable/i, "claude"],
  [/gemini|gemma|imagen|veo|palm/i, "gemini"],
  [/deepseek/i, "deepseek"],
  [/\bgpt\b|gpt[-_.\s\d]|chatgpt|dall[-_]?e|whisper|tts[-_]?1|text[-_]?embedding|\bo[134](?:[-_.]?(?:mini|pro|preview|high|low|medium))?\b/i, "openai"],
  [/grok/i, "grok"],
  [/qwen|qwq|qvq|wanx|tongyi/i, "qwen"],
  [/kimi|moonshot|(?:^|[-_/\s])k[23](?:$|[-_.\s])/i, "kimi"],
  [/chatglm|\bglm\b|glm[-_.\s\d]|cogview|codegeex|zhipu/i, "zhipu"],
  [/minimax|abab/i, "minimax"],
  [/doubao|seed[-_.]|skylark/i, "doubao"],
  [/\bark[-_.]/i, "volcengine"],
  [/llama/i, "meta"],
  [/mistral|mixtral|codestral|pixtral|ministral|devstral|magistral/i, "mistral"],
  [/\bcodex\b|codex[-_.\s]/i, "codex"],
  [/perplexity|pplx|\bsonar\b|sonar[-_.]/i, "perplexity"],
  [/cohere|\bcommand[-_.r]|\baya[-_.]/i, "cohere"],
  [/stepfun|\bstep[-_.\d]/i, "stepfun"],
  [/ernie|wenxin/i, "wenxin"],
  [/hunyuan/i, "hunyuan"],
  [/\bphi[-_.\s]?[234]/i, "microsoft"],
  [/\byi[-_.\d]|lingyi/i, "yi"],
  [/\bspark[-_.\d]|sparkdesk/i, "spark"],
  [/baichuan/i, "baichuan"],
  [/\bmimo\b|mimo[-_.]/i, "xiaomimimo"],
  [/nemotron|nvidia/i, "nvidia"],
  [/antigravity|agy[-_]/i, "antigravity"],
  [/\bcursor\b|cursor[-_.]/i, "cursor"],
];

const BASE_URL_RULES: Array<[RegExp, ModelBrandKey]> = [
  [/openai\.com/i, "openai"],
  [/anthropic\.com/i, "claude"],
  [/aiplatform\.googleapis\.com|vertex/i, "vertexai"],
  [/googleapis\.com|generativelanguage/i, "gemini"],
  [/deepseek\.com/i, "deepseek"],
  [/\bx\.ai\b/i, "grok"],
  [/kimi\.com|moonshot\./i, "kimi"],
  [/bigmodel\.cn|zhipuai/i, "zhipu"],
  [/minimaxi\.com|minimax\./i, "minimax"],
  [/volces\.com|volcengine|bytedance/i, "volcengine"],
  [/dashscope\.aliyuncs\.com|aliyun/i, "qwen"],
  [/openrouter\.ai/i, "openrouter"],
  [/mistral\.ai/i, "mistral"],
  [/groq\.com/i, "groq"],
  [/siliconflow\./i, "siliconcloud"],
  [/together\./i, "together"],
  [/fireworks\.ai/i, "fireworks"],
  [/perplexity\.ai/i, "perplexity"],
  [/cohere\./i, "cohere"],
  [/stepfun\.com/i, "stepfun"],
  [/baidubce\.com/i, "wenxin"],
  [/tencentcloudapi\.com|hunyuan/i, "hunyuan"],
  [/openai\.azure\.com|azure\.com/i, "azure"],
  [/amazonaws\.com|bedrock/i, "bedrock"],
  [/huggingface\.co|hf\.co/i, "huggingface"],
  [/nvidia\.com/i, "nvidia"],
  [/githubcopilot\.com|models\.github\.ai/i, "github"],
  [/ollama|:11434\b/i, "ollama"],
];

function matchModelText(text: string): ModelBrandKey | null {
  for (const [pattern, brand] of MODEL_NAME_RULES) {
    if (pattern.test(text)) return brand;
  }
  return null;
}

export interface ResolveModelBrandInput {
  brand?: ModelBrandKey | null;
  modelId?: string | null;
  displayName?: string | null;
  baseUrl?: string | null;
  type?: "openai" | "anthropic" | string | null;
  route?: string | null;
}

export function resolveModelBrand(input: ResolveModelBrandInput): ModelBrandKey | null {
  if (input.brand) return input.brand;

  const modelId = (input.modelId ?? "").trim();
  const displayName = (input.displayName ?? "").trim();

  if (modelId) {
    const segments = modelId.split("/");
    const tail = segments[segments.length - 1];
    const fromTail = tail ? matchModelText(tail) : null;
    if (fromTail) return fromTail;
  }

  if (displayName) {
    const fromDisplay = matchModelText(displayName);
    if (fromDisplay) return fromDisplay;
  }

  if (modelId) {
    const fromFullId = matchModelText(modelId);
    if (fromFullId) return fromFullId;
  }

  const baseUrl = (input.baseUrl ?? "").trim();
  if (baseUrl) {
    for (const [pattern, brand] of BASE_URL_RULES) {
      if (pattern.test(baseUrl)) return brand;
    }
  }

  if (input.route === "cursor_official") return "cursor";
  if (input.type === "anthropic") return "claude";
  if (input.type === "openai") return "openai";
  return null;
}

const iconSizes = {
  xs: "h-3.5 w-3.5",
  sm: "h-4 w-4",
  md: "h-5 w-5",
  lg: "h-[22px] w-[22px]",
} as const;

const frameSizes = {
  xs: "h-6 w-6 rounded-md",
  sm: "h-7 w-7 rounded-lg",
  md: "h-9 w-9 rounded-xl",
  lg: "h-10 w-10 rounded-xl",
} as const;

function maskStyle(src: string): CSSProperties {
  return {
    maskImage: `url("${src}")`,
    WebkitMaskImage: `url("${src}")`,
    maskRepeat: "no-repeat",
    WebkitMaskRepeat: "no-repeat",
    maskPosition: "center",
    WebkitMaskPosition: "center",
    maskSize: "contain",
    WebkitMaskSize: "contain",
    backgroundColor: "currentColor",
  };
}

export interface BrandIconProps {
  brand: ModelBrandKey;
  size?: keyof typeof iconSizes;
  className?: string;
}

export function BrandIcon({ brand, size = "sm", className }: BrandIconProps) {
  const asset = BRAND_ASSETS[brand];
  if (asset.mode === "mono") {
    return (
      <span
        aria-hidden="true"
        className={cn("inline-block shrink-0 text-primary", iconSizes[size], className)}
        style={maskStyle(asset.src)}
      />
    );
  }
  return (
    <img
      src={asset.src}
      alt=""
      aria-hidden="true"
      className={cn("shrink-0 object-contain", iconSizes[size], className)}
    />
  );
}

export interface ModelLogoProps extends ResolveModelBrandInput {
  size?: keyof typeof iconSizes;
  framed?: boolean;
  className?: string;
}

export function ModelLogo({
  brand,
  modelId,
  displayName,
  baseUrl,
  type,
  route,
  size = "sm",
  framed = false,
  className,
}: ModelLogoProps) {
  const resolved = resolveModelBrand({ brand, modelId, displayName, baseUrl, type, route });
  const glyph = resolved ? (
    <BrandIcon brand={resolved} size={size} className={!framed ? className : undefined} />
  ) : (
    <Cpu className={cn("shrink-0 text-secondary", iconSizes[size], !framed && className)} />
  );

  if (!framed) return glyph;

  return (
    <div
      className={cn(
        "flex shrink-0 items-center justify-center border border-border-default bg-elevated shadow-[var(--shadow-sm)]",
        frameSizes[size],
        className,
      )}
    >
      {glyph}
    </div>
  );
}
