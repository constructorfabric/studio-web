/*
 * `date-fns/locale` in the IDE's main bundle: only the locales a lookup there
 * can find.
 *
 * @theia/ai-chat-ui's chat-date-utils does `locales[nls.locale] ?? locales.enUS`
 * over `require('date-fns/locale')`, which drags every locale date-fns ships
 * into bundle.js — about 1 MB measured on the Test image (2026-12-02), for a
 * "2 hours ago" under a chat message. `nls.locale` is one of Theia's language
 * pack ids, and only the plain ones (`de`, `ru`, …) can ever match a date-fns
 * key (`pt-br` and `zh-cn` would need `ptBR`, `zhCN`), so these are exactly the
 * locales that lookup ever answered with; anything else fell back to English
 * before and still does.
 */
export { enUS } from 'date-fns/locale/en-US';
export { cs } from 'date-fns/locale/cs';
export { de } from 'date-fns/locale/de';
export { es } from 'date-fns/locale/es';
export { fr } from 'date-fns/locale/fr';
export { hu } from 'date-fns/locale/hu';
export { it } from 'date-fns/locale/it';
export { ja } from 'date-fns/locale/ja';
export { ko } from 'date-fns/locale/ko';
export { pl } from 'date-fns/locale/pl';
export { ru } from 'date-fns/locale/ru';
export { tr } from 'date-fns/locale/tr';
