// Front-end appearance preference. This never touches the cooler's 480x480 output.

export const APPEARANCE_STORAGE_KEY = 'vk-cool-lite:appearance';
export const APPEARANCE_MODES = ['system', 'light', 'dark'];
export const APPEARANCE_LABELS = {
  system: '跟随系统',
  light: '浅色',
  dark: '深色',
};

export function normalizeAppearance(value) {
  return APPEARANCE_MODES.includes(value) ? value : 'system';
}

export function resolveAppearance(mode, prefersDark) {
  const normalized = normalizeAppearance(mode);
  if (normalized !== 'system') return normalized;
  return prefersDark ? 'dark' : 'light';
}

export function readStoredAppearance(storage) {
  try {
    return normalizeAppearance(storage?.getItem(APPEARANCE_STORAGE_KEY));
  } catch (_) {
    return 'system';
  }
}

export function storeAppearance(mode, storage) {
  const normalized = normalizeAppearance(mode);
  try {
    storage?.setItem(APPEARANCE_STORAGE_KEY, normalized);
  } catch (_) {}
  return normalized;
}
