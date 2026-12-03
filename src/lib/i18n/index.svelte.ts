/** Interface translations (mechanism ported from Rebuffer).
 *
 * `en.json` is the contract: the only file written by hand against the UI.
 * Every future locale mirrors its keys; a key missing from a translation falls
 * back to English rather than showing the key itself.
 *
 * The languages are Rebuffer's, Arabic left out (author, 3.3.2). Adding a
 * language = add `locales/xx.json`, add it to `DICTS` and `LANGUAGE_NAMES`.
 * Rust never produces user-facing text of its own: errors arrive as codes
 * (`error.<code>`); the Explorer menu and the quick-action notifications read
 * the same locale files (`mory_core::i18n`, docs/ARCHITECTURE.md, "i18n").
 */

import { IS_MAC, keyLabel } from '../keys'
import de from './locales/de.json'
import en from './locales/en.json'
import es from './locales/es.json'
import fr from './locales/fr.json'
import it from './locales/it.json'
import ja from './locales/ja.json'
import pt from './locales/pt.json'
import ru from './locales/ru.json'
import zh from './locales/zh.json'

export type LocaleCode = 'en' | 'zh' | 'fr' | 'de' | 'it' | 'ja' | 'pt' | 'ru' | 'es'
export type LanguageSetting = 'system' | LocaleCode

type Dict = Record<string, string>

const DICTS: Record<LocaleCode, Dict> = { en, zh, fr, de, it, ja, pt, ru, es }

/** Native names, so people can find their own language in the list (in Rebuffer's order). */
export const LANGUAGE_NAMES: Record<LocaleCode, string> = {
  en: 'English',
  zh: '中文',
  fr: 'Français',
  de: 'Deutsch',
  it: 'Italiano',
  ja: '日本語',
  pt: 'Português',
  ru: 'Русский',
  es: 'Español',
}

/** Languages written right to left. Empty until e.g. Arabic is added. */
const RTL: ReadonlySet<LocaleCode> = new Set<LocaleCode>()

function systemLocale(): LocaleCode {
  const fallback = typeof navigator !== 'undefined' ? [navigator.language, ...(navigator.languages ?? [])] : []
  for (const tag of [...systemTags, ...fallback]) {
    const primary = (tag ?? '').toLowerCase().split('-')[0] ?? ''
    if (primary in DICTS) return primary as LocaleCode
  }
  return 'en'
}

let setting = $state<LanguageSetting>('system')
let active = $state<LocaleCode>('en')
let systemTags: readonly string[] = []

/** Use Windows display languages, which can differ from WebView2's navigator. */
export function setSystemLanguages(tags: readonly string[]): void {
  systemTags = [...tags]
  if (setting === 'system') setLanguage('system')
}

export function locale(): LocaleCode {
  return active
}

/** Windows display languages (BCP 47), for dates and numbers in content. */
export function systemLocales(): string[] {
  return [...systemTags]
}

export function setLanguage(value: string | null | undefined): void {
  const next: LanguageSetting =
    value !== null && value !== undefined && (value === 'system' || value in DICTS)
      ? (value as LanguageSetting)
      : 'system'
  setting = next
  active = next === 'system' ? systemLocale() : next
  if (typeof document !== 'undefined') {
    document.documentElement.lang = active
    document.documentElement.dir = RTL.has(active) ? 'rtl' : 'ltr'
  }
}

/** One translated string. `params` fills `{name}` placeholders. Reading
 *  `active` here makes every call site reactive to language changes. */
export function t(key: string, params?: Record<string, string | number>): string {
  // Key names follow the platform (Cmd on a Mac) before placeholders are filled.
  // A text that names Windows has a `<key>.mac` twin.
  const mac = IS_MAC ? (DICTS[active]?.[`${key}.mac`] ?? DICTS.en[`${key}.mac`]) : undefined
  const raw = keyLabel(mac ?? DICTS[active]?.[key] ?? DICTS.en[key] ?? key)
  if (!params) return raw
  return raw.replace(/\{(\w+)\}/g, (whole, name: string) => (name in params ? String(params[name]) : whole))
}

/** Human text for a command error. */
export function errorText(e: { code: string; message: string }): string {
  const key = `error.${e.code}`
  const text = t(key)
  return text === key ? e.message : text
}
