import { useEffect, useState, type CSSProperties } from "react";
import { Cpu } from "lucide-react";
import alibabaColorSvg from "@lobehub/icons-static-svg/icons/alibaba-color.svg";
import anthropicSvg from "@lobehub/icons-static-svg/icons/anthropic.svg";
import antigravityColorSvg from "@lobehub/icons-static-svg/icons/antigravity-color.svg";
import awsColorSvg from "@lobehub/icons-static-svg/icons/aws-color.svg";
import azureColorSvg from "@lobehub/icons-static-svg/icons/azure-color.svg";
import baichuanColorSvg from "@lobehub/icons-static-svg/icons/baichuan-color.svg";
import baiduColorSvg from "@lobehub/icons-static-svg/icons/baidu-color.svg";
import basetenSvg from "@lobehub/icons-static-svg/icons/baseten.svg";
import bedrockColorSvg from "@lobehub/icons-static-svg/icons/bedrock-color.svg";
import bytedanceColorSvg from "@lobehub/icons-static-svg/icons/bytedance-color.svg";
import cerebrasColorSvg from "@lobehub/icons-static-svg/icons/cerebras-color.svg";
import chatglmColorSvg from "@lobehub/icons-static-svg/icons/chatglm-color.svg";
import chutesSvg from "@lobehub/icons-static-svg/icons/chutes.svg";
import claudeColorSvg from "@lobehub/icons-static-svg/icons/claude-color.svg";
import claudecodeColorSvg from "@lobehub/icons-static-svg/icons/claudecode-color.svg";
import cloudflareColorSvg from "@lobehub/icons-static-svg/icons/cloudflare-color.svg";
import codebuddyColorSvg from "@lobehub/icons-static-svg/icons/codebuddy-color.svg";
import codexColorSvg from "@lobehub/icons-static-svg/icons/codex-color.svg";
import cohereColorSvg from "@lobehub/icons-static-svg/icons/cohere-color.svg";
import cometapiColorSvg from "@lobehub/icons-static-svg/icons/cometapi-color.svg";
import copilotColorSvg from "@lobehub/icons-static-svg/icons/copilot-color.svg";
import cpamcPng from "../../shared/assets/icons/cpamc.png";
import cursorSvg from "../../shared/assets/icons/grok-build.svg";
import deepinfraColorSvg from "@lobehub/icons-static-svg/icons/deepinfra-color.svg";
import deepseekColorSvg from "@lobehub/icons-static-svg/icons/deepseek-color.svg";
import doubaoColorSvg from "@lobehub/icons-static-svg/icons/doubao-color.svg";
import featherlessColorSvg from "@lobehub/icons-static-svg/icons/featherless-color.svg";
import fireworksColorSvg from "@lobehub/icons-static-svg/icons/fireworks-color.svg";
import friendliSvg from "@lobehub/icons-static-svg/icons/friendli.svg";
import geminiColorSvg from "@lobehub/icons-static-svg/icons/gemini-color.svg";
import geminicliColorSvg from "@lobehub/icons-static-svg/icons/geminicli-color.svg";
import githubSvg from "@lobehub/icons-static-svg/icons/github.svg";
import googleColorSvg from "@lobehub/icons-static-svg/icons/google-color.svg";
import googlecloudColorSvg from "@lobehub/icons-static-svg/icons/googlecloud-color.svg";
import grokSvg from "@lobehub/icons-static-svg/icons/grok.svg";
import groqSvg from "@lobehub/icons-static-svg/icons/groq.svg";
import huggingfaceColorSvg from "@lobehub/icons-static-svg/icons/huggingface-color.svg";
import hunyuanColorSvg from "@lobehub/icons-static-svg/icons/hunyuan-color.svg";
import hyperbolicColorSvg from "@lobehub/icons-static-svg/icons/hyperbolic-color.svg";
import kimiColorSvg from "@lobehub/icons-static-svg/icons/kimi-color.svg";
import kiroColorSvg from "@lobehub/icons-static-svg/icons/kiro-color.svg";
import lambdaSvg from "@lobehub/icons-static-svg/icons/lambda.svg";
import lmstudioSvg from "@lobehub/icons-static-svg/icons/lmstudio.svg";
import magpiePng from "../../shared/assets/icons/magpie.png";
import metaColorSvg from "@lobehub/icons-static-svg/icons/meta-color.svg";
import microsoftColorSvg from "@lobehub/icons-static-svg/icons/microsoft-color.svg";
import minimaxColorSvg from "@lobehub/icons-static-svg/icons/minimax-color.svg";
import mistralColorSvg from "@lobehub/icons-static-svg/icons/mistral-color.svg";
import nebiusSvg from "@lobehub/icons-static-svg/icons/nebius.svg";
import newapiColorSvg from "@lobehub/icons-static-svg/icons/newapi-color.svg";
import novitaColorSvg from "@lobehub/icons-static-svg/icons/novita-color.svg";
import nvidiaColorSvg from "@lobehub/icons-static-svg/icons/nvidia-color.svg";
import ollamaSvg from "@lobehub/icons-static-svg/icons/ollama.svg";
import openaiSvg from "@lobehub/icons-static-svg/icons/openai.svg";
import openrouterColorSvg from "@lobehub/icons-static-svg/icons/openrouter-color.svg";
import parasailSvg from "@lobehub/icons-static-svg/icons/parasail.svg";
import perplexityColorSvg from "@lobehub/icons-static-svg/icons/perplexity-color.svg";
import poeColorSvg from "@lobehub/icons-static-svg/icons/poe-color.svg";
import qoderColorSvg from "@lobehub/icons-static-svg/icons/qoder-color.svg";
import qwenColorSvg from "@lobehub/icons-static-svg/icons/qwen-color.svg";
import replicateBrandSvg from "@lobehub/icons-static-svg/icons/replicate-brand.svg";
import sambanovaColorSvg from "@lobehub/icons-static-svg/icons/sambanova-color.svg";
import siliconcloudColorSvg from "@lobehub/icons-static-svg/icons/siliconcloud-color.svg";
import sparkColorSvg from "@lobehub/icons-static-svg/icons/spark-color.svg";
import stepfunColorSvg from "@lobehub/icons-static-svg/icons/stepfun-color.svg";
import tencentColorSvg from "@lobehub/icons-static-svg/icons/tencent-color.svg";
import togetherColorSvg from "@lobehub/icons-static-svg/icons/together-color.svg";
import vertexaiColorSvg from "@lobehub/icons-static-svg/icons/vertexai-color.svg";
import volcengineColorSvg from "@lobehub/icons-static-svg/icons/volcengine-color.svg";
import wenxinColorSvg from "@lobehub/icons-static-svg/icons/wenxin-color.svg";
import workbuddyColorSvg from "../../shared/assets/icons/workbuddy-color.svg";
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
  | "github"
  | "magpie"
  | "cpamc"
  | "workbuddy"
  | "codebuddy"
  | "kiro"
  | "qoder"
  | "copilot"
  | "claudecode"
  | "geminicli"
  | "google"
  | "googlecloud"
  | "alibaba"
  | "tencent"
  | "baidu"
  | "bytedance"
  | "aws"
  | "cerebras"
  | "cloudflare"
  | "deepinfra"
  | "novita"
  | "sambanova"
  | "hyperbolic"
  | "newapi"
  | "poe"
  | "replicate"
  | "baseten"
  | "nebius"
  | "lambda"
  | "lmstudio"
  | "chutes"
  | "featherless"
  | "friendli"
  | "parasail"
  | "cometapi";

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
  kimi: { src: kimiColorSvg, mode: "color", label: "Kimi" },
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
  cursor: { src: cursorSvg, mode: "mono", label: "Grok Build" },
  openrouter: { src: openrouterColorSvg, mode: "color", label: "OpenRouter" },
  groq: { src: groqSvg, mode: "mono", label: "Groq" },
  ollama: { src: ollamaSvg, mode: "mono", label: "Ollama" },
  yi: { src: yiSvg, mode: "mono", label: "Yi" },
  xiaomimimo: { src: xiaomimimoSvg, mode: "mono", label: "MiMo" },
  github: { src: githubSvg, mode: "mono", label: "GitHub" },
  magpie: { src: magpiePng, mode: "color", label: "Magpie" },
  cpamc: { src: cpamcPng, mode: "color", label: "CPAMC" },
  workbuddy: { src: workbuddyColorSvg, mode: "color", label: "WorkBuddy" },
  codebuddy: { src: codebuddyColorSvg, mode: "color", label: "CodeBuddy" },
  kiro: { src: kiroColorSvg, mode: "color", label: "Kiro" },
  qoder: { src: qoderColorSvg, mode: "color", label: "Qoder" },
  copilot: { src: copilotColorSvg, mode: "color", label: "Copilot" },
  claudecode: { src: claudecodeColorSvg, mode: "color", label: "Claude Code" },
  geminicli: { src: geminicliColorSvg, mode: "color", label: "Gemini CLI" },
  google: { src: googleColorSvg, mode: "color", label: "Google" },
  googlecloud: { src: googlecloudColorSvg, mode: "color", label: "Google Cloud" },
  alibaba: { src: alibabaColorSvg, mode: "color", label: "Alibaba" },
  tencent: { src: tencentColorSvg, mode: "color", label: "Tencent" },
  baidu: { src: baiduColorSvg, mode: "color", label: "Baidu" },
  bytedance: { src: bytedanceColorSvg, mode: "color", label: "ByteDance" },
  aws: { src: awsColorSvg, mode: "color", label: "AWS" },
  cerebras: { src: cerebrasColorSvg, mode: "color", label: "Cerebras" },
  cloudflare: { src: cloudflareColorSvg, mode: "color", label: "Cloudflare" },
  deepinfra: { src: deepinfraColorSvg, mode: "color", label: "DeepInfra" },
  novita: { src: novitaColorSvg, mode: "color", label: "Novita" },
  sambanova: { src: sambanovaColorSvg, mode: "color", label: "SambaNova" },
  hyperbolic: { src: hyperbolicColorSvg, mode: "color", label: "Hyperbolic" },
  newapi: { src: newapiColorSvg, mode: "color", label: "New API" },
  poe: { src: poeColorSvg, mode: "color", label: "Poe" },
  replicate: { src: replicateBrandSvg, mode: "mono", label: "Replicate" },
  baseten: { src: basetenSvg, mode: "mono", label: "Baseten" },
  nebius: { src: nebiusSvg, mode: "mono", label: "Nebius" },
  lambda: { src: lambdaSvg, mode: "mono", label: "Lambda" },
  lmstudio: { src: lmstudioSvg, mode: "mono", label: "LM Studio" },
  chutes: { src: chutesSvg, mode: "mono", label: "Chutes" },
  featherless: { src: featherlessColorSvg, mode: "color", label: "Featherless" },
  friendli: { src: friendliSvg, mode: "mono", label: "Friendli" },
  parasail: { src: parasailSvg, mode: "mono", label: "Parasail" },
  cometapi: { src: cometapiColorSvg, mode: "color", label: "CometAPI" },
};

const MODEL_NAME_RULES: Array<[RegExp, ModelBrandKey]> = [
  [/workbuddy/i, "workbuddy"],
  [/codebuddy/i, "codebuddy"],
  [/\bkiro\b/i, "kiro"],
  [/\bqoder\b/i, "qoder"],
  [/claude[-_.\s]?code/i, "claudecode"],
  [/gemini[-_.\s]?cli/i, "geminicli"],
  [/copilot/i, "copilot"],
  [/claude|sonnet|opus|haiku|fable/i, "claude"],
  [/gemini|gemma|imagen|veo|palm/i, "gemini"],
  [/deepseek/i, "deepseek"],
  [/\bgpt\b|gpt[-_.\s\d]|chatgpt|dall[-_]?e|whisper|tts[-_]?1|text[-_]?embedding|\bo[134](?:[-_.]?(?:mini|pro|preview|high|low|medium))?\b/i, "openai"],
  [/grok[-_.\s]?build/i, "cursor"],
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
  [/magpie/i, "magpie"],
  [/cpamc|cli[-_ ]?proxy/i, "cpamc"],
  [/cerebras/i, "cerebras"],
  [/cloudflare/i, "cloudflare"],
  [/deepinfra/i, "deepinfra"],
  [/novita/i, "novita"],
  [/sambanova/i, "sambanova"],
  [/hyperbolic/i, "hyperbolic"],
  [/new[-_ ]?api|one[-_ ]?api/i, "newapi"],
  [/\bpoe\b/i, "poe"],
  [/replicate/i, "replicate"],
  [/baseten/i, "baseten"],
  [/nebius/i, "nebius"],
  [/lm[-_ ]?studio/i, "lmstudio"],
  [/chutes/i, "chutes"],
  [/featherless/i, "featherless"],
  [/friendli/i, "friendli"],
  [/parasail/i, "parasail"],
  [/cometapi/i, "cometapi"],
  [/alibaba|dashscope/i, "alibaba"],
  [/tencent/i, "tencent"],
  [/baidu/i, "baidu"],
  [/bytedance/i, "bytedance"],
  [/google[-_ ]?cloud/i, "googlecloud"],
  [/\bgoogle\b/i, "google"],
  [/\baws\b/i, "aws"],
  [/\bcursor\b|cursor[-_.]/i, "cursor"],
];

const BASE_URL_RULES: Array<[RegExp, ModelBrandKey]> = [
  [/127\.0\.0\.1:3425|localhost:3425|magpie/i, "magpie"],
  [/127\.0\.0\.1:8317|localhost:8317|cpamc|cli[-_]?proxy/i, "cpamc"],
  [/workbuddy/i, "workbuddy"],
  [/codebuddy|copilot\.tencent/i, "codebuddy"],
  [/kiro\./i, "kiro"],
  [/qoder\./i, "qoder"],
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
  [/githubcopilot\.com/i, "copilot"],
  [/models\.github\.ai/i, "github"],
  [/cerebras\.ai/i, "cerebras"],
  [/cloudflare\.com/i, "cloudflare"],
  [/deepinfra\.com/i, "deepinfra"],
  [/novita\.ai/i, "novita"],
  [/sambanova\.ai/i, "sambanova"],
  [/hyperbolic\.xyz/i, "hyperbolic"],
  [/poe\.com/i, "poe"],
  [/replicate\.com/i, "replicate"],
  [/baseten\.co/i, "baseten"],
  [/nebius\./i, "nebius"],
  [/lambdalabs\.com|lambda\.ai/i, "lambda"],
  [/chutes\.ai/i, "chutes"],
  [/featherless\.ai/i, "featherless"],
  [/friendli\.ai/i, "friendli"],
  [/parasail\.io/i, "parasail"],
  [/cometapi\.com/i, "cometapi"],
  [/lmstudio|:1234\b/i, "lmstudio"],
  [/ollama|:11434\b/i, "ollama"],
];

const failedOnlineSlugs = new Set<string>();

function matchModelText(text: string): ModelBrandKey | null {
  for (const [pattern, brand] of MODEL_NAME_RULES) {
    if (pattern.test(text)) return brand;
  }
  return null;
}

function normalizeSlug(raw: string): string | null {
  const cleaned = raw
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");
  if (cleaned.length < 2 || cleaned.length > 36 || /^\d+$/.test(cleaned)) {
    return null;
  }
  return cleaned;
}

function extractOnlineLogoSlug(input: ResolveModelBrandInput): string | null {
  const modelId = (input.modelId ?? "").trim();
  if (modelId.includes("/")) {
    const prefix = normalizeSlug(modelId.split("/")[0] ?? "");
    if (prefix) return prefix;
  }
  const displayName = (input.displayName ?? "").trim();
  if (displayName) {
    const token = normalizeSlug(displayName.split(/[\s·|/(]/)[0] ?? "");
    if (token) return token;
  }
  const baseUrl = (input.baseUrl ?? "").trim();
  if (baseUrl) {
    try {
      const host = new URL(baseUrl).hostname.toLowerCase();
      if (host && host !== "localhost" && !/^\d+\.\d+\.\d+\.\d+$/.test(host)) {
        const parts = host.split(".").filter((p) => p && !["api", "www", "ai", "v1", "open", "gateway", "proxy"].includes(p));
        const candidate = normalizeSlug(parts[0] ?? "");
        if (candidate) return candidate;
      }
    } catch {
      return null;
    }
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
        className={cn("inline-block shrink-0 text-current", iconSizes[size], className)}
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

function OnlineBrandIcon({
  slug,
  size,
  className,
}: {
  slug: string;
  size: keyof typeof iconSizes;
  className?: string;
}) {
  const [failed, setFailed] = useState(() => failedOnlineSlugs.has(slug));

  useEffect(() => {
    setFailed(failedOnlineSlugs.has(slug));
  }, [slug]);

  if (failed) {
    return <Cpu className={cn("shrink-0 text-secondary", iconSizes[size], className)} />;
  }

  return (
    <img
      src={`/__byok-api__/api/logos/${encodeURIComponent(slug)}`}
      alt=""
      aria-hidden="true"
      className={cn("shrink-0 object-contain", iconSizes[size], className)}
      onError={() => {
        failedOnlineSlugs.add(slug);
        setFailed(true);
      }}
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
  const onlineSlug = resolved
    ? null
    : extractOnlineLogoSlug({ brand, modelId, displayName, baseUrl, type, route });

  const glyph = resolved ? (
    <BrandIcon brand={resolved} size={size} className={!framed ? className : undefined} />
  ) : onlineSlug ? (
    <OnlineBrandIcon slug={onlineSlug} size={size} className={!framed ? className : undefined} />
  ) : (
    <Cpu className={cn("shrink-0 text-secondary", iconSizes[size], !framed && className)} />
  );

  if (!framed) return glyph;

  return (
    <div
      className={cn(
        "flex shrink-0 items-center justify-center border border-border-default bg-elevated text-primary shadow-[var(--shadow-sm)]",
        frameSizes[size],
        className,
      )}
    >
      {glyph}
    </div>
  );
}
