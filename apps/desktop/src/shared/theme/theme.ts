export const themeIds = ["default-dark", "default-light"] as const;
export type ThemeId = (typeof themeIds)[number];

export const themeOptions = [
  { id: "default-dark" },
  { id: "default-light" },
] satisfies { id: ThemeId }[];

export function isThemeId(value: string | null): value is ThemeId {
  return value !== null && themeIds.some((id) => id === value);
}

export function applyTheme(themeId: ThemeId) {
  const light = themeId === "default-light";
  document.documentElement.dataset.theme = themeId;
  document.documentElement.style.colorScheme = light ? "light" : "dark";
  const background = light ? "#f6f7f9" : "#141519";
  document.querySelector('meta[name="theme-color"]')?.setAttribute("content", background);
}
